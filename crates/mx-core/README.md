# `mx-core`

Fondation pure du cœur de **mx** : types du domaine, horloge logique hybride, valeurs génériques et encodage canonique de l'opération, de l'enveloppe et des formes compressées.

## Place dans l'hexagone

`mx-core` est au centre : tous les crates en dépendent, il ne dépend d'aucun autre crate de mx. Il ne fait aucune entrée-sortie et ne lit aucune horloge. Il ne définit pas de port : l'encodage est un ensemble de fonctions.

## Où est quoi

- Types, invariants, erreurs : la rustdoc, `cargo doc -p mx-core --open`.
- Le format sur le fil : [docs/FORMAT.md](../../docs/FORMAT.md).
- Crates, dépendances autorisées, tranches : [docs/ARCHITECTURE.md §4.1](../../docs/ARCHITECTURE.md#41-crates).
- Vocabulaire : [GLOSSARY.md](../../GLOSSARY.md). Choix : [docs/DECISIONS.md](../../docs/DECISIONS.md).
