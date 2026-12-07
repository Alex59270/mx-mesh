# `mx-crypto`

Primitives cryptographiques pures du cœur de **mx** : hachage séparé par domaine, signataire Ed25519 (`Ed25519Signer`), vérification stricte anti-malléabilité, arbre de Merkle RFC 9162 et preuves d'inclusion, scellement et ouverture des enveloppes canoniques (formes 0 à 2) et des formes compressées (formes 3 à 5), dictionnaire de noms.

Voir aussi : [docs/FORMAT.md](../../docs/FORMAT.md), [docs/ARCHITECTURE.md](../../docs/ARCHITECTURE.md), [docs/RESULTATS.md](../../docs/RESULTATS.md), [GLOSSARY.md](../../GLOSSARY.md), [docs/DECISIONS.md](../../docs/DECISIONS.md).

## Rôle et garanties

- **Pur, sans entrées-sorties ni aléa système** : dépendances directes uniques `mx-core`, `mx-ports`, `sha2` `0.11` (`default-features = false`), `ed25519-dalek` `3` (`default-features = false`, features `fast` et `zeroize` uniquement — sans `batch` ni `getrandom`) et `thiserror` `2` (`proptest` `1` en test).
- **Sûreté** : `#![forbid(unsafe_code)]` et les 9 lints anti-panique hors tests.
- **Point unique de certification** : `mx-crypto/src` est le **seul** code de production autorisé par `xtask check-deps` à appeler `VerifiedOp::assume_verified`.
- **Signature toujours sur la forme canonique** : les formes compressées (3, 4, 5) n'introduisent aucun nouvel algorithme ; le récepteur reconstruit la forme canonique de chaque opération avant de recalculer `OpId`, racine de lot et signature.

## Carte des modules

Tous les sous-modules sont privés et ré-exportés à plat dans `src/lib.rs` :

| Module | Éléments publics / clés | Rôle |
|---|---|---|
| `src/hash.rs` | `key_fingerprint`, `KeyFingerprint`, `domain_hash` *(interne)* | SHA-256 séparé par domaine (`contexte ‖ données`) sur 8 contextes sans préfixe commun ; empreinte de clé 8 octets / 16 hexadécimaux minuscules (`mx/v1/key-name`) |
| `src/signer.rs` | `Ed25519Signer` (`from_seed`) | Implémentation de `mx_ports::Signer` dérivée d'une graine de 32 octets sans source d'aléa système |
| `src/unit.rs` | `op_id`, `UsableKey`, `KeyError`, `SealError`, `OpenError`, `seal`, `open`, `open_all`, `verify_strict` *(interne)* | Identifiant d'opération (`mx/v1/op-id`), rejet des clés faibles/invalides (`UsableKey`), vérification stricte une à une (sans `verify_batch`), forme 0 et vecteurs 100–111 de l'errata RFC 8032 |
| `src/merkle.rs` | `tree`, `root_from_proof` *(internes)* | Arbre de Merkle RFC 9162 §2.1 sans duplication de nœud impair (`mx/v1/merkle-leaf`, `mx/v1/merkle-node`) |
| `src/batch.rs` | `seal_batch`, `seal_batch_proof`, `open_batch`, `open_proof` | Formes 1 (lot entier) et 2 (lot avec preuve), signature de `"mx/v1/sig-batch-root" ‖ N ‖ racine` ; `open_batch` calcule l'`Attestation::BatchProof` de chaque opération pour le relais |
| `src/names.rs` | `NameDictionary`, `Learned` | Dictionnaire borné (`NonZeroUsize`) `ShortNameId` → `EntityName` ; éviction des entrées inactives les plus anciennes d'abord, conflit collant exigeant le nom complet (`requires_full_name`) |
| `src/compressed.rs` | `author_fingerprint`, `name_short_id`, `compress`, `compress_short`, `open_compressed`, `CompressError`, `ResolveError`, `MAX_RESOLUTION_TRIES` (`16`) | Empreinte d'auteur 4 o (`mx/v1/author-fp`), identifiant court de nom 8 o (`mx/v1/name-id`), compression et ouverture de la forme 3 |
| `src/compressed_batch.rs` | `compress_batch`, `compress_batch_short`, `compress_proof`, `compress_proof_short`, `open_compressed_batch`, `open_compressed_proof`, `BatchResolveError`, `UnresolvedEntry` | Compression et ouverture des formes 4 et 5 ; `open_compressed_batch` résout aussi les préfixes de parents citant des entrées antérieures du même lot |

### Contextes de séparation de domaine

Les 8 contextes sont testés dans `src/hash.rs` pour garantir qu'aucun n'est préfixe d'un autre :

- `mx/v1/op-id` — calcul d'`OpId` ;
- `mx/v1/merkle-leaf` et `mx/v1/merkle-node` — feuilles et nœuds internes de l'arbre de Merkle ;
- `mx/v1/sig-op` et `mx/v1/sig-batch-root` — messages signés (forme unitaire et racine de lot) ;
- `mx/v1/key-name` — empreinte 8 o de clé dans les noms d'entité du registre ;
- `mx/v1/author-fp` — empreinte d'auteur 4 o de la forme compressée ;
- `mx/v1/name-id` — identifiant court de nom 8 o de la forme compressée.

## Flux d'ouverture d'une forme compressée (formes 3, 4, 5)

```mermaid
flowchart TD
    In["Réception CompressedUnit (3), CompressedBatch (4) ou CompressedBatchProof (5)"] --> Kind{"Forme ?"}

    Kind -- "Formes 3 ou 5" --> ResU["Resolver : nom, auteur, parents"]
    ResU --> MissU{"Référence sans candidat ?"}
    MissU -- "Oui" --> ErrUnresU["ResolveError::Unresolved"]
    MissU -- "Non" --> CapU{"Combinaisons supérieures à 16 ?"}
    CapU -- "Oui" --> ErrTooManyU["ResolveError::TooManyCandidates"]
    CapU -- "Non" --> Rebuild["Reconstruction canonique et calcul op_id / racine Merkle"]

    Kind -- "Forme 4" --> Mix{"Auteurs mixtes ?"}
    Mix -- "Oui" --> ErrMix["BatchResolveError::MixedAuthors"]
    Mix -- "Non" --> Auth{"Auteur sans candidat ?"}
    Auth -- "Oui" --> ErrUnresA["BatchResolveError::Unresolved (parents en position 0)"]
    Auth -- "Non" --> AuthCap{"Plus de 16 auteurs ?"}
    AuthCap -- "Oui" --> ErrTooManyB["BatchResolveError::TooManyCandidates"]
    AuthCap -- "Non" --> Step["Boucle par entrée : Resolver et parents internes antérieurs"]
    Step --> StepCap{"Combinaisons supérieures à 16 à cette étape ?"}
    StepCap -- "Oui" --> ErrTooManyB
    StepCap -- "Non" --> Done{"Fin de boucle : aucune combinaison complète et au moins un manquant ?"}
    Done -- "Oui" --> ErrUnresB["BatchResolveError::Unresolved"]
    Done -- "Non" --> Rebuild

    Rebuild --> Verify["UsableKey + verify_strict sur la forme canonique"]
    Verify -- "Échec sur toutes les combinaisons" --> ErrSig["InvalidSignature"]
    Verify -- "Succès" --> Out["VerifiedOp (assume_verified) avec Attestation::Unit ou BatchProof"]
```

En formes `3` et `5`, toute référence sans candidat renvoie `Unresolved` **avant** le contrôle de la borne `MAX_RESOLUTION_TRIES` (`16`). En forme `4` (`open_compressed_batch`), après le contrôle `MixedAuthors` et la présence d'au moins un candidat d'auteur, la résolution avance entrée par entrée dans l'ordre du fil et un dépassement de `16` combinaisons sur une étape coupe **immédiatement** avec `TooManyCandidates` avant le renvoi éventuel d'`Unresolved` final (voir `docs/FORMAT.md` §9.5 et §9.6).

## Vecteurs de référence, mesures et fuzzing

- **Vecteurs de référence et tests (`tests/`)** :
  - `tests/vectors.rs` (forme 0), `tests/batch_vectors.rs` (forme 1), `tests/proof_vectors.rs` (forme 2), vecteurs 100 à 111 de l'errata RFC 8032 dans `src/unit.rs` ;
  - suites dédiées : `key.rs`, `key_fingerprint.rs`, `signer.rs`, `open.rs`, `open_all.rs`, `batch.rs`, `proof.rs`, `names.rs`, `compressed.rs`, `compressed_batch.rs`, `stats.rs`, `surcout.rs`.
- **Tableau du surcoût (`examples/surcout`)** : calcule la taille sur le fil des opérations de référence (`examples/surcout/reference.rs`) :
  ```sh
  cargo run -p mx-crypto --example surcout
  ```
- **Benchmarks (`benches/surcout.rs`)** : chronomètre scellement et ouverture par opération (5 passes de 1 000 mesures) :
  ```sh
  cargo bench -p mx-crypto --bench surcout
  ```
- **Cibles fuzz (`fuzz/fuzz_targets/`)** : `open_envelope`, `open_all`, `open_compressed`.
