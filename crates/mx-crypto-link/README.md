# mx-crypto-link

Des décorateurs du port `Transport` pour le chiffrement de lien. `no_std` + `alloc`.

| Type | Effet | Surcoût par trame |
|---|---|---|
| `AeadPskLink` | chiffre et authentifie en AES-256-GCM avec une clé partagée | 25 o |
| `ExternalLink` | laisse passer les trames ; une raison est obligatoire | 0 o |

## AES-256-GCM à clé partagée

Le lien ne rend jamais son lien interne en écriture, pour qu'aucune trame ne le contourne.
L'heure lui parvient par `PacedTransport`, que l'hôte implémente sur un type à lui :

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

### Ce que l'hôte doit garantir

- **L'époque.** `EpochStore::next_epoch` augmente, écrit durablement, puis rend la valeur. Un seul
  compteur par nœud, partagé par tous les liens. Si l'écriture échoue, le lien ne s'ouvre pas.
- **Sauvegarde restaurée.** Elle fait reculer l'époque : changer de PSK avant de rouvrir un lien.
- **Époques épuisées** (`EpochError::Exhausted`) : changer de PSK.
- **Compteur épuisé** (2^32 trames) : `send` rend `TransportError::Closed` et plus rien n'est
  reçu. Rouvrir un lien, qui prend une nouvelle époque.

### Ce que le lien ne garantit pas

- La diffusion est refusée : un lien ne sert qu'un voisin, et le destinataire est authentifié.
- Un récepteur redémarré a oublié l'époque et les compteurs vus : une trame ancienne peut être
  acceptée de nouveau. Les opérations restent signées.
- Les longueurs, les instants d'envoi, l'époque et le compteur restent lisibles.
- La PSK et les sous-clés gardées par le lien sont effacées à la destruction. Les copies
  temporaires laissées par la dérivation et par l'appelant ne le sont pas.

Les trames écartées sont comptées par motif dans `LinkStats`. Le format est décrit par D-212
dans `docs/DECISIONS.md`.

## Mode `external`

Pour un lien déjà protégé (tunnel, radio chiffrée). `Reason::parse` refuse un texte vide ou fait
d'espaces ; l'hôte relit la raison par `ExternalLink::reason`. Rien ne vérifie la protection
annoncée.

## Vecteurs de référence

`vecteurs/aead_psk.py` calcule la sous-clé et les trames des tests avec la bibliothèque Python
`cryptography`, sans le crate. Ni les tests ni la CI ne le lancent.

```sh
python crates/mx-crypto-link/vecteurs/aead_psk.py
```
