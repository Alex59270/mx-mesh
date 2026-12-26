# mx-transport-udp

Le port `Transport` sur UDP : une instance et une socket par lien, synchrone, non bloquante, sans
runtime asynchrone.

## Deux nœuds dans deux terminaux

```sh
cargo run -p mx-transport-udp --example deux_noeuds -- a
cargo run -p mx-transport-udp --example deux_noeuds -- b
```

Chaque nœud écrit une observation toutes les 2 s et affiche ce qu'il publie. Par défaut `a` est
sur `127.0.0.1:47001` et `b` sur `127.0.0.1:47002` ; pour deux machines, ajouter l'adresse locale
puis l'adresse distante :

```sh
cargo run -p mx-transport-udp --example deux_noeuds -- a 0.0.0.0:47001 192.168.1.20:47002
```

L'exemple est une démonstration, pas une configuration : clés publiques, stockage en mémoire,
aucun contrôle d'accès (`AllowAll`).

## MTU et débit déclarés

```rust
let mut link = UdpTransport::bind(local, remote, neighbor)?
    .with_mtu(Mtu(1_500))?
    .with_rate(BitsPerSecond(rate));
engine.set_link_frame_budget(LINK, FrameBudget(link.budget().0));

// À chaque tour de boucle, après avoir émis les `Action::Send` :
let released = link.release(monotonic_now);
if released.0 > 0 {
    let bytes = ReleasedBytes(released.0); // celui de `mx-engine`
    engine.handle(Event::LinkReady { link: LINK, bytes, now })?;
    // puis émettre les `Action::Send` rendues
}
```

Le budget est le MTU déclaré moins les en-têtes IP et UDP de l'adresse distante (28 o en IPv4,
48 o en IPv6) ; sous 200 o, `with_mtu` refuse le lien. Sans MTU déclaré, il est de 1 232 o. Avec un
débit déclaré, le crédit du moteur reste actif : trop haut, il ne retient rien ; trop bas, il bride
le lien.

## Ce que le lien ne fait pas

- Ni chiffrement ni authentification de la source : les trames sont lisibles sur le fil.
- Aucun signal de fin d'émission : sans débit déclaré, l'hôte met
  `EngineConfig::link_credit_frames` à `None`.
- Une trame plus longue que le budget du lien est refusée (`FrameTooLarge`).
