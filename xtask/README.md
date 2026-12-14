# `xtask`

Outil de développement du dépôt **mx** : contrôles structurels de la CI, garde-fou `PreToolUse` des agents, niveau de risque et tampons d'une branche, verdict `code-review` d'une PR (`check-review`, workflow `.github/workflows/code-review.yml`), statut GitHub Project (`project-status`) et prise d'issue (`claim`).

## Place dans l'architecture

`xtask` n'appartient pas à l'hexagone : il vit hors du cœur et aucun crate n'en dépend. La règle de dépendance du cœur qu'il contrôle est décrite dans [docs/ARCHITECTURE.md §4.1](../docs/ARCHITECTURE.md#41-crates).

## Où est quoi

- Sous-commandes et leurs options : `cargo run -p xtask` (usage), et l'en-tête de chaque module sous `xtask/src/`.
- Contrôles de la CI : `scripts/ci.sh`, et les règles d'écriture de [docs/agents/rust.md](../docs/agents/rust.md).
- Niveau de risque, tampons, porte brouillon / prêt, interdits permanents : [docs/DECISIONS.md](../docs/DECISIONS.md) (D-099, D-100) et [CLAUDE.md](../CLAUDE.md).
- Vocabulaire : [GLOSSARY.md](../GLOSSARY.md).
