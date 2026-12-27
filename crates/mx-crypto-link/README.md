# mx-crypto-link

Chiffrement de lien : des décorateurs du port `Transport` de `mx-ports`, entre le moteur et
l'adaptateur de transport. `AeadPskLink` chiffre avec une clé partagée ; `ExternalLink` laisse
passer les trames d'un lien protégé ailleurs.

Sources : D-134, D-197 et D-212 dans [`docs/DECISIONS.md`](../../docs/DECISIONS.md), place du crate
dans [`docs/ARCHITECTURE.md`](../../docs/ARCHITECTURE.md), comportement dans la rustdoc.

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

## À garantir par l'hôte

**Une époque ne doit jamais se répéter sous la même PSK, sinon la confidentialité est perdue.**
`EpochStore::next_epoch` l'augmente et l'écrit durablement avant de la rendre, pour tout le nœud.
Après la restauration d'une sauvegarde, changer de PSK avant de rouvrir un lien.

Vecteurs de référence : `python crates/mx-crypto-link/vecteurs/aead_psk.py`.
