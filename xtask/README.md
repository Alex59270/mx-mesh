# `xtask`

Outil de développement du dépôt **mx** : contrôles structurels et documentaires (`check-docs`) de la CI, garde-fou `PreToolUse` des agents, licences de ce que `mx-node` lie (`licences`), niveau de risque et tampons d'une branche, verdict `code-review` d'une PR (`check-review`, workflow `.github/workflows/code-review.yml`), statut GitHub Project (`project-status`) prise d'issue (`claim`) et tableau comparatif entre séances de mesure (`compare-sessions`, voir `scripts/mesures-seances.sh`).

## Place dans l'architecture

`xtask` n'appartient pas à l'hexagone : il vit hors du cœur et aucun crate n'en dépend. La règle de dépendance du cœur qu'il contrôle est décrite dans [docs/ARCHITECTURE.md §4.1](../docs/ARCHITECTURE.md#41-crates).

## Où est quoi

- Sous-commandes et leurs options : `cargo run -p xtask` (usage), et l'en-tête de chaque module sous `xtask/src/`.
- Contrôles de la CI : `scripts/ci.sh`, `scripts/ci.ps1`, et les règles d'écriture de [docs/agents/rust.md](../docs/agents/rust.md).
- Contrôle documentaire (`check-docs`, `xtask/src/docs.rs`) :
  - termes interdits hors historique (`blake3`, insensible à la casse) : autorisés uniquement dans les archives (`docs/DECISIONS.md`, `docs/questions/`, `docs/brief/`) ou sur une ligne balisée `<!-- historique -->` / `<!-- historique: raison -->` ;
  - existence des `D-NNN` cités dans `docs/`, `GLOSSARY.md`, `UNDERSTANDING.md` et `crates/*/README.md` (y compris les entrées `D-NNN réservée` de `docs/DECISIONS.md`) ;
  - concordance entre `docs/ARCHITECTURE.md` §4.1 (`existe` / `prévu`) et les répertoires de `crates/` ;
  - interdiction d'en-tête `> Statut :` hors `docs/FORMAT.md` et `UNDERSTANDING.md` ;
  - largeur des lignes de prose de `docs/*.md` bornée à 100 caractères (hors tableaux, blocs de code, titres, commentaires HTML, liens/URLs et balises `<!-- historique... -->` ; sous-répertoires d'archives, de cours, d'agents et de recherche exemptés).
- Niveau de risque, tampons, porte brouillon / prêt, interdits permanents : [docs/DECISIONS.md](../docs/DECISIONS.md) (D-099, D-100) et [CLAUDE.md](../CLAUDE.md).
- Vocabulaire : [GLOSSARY.md](../GLOSSARY.md).
