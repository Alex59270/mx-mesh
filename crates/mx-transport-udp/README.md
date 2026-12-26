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

## Ce que le lien ne fait pas

- Ni chiffrement ni authentification de la source : les trames sont lisibles sur le fil.
- Aucun signal de fin d'émission : l'hôte met `EngineConfig::link_credit_frames` à `None`.
- Une trame de plus de 1 232 octets est refusée (`FrameTooLarge`).
