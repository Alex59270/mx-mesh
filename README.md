# mx : synchronisation et confiance pour réseaux maillés dégradés

Prototype de recherche (Apache 2.0) : journal d'opérations signé en DAG, CRDT, priorités
`Flash` > `Immediate` > `Routine`, réconciliation après partition. Cœur sans
entrées-sorties, indépendant de Zenoh, d'HYDRIS et du stockage.

Aucune logique de contrôle d'armes ou de décision d'engagement : la classe `order` est
une interface vide.

- Architecture : [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- Décisions : [docs/DECISIONS.md](docs/DECISIONS.md)
- Plan : [docs/PLAN.md](docs/PLAN.md)

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
