# `mx-crypto`

Primitives cryptographiques pures du cœur de **mx** : hachage séparé par domaine, signature Ed25519, vérification stricte, arbre de Merkle, scellement et ouverture des enveloppes, compression et résolution des formes compressées.

## Place dans l'hexagone

`mx-crypto` est une bibliothèque pure, sans entrées-sorties ni aléa système. Elle implémente le port `Signer` de `mx-ports` et construit les `VerifiedOp`, seul type admis dans le `Store` : après vérification d'une enveloppe reçue, ou en scellant une écriture locale. Le seul autre code de production qui en construit est `mx-store-redb`, à la relecture de son journal.

## Où est quoi

- Fonctions, types, erreurs : la rustdoc, `cargo doc -p mx-crypto --open`.
- Hachage, signatures, Merkle, formes compressées, vérification : [docs/FORMAT.md](../../docs/FORMAT.md).
- Crates, dépendances autorisées, tranches : [docs/ARCHITECTURE.md §4.1](../../docs/ARCHITECTURE.md#41-crates).
- Mesures du surcoût : [docs/RESULTATS.md](../../docs/RESULTATS.md) ; tableau rejouable par `cargo run -p mx-crypto --example surcout`.
- Vocabulaire : [GLOSSARY.md](../../GLOSSARY.md). Choix : [docs/DECISIONS.md](../../docs/DECISIONS.md).
