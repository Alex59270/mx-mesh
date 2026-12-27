# mx-transport-zenoh

Le port `Transport` sur Zenoh en UDP : une instance et une session Zenoh par lien, en mode pair,
sans routeur ni découverte. `send` et `poll_recv` ne bloquent pas ; le runtime `tokio` est interne
à l'adaptateur. Zenoh alourdit la compilation : `scripts/ci.sh` l'exclut, vérifier ce crate par
`sh scripts/ci-zenoh.sh`.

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

## MTU et débit déclarés

```rust
let mut config = LinkConfig::new(endpoint, neighbor, key);
config.mtu = Some(Mtu(1_500));
config.rate = Some(BitsPerSecond(rate));
let mut link = ZenohTransport::open(config)?;
engine.set_link_frame_budget(LINK, FrameBudget(link.budget().0));
```

Le budget est le MTU déclaré moins les en-têtes IP et UDP (28 o en IPv4, 48 o en IPv6) et
l'en-tête Zenoh (11 o plus la longueur de la clé) ; sous 200 o, `open` refuse le lien. La charge
UDP est plafonnée à 8 192 o. Sans MTU déclaré, elle est de 1 232 o, soit un budget de 1 217 o
avec la clé `mx/1`. Les deux bouts prennent le même MTU : Zenoh retient le plus petit des deux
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

- **Un sens peut rester muet** (L-34, `docs/LIMITES.md`) : Zenoh annonce un abonnement une fois et
  ne répète pas une annonce perdue. `send` rend `Ok`, aucun compteur ne bouge, et le voisin ne
  reçoit rien tant que la session dure.
- **Le bout qui écoute n'authentifie pas la source** : le premier pair Zenoh arrivé prend le lien.
  Ni chiffrement ni authentification : envelopper le lien par `mx-crypto-link`.
- **Pertes non comptées** : une file pleine perd la trame et la compte (`stats`). Zenoh, lui,
  jette sans le dire une trame qu'aucun tampon n'accueille en 2 s, ce qui arrive sous environ
  5 kbit/s (calculé) ou sur un lien bloqué. Ne sont pas comptées non plus les trames dont le
  système refuse le datagramme, les pertes sur le réseau, les trames émises sans voisin joint et
  celles encore en file à la destruction.
- **Threads de Zenoh** : ses sessions tournent sur un pool commun au processus (6 threads de
  travail par défaut dans Zenoh 1.10.2), que la destruction du lien n'arrête pas. La destruction
  bloque l'appelant le temps de finir la publication en cours et de fermer la session.
