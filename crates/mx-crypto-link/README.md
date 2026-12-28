# mx-crypto-link

Chiffrement de lien : des décorateurs du port `Transport` de `mx-ports`, entre le moteur et
l'adaptateur de transport. `AeadPskLink` chiffre avec des clés partagées, trois actives au plus ;
`XChaChaPskLink` fait de même pour un nœud sans stockage fiable ; `ExternalLink` laisse passer les
trames d'un lien protégé ailleurs. `NoiseLink` est le mode `noise` avec un voisin :
poignée de main `Noise_XX` (`Handshake`), trames de données de 25 o de surcoût, ouverture,
remplacement et fermeture de la session de lien dits à l'hôte. Son répondeur ne garde aucun état
par demande. Une session de lien qu'aucune trame n'a prouvée peut être fermée ; une trame
illisible après un silence fait émettre une nouvelle demande ; la session remplacée reste lisible
un temps borné.

La règle d'emploi du mode `noise` est dans
[`docs/INTEGRATION.md`](../../docs/INTEGRATION.md) : ne pas la suivre peut bloquer le lien sans
erreur.

Sources : D-134, D-197, D-212, D-226, D-227, D-228 et D-247 dans [`docs/DECISIONS.md`](../../docs/DECISIONS.md),
place du crate dans [`docs/ARCHITECTURE.md`](../../docs/ARCHITECTURE.md), comportement dans la
rustdoc.

## Usage

L'heure parvient au lien interne par `PacedTransport`, que l'hôte implémente sur un type à lui.

```rust
struct Udp(UdpTransport);

impl Transport for Udp {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.0.send(to, frame)
    }
    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.0.poll_recv()
    }
}

impl PacedTransport for Udp {
    fn released(&mut self, now: Millis) -> ReleasedBytes {
        ReleasedBytes(self.0.release(now).0)
    }
}

let inner = UdpTransport::bind(local, remote, neighbor)?;
let budget = LinkBudget(inner.budget().0);
let mut link = AeadPskLink::open(
    Udp(inner),
    LinkPeers { local: me, neighbor },
    KeyId::try_from(0)?,
    &Psk::new(key_bytes),
    budget,
    &mut epochs,
)?;
engine.set_link_frame_budget(LINK, FrameBudget(link.budget().0));

// À chaque tour de boucle, avec un débit déclaré sur le lien interne.
let released = link.release(now);
```

## Rotation des clés partagées

`add_key` et `remove_key` changent les clés d'un lien ouvert. La dernière ajoutée est la plus
récente, quel que soit son numéro, et chaque trame l'annonce. Un nœud émet avec la clé annoncée
par son voisin s'il l'a, sinon avec la dernière qu'il a lue, sinon avec la plus récente. Après 16
trames sans en lire une, il essaie les autres clés, une trame sur 4.

Limites :

- **une PSK retirée ne se remet jamais**, sous aucun numéro : d'anciennes trames seraient acceptées
  une seconde fois ;
- chaque clé ayant sa fenêtre anti-rejeu, une trame jamais reçue d'une ouverture antérieure du
  voisin peut être acceptée une fois. Retirer l'ancienne clé y met fin ;
- après une sauvegarde restaurée chez le voisin, il peut refuser nos trames alors que nous lisons
  les siennes. Retirer l'ancienne clé y met fin ;
- sur un lien à sens unique, l'émetteur qui a plusieurs clés continue les essais : un voisin qui
  n'a que la plus récente refuse une trame sur 4 ;
- seul le retrait d'une clé garantit qu'elle ne sert plus.

## XChaCha20-Poly1305, sans stockage fiable

`XChaChaPskLink::open` prend un `Entropy` à la place de l'`EpochStore` : il en tire un préfixe de
16 o, une fois par ouverture, et compte les trames sur 8 o. Une trame porte l'octet de clé, le
préfixe, le compteur et le sceau, soit 41 o de plus que la trame mx. Un voisin redémarré est accepté
aussitôt. Les clés, leur rotation et la clé d'émission suivent les mêmes règles qu'en AES-256-GCM ;
les deux modes ne se lisent pas.

Limites :

- **au-delà de 68 ouvertures du voisin sous une même clé, des trames enregistrées peuvent être
  acceptées de nouveau, et plus d'une fois**, celles de l'ouverture en cours comprises. Les trames
  neuves restent lues. Pour y mettre fin, changer de clé : ajouter la neuve sur chaque nœud, puis
  **retirer** l'ancienne. Le récepteur garde pour chaque clé la fenêtre de 4 ouvertures et le plus
  haut compteur de 64 autres, moins de 2 Ko ;
- après le redémarrage du récepteur, une ancienne trame peut être acceptée une seconde fois ;
- la feature `zeroize` de `chacha20poly1305` efface la sous-clé gardée par le chiffreur, l'état de
  ChaCha20 et la clé à usage unique donnée à Poly1305. Peuvent rester, après chaque trame, l'état de
  Poly1305 et, sur la pile, la clé que XChaCha20 dérive de la sous-clé et du préfixe.

## À garantir par l'hôte

**Une époque ne doit jamais se répéter sous la même PSK, sinon la confidentialité est perdue.**
`EpochStore::next_epoch` l'augmente et l'écrit durablement avant de la rendre, pour tout le nœud.
Après la restauration d'une sauvegarde, changer de PSK avant de rouvrir un lien.

Après un redémarrage du récepteur, qui oublie les trames déjà vues, une ancienne trame d'un lien à
clé partagée peut être acceptée une seconde fois.

**En XChaCha20-Poly1305, l'aléa fourni par `Entropy` ne doit jamais se répéter sous la même PSK,
redémarrage compris : un préfixe répété réemploie des nonces, et la confidentialité est perdue.**

Pour la poignée de main, l'aléa fourni par `Entropy` ne doit jamais se répéter, redémarrage
compris. La clé X25519 du lien est attestée par la clé du nœud, sans expiration : si elle est
volée, l'identité est à révoquer.

`snow` 0.10.3 n'efface aucune des clés qu'il garde : clé X25519 de longue durée, clé éphémère,
clé de chaînage, clés de transport. `NoiseIdentity::new` et chaque état de poignée de main
construit (demande, réponse, troisième message essayé) laissent en mémoire une copie de la clé
X25519 de longue durée. La feature `zeroize` d'`aes-gcm` efface le programme de clés AES et la clé
GHASH que `snow` fait reconstruire à chaque chiffrement ou déchiffrement, pas la clé de 32 o qu'il
conserve.

Vecteurs de référence : `python crates/mx-crypto-link/vecteurs/aead_psk.py` et
`python crates/mx-crypto-link/vecteurs/noise_xx.py`.
