# `mx-core`

Fondation pure du cœur de **mx** : types du domaine, horloge logique hybride (`Hlc`), valeurs CBOR génériques et encodage/décodage canoniques des opérations, des enveloppes (formes 0 à 2) et des formes compressées (formes 3 à 5).

Voir aussi : [docs/ARCHITECTURE.md](../../docs/ARCHITECTURE.md), [docs/FORMAT.md](../../docs/FORMAT.md), [GLOSSARY.md](../../GLOSSARY.md), [docs/DECISIONS.md](../../docs/DECISIONS.md).

## Rôle dans l'architecture hexagonale

`mx-core` se situe au centre de l'hexagone. Il ne contient **aucune entrée-sortie**, **aucune lecture d'horloge système** et **aucune primitive cryptographique** :

- **Dépendances directes uniques** : `minicbor` `2.3` (feature `alloc`) et `thiserror` `2` (`proptest` `1` uniquement en dépendance de test).
- **Sûreté mémoire et non-panique** : `#![forbid(unsafe_code)]` et refus hors tests (`#![cfg_attr(not(test), deny(...))]`) des 9 lints anti-panique (`clippy::unwrap_used`, `clippy::expect_used`, `clippy::panic`, `clippy::todo`, `clippy::unimplemented`, `clippy::unreachable`, `clippy::indexing_slicing`, `clippy::arithmetic_side_effects`, `clippy::as_conversions`).
- **Pas de port `Codec`** : l'encodage et le décodage sont des fonctions pures directement exposées sur les types du domaine.

## Carte des modules

Tous les sous-modules sont privés et ré-exportés à plat depuis `src/lib.rs` :

| Module | Éléments publics ré-exportés | Rôle |
|---|---|---|
| `src/lib.rs` | `EntityName`, `NameError`, `Millis`, `DataClass`, `UnknownCode`, `Priority`, `PublicKey`, `NodeId`, `OpId`, `Signature`, `Operation`, `OperationError`, `Attestation`, `Envelope`, `VerifiedOp`, `OpMeta`, `CodecError`, `MAX_NAME_LEN` (`40`), `MAX_PARENTS` (`3`) | Types du domaine, noms d'entité, frontière `VerifiedOp` et erreurs de décodage |
| `src/hlc.rs` | `Hlc`, `UnixMillis`, `HlcError`, `DEFAULT_MAX_DRIFT_MS` (`5_000`) | Horodatage logique hybride 64 bits (48 bits de millisecondes Unix, 16 bits de compteur) et plafond de dérive |
| `src/value.rs` | `Value`, `Map`, `MAX_DEPTH` (`32`) | Valeurs CBOR génériques sans flottant ni étiquette, clés de map triées selon RFC 8949 §4.2.1 |
| `src/operation.rs` | Méthodes de `Operation` (`new`, accesseurs, `encode`, `decode`) | Encodage et décodage canoniques d'une opération (tableau CBOR de 8 champs, version fixée à `1`) |
| `src/envelope.rs` | Méthodes de `Envelope` (`encode`, `decode`), `MAX_BATCH_OPS` (`1_024`), `proof_path_len` | Enveloppes canoniques de formes `0` (signature unitaire), `1` (lot entier) et `2` (lot avec preuve) |
| `src/compressed.rs` | `AuthorFingerprint`, `ShortNameId`, `NameRef`, `ParentPrefix`, `OpId::prefix`, `Resolver`, `CompressedOp`, `CompressedUnit`, `CompressedBatch`, `CompressedBatchProof` | Formes compressées sur le fil (`3`, `4`, `5`) et trait pur `Resolver` |

## Invariants « parse, don't validate »

Les champs critiques sont privés afin qu'aucune valeur invalide ne puisse exister en mémoire :

1. **Nom d'entité (`EntityName`)** : construit uniquement par `str::parse`. Vérifie sans allocation préalable exactement 5 segments `[a-z0-9_-]{1,64}` précédés de `/`, une classe valide en 3ᵉ segment (`obs`, `state` ou `order`) et une longueur totale d'au plus `MAX_NAME_LEN` (40 octets, `/` compris).
2. **Opération (`Operation::new`)** : la version est fixée à `1` et la classe est déduite du nom d'entité ; les parents sont triés et dédoublonnés ; une `obs` ne peut citer aucun parent (`OperationError::ObservationWithParents`) et toute opération cite au plus `MAX_PARENTS` (3) parents distincts (`OperationError::TooManyParents`). Une `Operation` construite s'encode ensuite de façon infaillible (`Operation::encode`).
3. **Forme canonique stricte au décodage** : `Value::decode` borne la profondeur à `MAX_DEPTH` (32), refuse flottants, étiquettes, longueurs indéfinies et valeurs simples hors booléens/`null`, puis ré-encode la valeur lue et exige une égalité octet par octet (`CodecError::NonCanonical` sinon). `Operation::decode` contrôle la version avant la forme, vérifie la cohérence entre champ `class` et nom d'entité, et ne trie jamais les parents (`CodecError::UnsortedParents` si non strictement croissants).
4. **Frontière de vérification (`VerifiedOp`)** : seule une `VerifiedOp` entre dans le `Store`. Ses champs sont privés et son unique constructeur est `VerifiedOp::assume_verified`, dont les appelants hors tests sont mécaniquement restreints à `mx-crypto/src` par `xtask check-deps`. `VerifiedOp::to_envelope` produit l'enveloppe canonique de relais (forme `0` ou forme `2`) sans nouvelle signature.
5. **Résolveur pur (`Resolver`)** : trait pur de `mx-core` (et **non** un port de `mx-ports`) qui fournit les candidats d'un `ShortNameId`, d'un `AuthorFingerprint` et d'un `ParentPrefix`. Ses candidats ne sont jamais crus sans vérification cryptographique dans `mx-crypto`.

## Relations entre types

```mermaid
flowchart LR
    Name["EntityName (5 segments, ≤ 40 o)"] --> Op["Operation (8 champs, version 1)"]
    Hlc["Hlc (48 b UnixMillis + 16 b compteur)"] --> Op
    Payload["Value / Map (CBOR canonique, profondeur ≤ 32)"] -. "contenus mx" .-> Op

    Op --> Env0["Envelope::Unit (forme 0)"]
    Op --> Env1["Envelope::Batch (forme 1, 1..=1024 ops)"]
    Op --> Env2["Envelope::BatchProof (forme 2, chemin RFC 9162)"]

    Op --> COp["CompressedOp (NameRef + AuthorFingerprint + ParentPrefix)"]
    COp --> C3["CompressedUnit (forme 3)"]
    COp --> C4["CompressedBatch (forme 4)"]
    COp --> C5["CompressedBatchProof (forme 5)"]

    Resolver["Resolver (candidats nom, auteur, parents)"] -. "reconstruction via rebuild()" .-> COp

    Env0 --> Verify["mx-crypto (ouverture et vérification stricte)"]
    Env1 --> Verify
    Env2 --> Verify
    C3 --> Verify
    C4 --> Verify
    C5 --> Verify

    Verify --> VOp["VerifiedOp (assume_verified réservé à mx-crypto)"]
    VOp -- "to_envelope() (forme 0 ou 2)" --> Env0
    VOp -- "to_envelope() (forme 0 ou 2)" --> Env2
```

## Vérification, exemple et fuzzing

- **Tests et propriétés (`tests/`)** : 13 suites d'intégration (`types.rs`, `names.rs`, `codes.rs`, `hlc.rs`, `no_clock.rs`, `value.rs`, `operation.rs`, `envelope.rs`, `batch_envelope.rs`, `proof_envelope.rs`, `verified_envelope.rs`, `compressed.rs`, `compressed_batch.rs`), incluant des tests de propriété `proptest` et le contrôle statique d'absence d'horloge système (`tests/no_clock.rs`).
- **Étude HLC (`examples/etude_hlc`)** : simulation rejouable des faux rejets HLC sous partition longue selon la dérive d'horloge :
  ```sh
  cargo run --release -p mx-core --example etude_hlc
  ```
- **Cibles fuzz (`fuzz/fuzz_targets/`)** : `decode_value`, `decode_operation`, `decode_envelope` (avec graines dans `fuzz/seeds/`). Les décodeurs des formes compressées (`CompressedUnit::decode`, `CompressedBatch::decode`, `CompressedBatchProof::decode`) sont fuzzés via `fuzz/fuzz_targets/open_compressed.rs`.
