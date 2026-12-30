# mx-crypto-link

Chiffrement de lien : des décorateurs du port `Transport` de `mx-ports`, entre le moteur et
l'adaptateur de transport. `AeadPskLink` chiffre avec des clés partagées, trois actives au plus ;
`XChaChaPskLink` fait de même pour un nœud sans stockage fiable ; `ExternalLink` laisse passer les
trames d'un lien protégé ailleurs. `NoiseLink` est le mode `noise` avec un voisin :
poignée de main `Noise_XX` (`Handshake`), trames de données de 25 o de surcoût, ouverture,
remplacement, renouvellement et fermeture de la session de lien dits à l'hôte. La session est
renouvelée toutes les 24 h (réglable), sans coupure pour le moteur. Son répondeur ne garde aucun état
par demande. Une session de lien qu'aucune trame n'a prouvée peut être fermée ; une trame
illisible après un silence fait émettre une nouvelle demande ; la session remplacée reste lisible
un temps borné.

La règle d'emploi du mode `noise` est dans
[`docs/INTEGRATION.md`](../../docs/INTEGRATION.md) : ne pas la suivre peut bloquer le lien sans
erreur.

**Essayé** : en simulation à temps simulé, et entre deux moteurs sur des sockets UDP de la boucle
locale. **Pas essayé** : une vraie radio, une petite carte. Aucun mode n'est donc choisi par défaut,
`noise` compris (D-240, D-256).

Sources : D-134, D-197, D-212, D-226, D-227, D-228, D-247, D-255, D-256 et D-268 dans
[`docs/DECISIONS.md`](../../docs/DECISIONS.md), place du crate dans
[`docs/ARCHITECTURE.md`](../../docs/ARCHITECTURE.md), comportement dans la rustdoc.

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

## Clé partagée : quel type

`AeadPskLink` pour un nœud qui conserve ses époques d'un démarrage à l'autre, `XChaChaPskLink` pour
un nœud sans stockage fiable ; les deux ne se lisent pas. Rotation et limites : la rustdoc de ces
types, [`docs/INTEGRATION.md`](../../docs/INTEGRATION.md) §9, D-227 et D-247 dans
[`docs/DECISIONS.md`](../../docs/DECISIONS.md), L-40 dans
[`docs/LIMITES.md`](../../docs/LIMITES.md).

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

Le lien donne à `snow` son propre chiffre AES-GCM, qui efface sa clé à sa destruction : après la
durée de garde de la session remplacée (au plus tard au `poll` qui la suit), à la fermeture, à
l'abandon d'une poignée de main non confirmée et à la destruction du lien. Exception : un lien au
compteur d'envoi épuisé (2^64 trames, théorique) ne mène plus la poignée de main, et ses clés
restent jusqu'à sa destruction.

`snow` 0.10.3 n'efface rien de ce qu'il garde lui-même : clé X25519 de longue durée, clé éphémère,
clé de chaînage, dernière clé de poignée de main, ni les secrets X25519 partagés et les clés de
transport passés par la pile. Une trame lue peut y laisser la clé de réception, même après la
destruction du lien.
**La clé de chaînage restée en mémoire suffit à recalculer les clés de transport d'une session,
effacées ou non.** `NoiseIdentity::new` et chaque état de poignée de main construit (demande,
réponse, troisième message essayé) laissent en mémoire une copie de la clé X25519 de longue durée.
Le détail est dans [`docs/SECURITE.md`](../../docs/SECURITE.md).

Vecteurs de référence : `python crates/mx-crypto-link/vecteurs/aead_psk.py` et
`python crates/mx-crypto-link/vecteurs/noise_xx.py`.
