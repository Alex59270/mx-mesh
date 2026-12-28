# mx-transport-zenoh

Le port `Transport` sur Zenoh, en UDP (sans réglage), TCP ou QUIC : une instance et une session
Zenoh par lien, en mode pair, sans routeur ni découverte. `send` et `poll_recv` ne bloquent pas ;
le runtime `tokio` est interne à l'adaptateur. Zenoh alourdit la compilation : `scripts/ci.sh`
l'exclut, vérifier ce crate par `sh scripts/ci-zenoh.sh`.

## Ouverture

Un bout écoute, l'autre le joint, avec la même clé aux deux bouts :

```rust
// Sur la première machine.
let config = LinkConfig::new(Endpoint::Listen(local), neighbor, LinkKey::new("mx/1")?);
// Sur la seconde.
let config = LinkConfig::new(Endpoint::Connect(remote), neighbor, LinkKey::new("mx/1")?);
```

La clé est lisible sur le fil : un nom neutre, ni entité ni identité de nœud, sans motif
générique. `ZenohTransport::open` bloque l'appelant et n'attend pas le voisin : le bout qui joint
réessaie tant qu'il n'y est pas.

## TCP et QUIC

`config.protocol = Protocol::Tcp` ou `Protocol::Quic`, le même aux deux bouts. Tous deux réémettent
et livrent dans l'ordre : une perte retient les trames suivantes. **Déconseillés sur un lien
dégradé.**

En QUIC, l'hôte fournit des fichiers PEM, et mx ne crée aucun certificat :

```rust
// Bout qui écoute.
config.credentials.certificate = Some(certificate_path);
config.credentials.private_key = Some(key_path);
// Bout qui joint.
config.credentials.authority = Some(authority_path);
```

Le certificat doit porter l'adresse jointe (nom alternatif de type adresse IP) ; rien ne désactive
ce contrôle. `open` échoue si un fichier manque ou est illisible, s'il ne porte pas un bloc PEM du
type attendu (certificat, ou clé privée en clair : PKCS #8, PKCS #1 ou SEC1), si l'une de ses lignes
d'en-tête PEM n'est pas seule et complète, ou si son chemin porte `;` ou `?`, que Zenoh lirait mal.
Sous Windows, un chemin rendu par `std::fs::canonicalize` commence par `\\?\` : il est donc refusé
(déduit du code, non essayé).
Zenoh relit ensuite ces fichiers, l'autorité à chaque tentative : un fichier modifié après `open`
n'est plus contrôlé. Au niveau `DEBUG`, Zenoh journalise sa configuration, chemins compris. Un
certificat refusé n'établit aucune session, **sans erreur ni compteur**. Renouveler un certificat
est à la charge de l'hôte : le bout qui écoute le relit à l'ouverture seulement, et une session
ouverte n'est pas coupée à son expiration (lu dans les sources).

- Zenoh 1.10.2 ajoute l'autorité fournie aux autorités publiques du web, sans réglage pour les
  retirer : un certificat délivré par l'une d'elles pour cette adresse serait accepté aussi (lu dans
  les sources, non essayé).
- Le bout qui écoute n'authentifie pas celui qui joint : `mx-crypto-link` reste conseillé
  par-dessus.
- **IPv6** : en QUIC, une adresse de lien local (`fe80::`) n'est joignable sous aucune forme. Avec
  zone (`fe80::1%2`), `open` la refuse, Zenoh ne sachant pas la vérifier ; à joindre sans zone, le
  lien s'ouvre et reste muet. En UDP et en TCP, une adresse `fe80::` se joint avec sa zone ; à
  joindre sans zone, le lien s'ouvre et reste muet ; à écouter sans zone, `open` échoue (essai sous
  Linux).
- **IPv4 écrite en IPv6** (`::ffff:…`) : le certificat doit porter cette forme exacte, sinon le lien
  s'ouvre et reste muet.
- **MTU** : QUIC exige des datagrammes de 1 200 o au moins. Un MTU déclaré plus petit est accepté,
  mais sur un chemin réellement plus étroit le voisin n'est jamais joint. Sa découverte de MTU émet
  des sondes jusqu'à 1 452 o de charge, même si le MTU déclaré est plus petit. Une trame au budget
  peut prendre deux datagrammes tant que cette découverte n'a pas abouti, après des pertes, ou avec
  un budget au-delà d'environ 1 390 o (calculé).
- Les trames partent « au mieux » dans le flux fiable. Le réglage `mixed_rel` de Zenoh les enverrait
  en datagrammes (lu dans les sources) ; il n'est pas activé.

## MTU et débit déclarés

```rust
let mut config = LinkConfig::new(endpoint, neighbor, key);
config.mtu = Some(Mtu(1_500));
config.rate = Some(BitsPerSecond(rate));
let mut link = ZenohTransport::open(config)?;
engine.set_link_frame_budget(LINK, FrameBudget(link.budget().0));
```

Le budget est le MTU déclaré moins les en-têtes du protocole et l'en-tête Zenoh (11 o plus la
longueur de la clé) ; sous 200 o, `open` refuse le lien.

| Protocole | En-têtes réservés, IPv4 / IPv6 | Budget sans MTU déclaré, clé `mx/1`, IPv4 / IPv6 |
|---|---|---|
| UDP | 28 / 48 o | 1 217 / 1 217 o |
| TCP | 52 / 72 o, plus 2 o de longueur | 1 191 / 1 191 o |
| QUIC | 69 / 89 o, plus 2 o de longueur | 1 174 / 1 174 o |

La charge est plafonnée à 8 192 o. Sans MTU déclaré, le MTU retenu est de 1 260 o en IPv4 et de
1 280 o en IPv6. Les deux bouts prennent le même MTU : Zenoh retient le plus petit des deux
datagrammes, et un voisin réglé plus bas fragmente les grandes trames.

Avec un débit déclaré, le crédit du moteur reste actif : un débit déclaré trop haut ne retient
rien, trop bas il bride le lien. Il se compte sur les trames mx, sans l'en-tête Zenoh ni ceux d'IP
et d'UDP. Sans débit déclaré, `release` rend toujours zéro et l'hôte met
`EngineConfig::link_credit_frames` à `None`.

## Boucle d'appel

```rust
// Au début de chaque tour de boucle, avant tout envoi :
let released = link.release(monotonic_now);
if released.0 > 0 {
    let bytes = ReleasedBytes(released.0); // celui de `mx-engine`
    engine.handle(Event::LinkReady { link: LINK, bytes, now })?;
    // puis émettre les `Action::Send` rendues
}
// Ensuite : trames reçues par `poll_recv`, écritures, `Tick`.
```

`Engine::next_deadline` n'annonce pas le retour du crédit : appeler `release` à période courte et
bornée, même quand rien d'autre ne réveille l'hôte. Appelé après les envois plutôt qu'avant, il
compte le silence qui les précède comme du temps d'émission. Le lien ignore `LinkDown` et
`LinkUp` : des octets en attente sont rendus après la réouverture.

## Limites

- **Un sens peut rester muet en UDP** (L-34, `docs/LIMITES.md`) : Zenoh annonce un abonnement une
  fois et ne répète pas une annonce perdue. `send` rend `Ok`, aucun compteur ne bouge, et le voisin
  ne reçoit rien tant que la session dure.
- **Le bout qui écoute n'authentifie pas la source** : le premier pair Zenoh arrivé prend le lien.
  En UDP et TCP, ni chiffrement ni authentification : envelopper le lien par `mx-crypto-link`.
- **Pertes non comptées** : une file pleine perd la trame et la compte (`stats`). Zenoh, lui,
  jette sans le dire une trame qu'aucun tampon n'accueille en 2 s, ce qui arrive sous environ
  5 kbit/s (calculé) ou sur un lien bloqué. Ne sont pas comptées non plus les trames dont le
  système refuse le datagramme, les pertes sur le réseau, les trames émises sans voisin joint et
  celles encore en file à la destruction.
- **Threads de Zenoh** : ses sessions tournent sur un pool commun au processus (6 threads de
  travail par défaut dans Zenoh 1.10.2), que la destruction du lien n'arrête pas. La destruction
  bloque l'appelant le temps de finir la publication en cours et de fermer la session.
- **Port d'écoute en QUIC** : Zenoh le rend un instant après la destruction (environ 150 ms
  observés) ; rouvrir aussitôt au même port rend `OpenError::Session`.
