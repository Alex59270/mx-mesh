# `mx-ports`

Contrat de l'architecture hexagonale : les traits que le cœur de **mx** appelle ou que les adaptateurs implémentent, et les types qu'ils échangent.

## Place dans l'hexagone

`mx-ports` est entre le cœur et le monde extérieur : parmi les crates de mx, il ne dépend que de `mx-core`. Les crates qui implémentent un port ou le font fonctionner en dépendent. L'encodage, la vérification cryptographique et le résolveur de formes compressées ne sont pas des ports.

## Où est quoi

- Chaque port, qui l'implémente, qui l'appelle, les règles communes : la rustdoc, `cargo doc -p mx-ports --open`.
- Crates, dépendances autorisées, tranches : [docs/ARCHITECTURE.md §4.1](../../docs/ARCHITECTURE.md#41-crates).
- Implémenter `Adapter` pour un système hôte : [docs/INTEGRATION.md §6](../../docs/INTEGRATION.md).
- Vocabulaire : [GLOSSARY.md](../../GLOSSARY.md). Choix : [docs/DECISIONS.md](../../docs/DECISIONS.md).
