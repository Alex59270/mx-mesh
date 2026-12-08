# `mx-registry`

Registre des clés autorisées d'un théâtre pour **mx** : enrôlements et révocations signés par une clé d'administration, horizon de révocation.

## Place dans l'hexagone

`mx-registry` est une bibliothèque pure du cœur, sans entrées-sorties ni horloge : il dépend de `mx-core` et de `mx-crypto`. Le moteur l'interroge pour savoir si une clé est autorisée à un HLC donné ; il fournit aussi les candidats de clé à la résolution des formes compressées.

## Où est quoi

- Le registre et ses erreurs : la rustdoc, `cargo doc -p mx-registry --open`.
- Le format sur le fil, dont les opérations de registre (§9) : [docs/FORMAT.md](../../docs/FORMAT.md).
- Crates, dépendances autorisées, tranches, modèle de confiance : [docs/ARCHITECTURE.md §4.1](../../docs/ARCHITECTURE.md#41-crates) et §3.5.
- Menaces : [docs/SECURITE.md](../../docs/SECURITE.md).
- Vocabulaire : [GLOSSARY.md](../../GLOSSARY.md). Choix : [docs/DECISIONS.md](../../docs/DECISIONS.md).
