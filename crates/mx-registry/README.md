# `mx-registry`

Registre de clés autorisées par théâtre, conçu comme un CRDT croissant sans entrées-sorties : union des enrôlements et minimum des horizons de révocation.

Voir aussi : [docs/FORMAT.md](../../docs/FORMAT.md), [docs/ARCHITECTURE.md](../../docs/ARCHITECTURE.md), [docs/SECURITE.md](../../docs/SECURITE.md), [GLOSSARY.md](../../GLOSSARY.md), [docs/DECISIONS.md](../../docs/DECISIONS.md).

## Rôle et propriétés

- **Bibliothèque pure du cœur** : aucune entrée-sortie ni horloge ; dépendances directes uniques `mx-core`, `mx-crypto` et `thiserror` `2` (`proptest` `1` en test) ; `#![forbid(unsafe_code)]` et 9 lints anti-panique hors tests.
- **CRDT croissant et indépendant de l'ordre** : l'état du registre retient l'ensemble des enrôlements `(clé, auteur, HLC)` et le plus petit horizon de révocation connu par clé. La validité est évaluée à la requête (`is_authorized`), jamais figée à l'entrée ; `merge` est commutatif, associatif et idempotent.
- **Hors périmètre d'engagement** : ne traite jamais la classe `order`.

## Modèle et format des opérations de registre

Chaque `Registry` est borné à un **théâtre** (au plus 8 octets — limite interne `MAX_THEATRE_LEN = 8`, non exportée publiquement — et segment valide `[a-z0-9_-]`) et à une **ancre de confiance** (ensemble de clés d'administration distinctes des clés de nœud).

Une opération de registre est une `VerifiedOp` respectant toutes les contraintes suivantes :

- **Nom d'entité** : `/{theatre}/_mx/state/key/{16 hexadécimaux minuscules}`, où la cellule réservée est `_mx`, la classe `state`, le type `key`, et le dernier segment l'empreinte `KeyFingerprint` (8 octets, contexte `mx/v1/key-name`) de la clé visée.
- **Priorité** : `Priority::Flash` obligatoire (`parents` ignorés par `admit`).
- **Auteur** : doit appartenir à l'ancre de confiance.
- **Contenu CBOR canonique** :
  - **Enrôlement** : map `{0: 0, 2: clé (32 octets)}`.
  - **Révocation** : map `{0: 1, 1: horizon (u64), 2: clé (32 octets)}`.
- **Contrôles sur la clé visée** :
  - toute clé illisible ou faible (`mx_crypto::UsableKey`) est refusée ;
  - une clé d'administration ne peut **pas** être enrôlée (`RegistryError::AdministrationKey`), mais **peut** être révoquée ;
  - une révocation d'horizon `0` réalise une **coupure totale** : aucune opération de la clé n'est valide, y compris à `Hlc::from_raw(0)`.

## API publique

### Méthodes de `Registry`

| Méthode | Rôle |
|---|---|
| `Registry::new(theatre, anchor)` | Crée un registre vide pour `theatre` (≤ 8 octets, segment valide) et son ancre de confiance |
| `Registry::admit(&mut self, op: &VerifiedOp)` | Valide les contrôles d'entrée et enregistre l'enrôlement ou la révocation (registre inchangé en cas d'erreur) |
| `Registry::merge(&mut self, other: &Self)` | Fusionne deux registres de même théâtre et de même ancre (union des enrôlements, minimum des horizons) |
| `Registry::is_authorized(&self, key, hlc) -> bool` | Vrai si `key` n'est pas clé d'administration, n'est pas révoquée à `hlc`, et possède au moins un enrôlement dont l'auteur n'était pas révoqué à l'HLC de cet enrôlement |
| `Registry::author_candidates(&self, fingerprint) -> Vec<PublicKey>` | Rend en ordre croissant les clés enrôlées dont l'empreinte d'auteur (4 o) vaut `fingerprint`, sans filtrer par révocation (l'autorisation reste à `is_authorized`) |

### Variantes de `RegistryError` (`#[non_exhaustive]`, 14 variantes)

| Variante | Condition de rejet |
|---|---|
| `InvalidTheatre(NameError)` | Nom de théâtre invalide dans `Registry::new` |
| `TheatreTooLong { max, found }` | Théâtre de plus de 8 octets dans `Registry::new` |
| `ForeignTheatre { expected, found }` | Opération destinée à un autre théâtre |
| `MalformedName(EntityName)` | Nom hors de `/{theatre}/_mx/state/key/{16 hex}` |
| `WrongClass(DataClass)` | Classe différente de `state` |
| `WrongPriority(Priority)` | Priorité différente de `Flash` |
| `AuthorOutsideAnchor(PublicKey)` | Auteur absent de l'ancre de confiance |
| `InvalidContent(CodecError)` | Contenu CBOR non canonique ou mal formé |
| `UnknownContent(Value)` | Contenu autre que `{0: 0, 2: clé}` ou `{0: 1, 1: horizon, 2: clé}` |
| `KeyMismatch { name, key }` | L'empreinte de la clé du contenu ne correspond pas à celle du nom |
| `Key(KeyError)` | Clé visée illisible ou d'ordre faible (`UsableKey`) |
| `AdministrationKey(PublicKey)` | Tentative d'enrôlement d'une clé de l'ancre |
| `MismatchedTheatre { expected, found }` | Fusion de deux registres de théâtres différents |
| `MismatchedAnchor { expected, found }` | Fusion de deux registres d'ancres différentes |

## Validation `admit` et cycle de vie d'une clé

```mermaid
flowchart TD
    Op["VerifiedOp reçue dans admit()"] --> C1["Théâtre, forme /{theatre}/_mx/state/key/{16 hex}, state, Flash, auteur dans l'ancre"]
    C1 -- "Échec" --> Err["RegistryError (état inchangé)"]
    C1 -- "OK" --> C2["Décodage CBOR canonique + cohérence KeyFingerprint + UsableKey"]
    C2 -- "Échec" --> Err
    C2 -- "Enrôlement {0: 0, 2: clé}" --> C3{"Clé visée dans l'ancre ?"}
    C3 -- "Oui" --> ErrAdmin["RegistryError::AdministrationKey"]
    C3 -- "Non" --> Enrol["Union dans enrolments[clé] ← (auteur, hlc_enrôlement)"]
    C2 -- "Révocation {0: 1, 1: horizon, 2: clé}" --> Rev["revocations[clé] ← min(existant, horizon)"]

    Enrol --> Eval["Requête is_authorized(clé, hlc)"]
    Rev --> Eval

    Eval --> R1{"Clé hors ancre ET non révoquée à hlc ? (horizon 0 ou hlc au-delà de l'horizon : refus)"}
    R1 -- "Non" --> Deny["Refusée (false)"]
    R1 -- "Oui" --> R2{"Au moins un enrôlement dont l'admin n'est pas révoquée à hlc_enrôlement ?"}
    R2 -- "Non" --> Deny
    R2 -- "Oui" --> Allow["Autorisée (true)"]
```

## Tests et fuzzing

- **Suites d'intégration (`tests/registry/`)** :
  - `controls.rs` : contrôles d'entrée de `new` et `admit` ;
  - `enrolment.rs` et `revocation.rs` : enrôlements, horizons, coupure totale (`horizon = 0`), révocation de clé d'administration ;
  - `evaluation.rs` : règles d'évaluation de `is_authorized` ;
  - `convergence.rs` : propriétés CRDT (commutativité, associativité, idempotence, indépendance à l'ordre de réception, `proptest`) ;
  - `resolution.rs` : résolution d'empreinte d'auteur (`author_candidates`) pour la forme compressée ;
  - `vector.rs` et `seeds.rs` : vecteurs de référence et graines de test.
- **Cible fuzz (`fuzz/fuzz_targets/`)** : `registry_content` (avec graines dans `fuzz/seeds/registry_content/`).
