# Architecture

> Statut : **tranche 1 livrée ; tranche 2 en cours de finalisation** (leviers de surcoût,
> [FORMAT.md](FORMAT.md), D-073 à D-105) avant le gel du format v1.
> Les propositions `P-n` renvoient à [PLAN.md §2](PLAN.md#2-propositions-de-la-tranche-0-toutes-acceptées).
> Les choix marqués `D-xxx` sont détaillés, avec l'alternative écartée, dans
> [DECISIONS.md](DECISIONS.md).

## 1. Objet et périmètre

Brique de **synchronisation et de confiance** pour réseaux maillés dégradés (coupés,
intermittents, à faible débit), destinée à s'intégrer sous HYDRIS (Project Q) comme plugin
natif.

Dans le périmètre :

- nommage unique des données, journal d'opérations signé (DAG), identité par nœud ;
- fusion convergente des états (CRDT), dernière valeur pour les observations ;
- ordonnancement par priorité sur des liens à budget d'octets très limité ;
- supervision des liens et choix du lien quand un voisin est joignable par plusieurs
  liens (D-053) ;
- réconciliation après partition, garde (custody) des données jusqu'à acquittement, puis
  garde par réplication sur k gardiens (D-054) ;
- métriques du nœud (D-057).

Hors périmètre, définitivement : toute logique de contrôle d'armes ou de décision
d'engagement. La classe `order` est une **interface vide** (D-011).

### Hors périmètre, phases suivantes

Sujets écartés du prototype, pour lesquels un point d'accroche est réservé (D-069). Aucun
code n'est écrit pour eux.

| Extension | Point d'accroche | Contrainte connue |
|---|---|---|
| chiffrement de bout en bout (HPKE, MLS) | contenu chiffré, opaque ; version d'enveloppe (D-019) | pas de chiffrement dans mx v1 (D-089) : un chiffrement par lien est un prérequis de déploiement ([INTEGRATION.md §9](INTEGRATION.md), [SECURITE.md](SECURITE.md) M-1) ; en bout en bout, un relais stocke et relaie sans lire mais ne peut plus fusionner le CRDT, et le surcoût entre dans 196 o |
| Bundle Protocol, mules de données | un `Transport` de plus ; la mule est un gardien (D-054) | aucune |
| valeur de l'information | fonction d'ordre de `mx-sched`, priorité sur le fil inchangée | à concilier avec D-013 |
| cryptographie post-quantique hybride | nouvelle forme de signature, version d'enveloppe (D-019) | hors budget de trame : ML-DSA-44 = 2 420 o (FIPS 204), FN-DSA-512 = 666 o de signature et 897 o de clé publique (L-6) ; v1 n'y évolue pas par simple changement de `version`, mais par changement de modèle (racines de lots + fragmentation, D-095, [FORMAT.md](FORMAT.md)) |
| classe `order` | `OrderHandler` vide (D-011) | aucune logique de commandement, jamais |
| WebAssembly | cœur sans entrées-sorties, sans `getrandom` (D-035, D-044) | compilation `wasm32` du cœur à vérifier |
| homologation | champ `version` (R-9), règle de dépendance | référentiel (FIPS, ANSSI) inconnu |

## 2. Hypothèses sur le réseau

| Contrainte | Hypothèse de dimensionnement |
|---|---|
| Débit | de 1 kbit/s à quelques Mbit/s, très asymétrique |
| Budget de trame | 200 octets pour mx, en-têtes de transport non compris ; une opération courante doit tenir dans une trame, soit une enveloppe d'au plus 196 o (D-046, D-047). Mesure effective de l'essai Zenoh (D-048, [RESULTATS.md](RESULTATS.md)) : 10 à 65 o ajoutés par Zenoh (+28 o UDP/IPv4 = 38 à 93 o d'en-tête de transport), soit une trame de lien nécessaire de **242 o** dans le cas de référence (238 à 293 o selon le cas ; seuil de fragmentation `batch_size` = 214 o hors UDP/IP) |
| Partitions | de quelques secondes à plusieurs jours |
| Topologie | maillée, changeante, sans nœud central garanti |
| Horloges | dérive de plusieurs secondes possible, pas de NTP garanti |
| Nœuds | un nœud peut être perdu ou capturé : sa clé doit pouvoir être exclue |

Conséquence : le cœur doit fonctionner **sans aller-retour obligatoire**, tolérer la perte,
et ne jamais bloquer une donnée urgente derrière une donnée de routine.

## 3. Modèle de données

### 3.1 Nom unique

```
/theatre/cell/class/type/id        ex. /t1/c42/state/track/7f3a
```

- 5 segments exactement ; chaque segment : `[a-z0-9_-]{1,64}` (D-015) ; texte complet de 40 o au plus, `/` compris (`MAX_NAME_LEN = 40`, D-092). Le nom de théâtre d'un registre est limité à 8 o (borne interne à `mx-registry`, D-098) pour que le nom de registre tienne dans 40 o.
- `class` ∈ `obs` | `state` | `order` (D-010).
- Le nom est l'**identifiant d'entité**. La clé Zenoh correspondante est le même nom
  **sans le `/` initial** : Zenoh interdit les clés commençant par `/` ainsi que les
  caractères `* $ ? #` (D-015).

### 3.2 Opération

| Champ | Type | Rôle |
|---|---|---|
| `version` | u8 | version d'opération, 1 au départ |
| `id` | nom d'entité | entité visée (D-005) |
| `parents` | `[OpId]` | au plus 3 têtes connues **de la même entité** au moment de l'écriture (`MAX_PARENTS = 3`, D-006, D-091), en ordre strictement croissant (D-038, D-077) ; préfixe de parent de 16 o en forme compressée (D-084) |
| `hlc` | u64 | horloge logique hybride : 48 bits ms + 16 bits compteur (D-008) |
| `author` | `[u8; 32]` | clé publique Ed25519 de l'auteur |
| `class` | u8 | `obs` / `state` / `order` |
| `priority` | u8 | `Flash` > `Immediate` > `Routine` |
| `payload` | bytes | contenu propre à la classe : opaque pour `obs`, en forme canonique CBOR pour les contenus définis par mx (D-004, D-021) |

- **Encodage** : tableau CBOR positionnel (pas de map), en forme canonique : forme la
  plus courte, longueurs définies, aucun flottant ni étiquette, profondeur maximale
  `MAX_DEPTH = 32` (D-050). Au décodage, l'entrée doit se ré-encoder à l'identique, sinon
  elle est rejetée (D-004). Une `Operation` en mémoire est toujours valide et son encodage
  est infaillible (`Operation::encode`, D-077). L'encodage est un ensemble de fonctions de
  `mx-core`, pas un port (D-017). Les contenus définis par mx (registre, deltas CRDT)
  utilisent la forme canonique des valeurs génériques de `mx-core`, avec clés de map triées
  (D-021). Le contenu d'une `obs` écrite par l'hôte reste opaque. La spécification normative
  octet par octet est dans [FORMAT.md](FORMAT.md) (D-095).
- **Codes sur le fil** : classes `obs` = 0, `state` = 1, `order` = 2 ; priorités
  `Routine` = 0, `Immediate` = 1, `Flash` = 2 ; la classe doit égaler le segment de classe
  du nom (D-023).
- **HLC** : le temps Unix (`UnixMillis`) est passé en paramètre ; un HLC reçu au-delà de
  `maintenant + dérive` (5 000 ms par défaut) est rejeté (D-008, D-022).
- **Identifiant d'opération** : `OpId = SHA-256("mx/v1/op-id" ‖ cbor(op))` (D-005, D-039,
  D-087) ; le format définit 8 contextes de séparation de domaine sans préfixe commun (voir
  [FORMAT.md](FORMAT.md)).
- **Enveloppe** : `[version d'enveloppe, forme, …]`, versionnée indépendamment de
  l'opération (D-019, D-040 ; détail dans [FORMAT.md](FORMAT.md)). Trois **formes
  canoniques** (D-018) :
  - **forme `0` — signature unitaire** (`Envelope::Unit`, par défaut) : Ed25519 sur
    `"mx/v1/sig-op" ‖ OpId` ;
  - **forme `1` — lot entier** (`Envelope::Batch`) : N opérations (`1 ≤ N ≤ 1 024`) d'un
    même auteur et la signature de leur racine de lot ; le récepteur recalcule la racine ;
  - **forme `2` — lot avec preuve** (`Envelope::BatchProof`) : une opération, sa preuve
    d'inclusion et la signature de la racine ; sert au relais d'une opération reçue en lot
    entier, sans re-signer.
- **Formes compressées sur le fil** (formes `3`, `4`, `5`) : selon le principe « compresser
  le fil, pas la forme signée » (D-081), l'`OpId`, la racine de lot et la signature portent
  toujours sur la forme canonique complète, reconstruite par le récepteur avant
  vérification :
  - **forme `3` — unitaire compressée** (`CompressedUnit`), **forme `4` — lot entier
    compressé** (`CompressedBatch`, sans auteur mis en facteur, D-094) et **forme `5` — lot
    avec preuve compressé** (`CompressedBatchProof`) ;
  - leviers retenus : préfixe de parent de 16 o en ordre strictement croissant (D-084,
    D-105), empreinte d'auteur de 4 o (D-085), identifiant court de nom de 8 o ou nom
    complet au choix par opération (D-086, D-092) ;
  - résolution : trait pur `Resolver` dans `mx-core` (non un port) et dictionnaire de noms
    local borné `NameDictionary` dans `mx-crypto` (D-093, D-103) ; les candidats ne sont
    jamais crus sans vérification cryptographique, dans la limite de
    `MAX_RESOLUTION_TRIES = 16` essais (D-102) ; un lot compressé résout aussi ses parents
    internes parmi les entrées antérieures du même lot (D-104).
- **Arbre de Merkle** : structure RFC 9162 sur SHA-256 (D-087), écrit dans `mx-crypto`,
  feuille et nœud séparés par domaine, aucun nœud dupliqué (D-020, D-039).
- **Vérification** : stricte (`verify_strict`, anti-malléabilité, équation sans cofacteur),
  règle normative dans [FORMAT.md](FORMAT.md) et éprouvée par les vecteurs 100 à 111 de
  l'errata RFC 8032 (D-083) ; la vérification groupée (`open_all`) vérifie en stricte chaque
  signature, une à une (D-079) ; les clés d'ordre faible sont refusées. Seule une
  `VerifiedOp`, construite par `VerifiedOp::assume_verified` depuis `mx-crypto` ou des
  tests, entre dans le `Store` (D-025).
- **Spécification normative** : le format sur le fil (forme canonique, formes compressées,
  contextes et hachage SHA-256, règle de vérification, borne de candidats, voie
  post-quantique) est décrit octet par octet dans [FORMAT.md](FORMAT.md) (D-095), qui prime
  sur les lignes ci-dessus en cas de divergence.
- **Format v1 provisoire** : modifiable sans compatibilité jusqu'à son gel en fin de
  tranche 2 dès validation des cibles de surcoût (une `obs` de 64 o et un `state` à
  2 parents de 32 o tiennent en signature unitaire, soit ≤ 196 o, D-033, D-034, D-080).

### 3.3 Classes

| Classe | Sémantique | DAG causal | Perte | Garde |
|---|---|---|---|---|
| `obs` | dernière valeur par entité, ordre `(hlc, author)` ; fusionnable | non : `parents = []` (D-007) | acceptable | non |
| `state` | CRDT par deltas (registre LWW, OR-Set, compteurs, maps) | oui, par entité | **jamais** | oui |
| `order` | réservée, interface vide | — | — | — |

### 3.4 Priorités

`Flash` > `Immediate` > `Routine`, avec priorité stricte, **héritage de priorité** (une
opération `Flash` promeut ses parents encore en attente) et petite réserve anti-famine
pour `Routine` (D-013).

### 3.5 Identité et confiance

- Une paire Ed25519 par nœud ; `NodeId` = clé publique (32 octets).
- Rien n'est stocké ni relayé sans vérification de signature.
- **Registre de clés** (`mx-registry`, tranches 1 et 2, D-026 à D-029, D-074, D-085, D-098) :
  - l'**ancre de confiance** est une liste de clés d'administration fixée par la
    configuration ; chacune suffit seule pour enrôler ou révoquer (D-027) ; une clé
    d'administration ne peut pas être enrôlée mais peut être révoquée (D-074) ;
  - **enrôlement** et **révocation** sont des opérations `state`, priorité `Flash`, sur
    `/{theatre}/_mx/state/key/{empreinte de la clé sur 64 bits}` (théâtre d'au plus 8 o,
    borne interne à `mx-registry`), la clé complète dans le contenu ; la cellule `_mx` est réservée
    aux clés d'administration (D-029, D-098) ;
  - une révocation porte un **horizon de révocation** (HLC) : les opérations de la clé
    au-delà sont rejetées partout, y compris celles déjà reçues ; horizon 0 = coupure
    totale, y compris pour un HLC 0 (D-074) ; une clé révoquée ne se réenrôle pas (D-026,
    D-028) ;
  - le registre ne fait que croître et sa fusion est une union, donc convergente ; il répond
    à « la clé K est-elle autorisée pour une opération d'HLC h ? » (`is_authorized`) et
    fournit les clés enrôlées correspondant à une empreinte d'auteur (`author_candidates`,
    D-085) pour la résolution des formes compressées.
- **Question ouverte (Q-1, reste)** : les droits par préfixe (`/t1/c42/...`). Le registre
  ne donne qu'une autorisation binaire par théâtre ; le port `AccessPolicy` est prévu à la
  tranche 5. Le branchement du registre dans le moteur (rejet à la réception, retrait de la
  fusion CRDT) se fait aux tranches 3 à 5.

## 4. Architecture hexagonale

Le cœur est **sans entrées-sorties (sans-IO)** (D-002) : une machine à états qui reçoit
des événements (octets reçus, écriture locale, tic d'horloge) et produit des actions
(trames à émettre, état à publier). Pas d'`async`, pas de runtime, pas de réseau, pas de
disque. Ce sont la façade `matrix` et le simulateur `mx-sim` qui pilotent la boucle.

```mermaid
flowchart TB
  subgraph Hote[Systèmes hôtes]
    HY[mx-adapter-hydris]
    COT[mx-adapter-cot]
  end
  F[matrix : façade, NodeConfig, NodeBuilder, boucle]
  SIM[mx-sim : simulation, hors façade]
  subgraph Core[Cœur sans entrées-sorties]
    ENG[mx-engine : machine à états du nœud]
    DAG[mx-dag]
    CRDT[mx-crdt]
    REG[mx-registry]
    SCH[mx-sched]
    CUS[mx-custody]
    SYN[mx-sync]
    LNK[mx-link]
    MET[mx-metrics]
  end
  subgraph Contrat[Contrat]
    P[mx-ports : traits]
    M[mx-core : types et forme canonique]
  end
  subgraph Pures[Bibliothèques pures]
    CRY[mx-crypto]
  end
  subgraph IO[Adaptateurs d'entrées-sorties]
    SM[mx-store-mem]
    SR[mx-store-redb]
    TS[mx-transport-sim]
    TZ[mx-transport-zenoh]
    FEC[mx-fec : décorateur de Transport]
  end
  HY --> F
  COT --> F
  F --> ENG
  F --> IO
  SIM --> ENG
  SIM --> SM
  SIM --> TS
  ENG --> DAG
  ENG --> CRDT
  ENG --> CRY
  ENG --> REG
  ENG --> LNK
  ENG --> MET
  REG --> CRY
  ENG -. générique sur .-> P
  SCH -. implémente .-> P
  CUS -. implémente .-> P
  SYN -. implémente .-> P
  CRY -. implémente Signer .-> P
  IO -. implémente .-> P
  P --> M
```

Tous les crates dépendent de `mx-core`, et ceux qui implémentent ou utilisent un port
dépendent de `mx-ports`. Le moteur est **générique** sur les ports : `matrix` et `mx-sim`
choisissent les implémentations (`mx-sched`, `mx-custody`, `mx-sync`, un `Store`, un
`Signer`) et les lui donnent. L'encodage n'est pas un port : le moteur appelle `mx-core`
directement (D-017). L'assemblage d'un nœud n'existe donc qu'à un endroit (P-1).

### 4.1 Crates

| Crate | Responsabilité | Dépendances autorisées | Tranche |
|---|---|---|---|
| `mx-core` | types du domaine (`EntityName`, `Operation`, `Envelope`, `Attestation`, `VerifiedOp`, `OpMeta`, `Hlc`, `UnixMillis`, `Millis`, `DataClass`, `Priority`, `OpId`, `PublicKey`, `NodeId`, `Signature`), formes compressées et résolution (`CompressedOp`, `CompressedUnit`, `CompressedBatch`, `CompressedBatchProof`, `Resolver`, `AuthorFingerprint`, `ShortNameId`, `NameRef`, `ParentPrefix`), valeurs génériques (`Value`, `Map`), bornes (`MAX_NAME_LEN`, `MAX_PARENTS`, `MAX_DEPTH`, `MAX_BATCH_OPS`), validation des noms, HLC, encodage et décodage canoniques, `CodecError` (D-017, D-019, D-021, D-022, D-050, D-077, D-081, D-084 à D-086, D-091, D-092) | `minicbor`, `thiserror` | 1, 2 |
| `mx-ports` | les traits (voir 4.2) et les types qu'ils échangent ; figé en fin de tranche 1 (D-031, D-045, D-051, D-078) | `mx-core`, `thiserror` | 1 |
| `mx-crypto` | `Signer`, `OpId` (SHA-256), signature unitaire, vérification stricte et groupée (`open_all`), arbre de Merkle RFC 9162 et preuves, lot entier et lot avec preuve, formes compressées 3 à 5 (compression et résolution, `MAX_RESOLUTION_TRIES`), `NameDictionary`, empreintes (`key_fingerprint`, `author_fingerprint`, `name_short_id`) (D-018, D-020, D-079, D-083 à D-087, D-093, D-094, D-098, D-102 à D-104) | `mx-core`, `mx-ports`, `sha2` (`default-features = false`), `ed25519-dalek` 3 (`fast`, `zeroize`), `thiserror` | 1, 2 |
| `mx-registry` | registre de clés : enrôlements, révocations, horizon, empreinte 64 bits dans le nom (borne interne de 8 o sur le théâtre), requête d'autorisation (`is_authorized`) et candidats par empreinte d'auteur (`author_candidates`) (D-026 à D-029, D-074, D-085, D-098) | `mx-core`, `mx-crypto`, `thiserror` | 1, 2 |
| `mx-dag` | journal : insertion causale par entité, têtes, parents manquants | `mx-core`, `mx-ports` | 3 |
| `mx-store-mem` | `Store` en mémoire (tests, simulation) | `mx-core`, `mx-ports` | 3 |
| `mx-engine` | machine à états du nœud : événements en entrée, actions en sortie ; générique sur les ports (D-065). Les événements `LinkUp`, `LinkDown`, `FrameReceived` et l'action `Send` portent un identifiant de lien dès la tranche 3 (D-051) | `mx-core`, `mx-ports`, `mx-crypto`, `mx-registry`, `mx-dag`, `mx-crdt` ; `mx-metrics` (6) ; `mx-link` (11) | 3, enrichi jusqu'à 11 |
| `mx-crdt` | fusion `obs` (LWW) et `state` (CRDT par deltas), recalculable en excluant un auteur révoqué (D-028) | `mx-core` | 4 |
| `mx-sched` | `Scheduler` : files par priorité stricte, réserve `Routine` (D-013), budget d'octets, coalescence `obs` ; en tranche 11, choix du lien par classe, fonction pure (D-053) | `mx-core`, `mx-ports` ; le PRD de la tranche 11 fixe où vit le type « état des liens » (D-053) | 5, 11 |
| `mx-custody` | `CustodyPolicy` : garde, acquittements, réémission ; garde par réplication : `StaticPolicy` (k fixe, gardiens déclarés), accusé de garde, état « sécurisé » ; `ScoredPolicy`, quotas et purge en tranche 7 (D-054) | `mx-core`, `mx-ports` | 5, 7 |
| `mx-sync` | `Reconciler` : réconciliation par plages, messages bornés (D-066) ; `NaiveHeads`, ligne de base (D-056) | `mx-core`, `mx-ports` ; `negentropy` en test seulement | 6 |
| `mx-metrics` | compteurs et instantané rendus par le moteur (octets par classe et par lien, réémissions, rejets par motif, files), sans export (D-057) | `mx-core` | 6 |
| `mx-transport-sim` | `Transport` simulé : perte, latence, partitions, débit ; plusieurs liens par paire (une instance par lien) et fenêtres de disponibilité (D-055) | `mx-core`, `mx-ports` | 6 |
| `mx-sim` | simulation déterministe : scénarios (`scenarios/*.toml`, liens multiples et fenêtres, D-055), exécuteur à temps virtuel et graine, mesures (D-016) | `mx-core`, `mx-ports`, `mx-engine`, les crates du cœur, `mx-metrics`, `mx-crypto`, `mx-registry`, `mx-store-mem`, `mx-transport-sim`, `serde`, `toml`, `rand_chacha` ; `mx-fec` si la tranche 10 a lieu | 6 |
| `mx-store-redb` | `Store` persistant ; suppression pour la purge, ajoutée au port par décision (D-051, D-054) | `mx-core`, `mx-ports`, `redb` | 7 |
| `mx-transport-zenoh` | `Transport` Zenoh : une session par lien, mode « au mieux », congestion `drop` (D-058) | `mx-core`, `mx-ports`, `zenoh`, `tokio` | 8 |
| `matrix` | façade : `NodeConfig` (TOML), `NodeBuilder`, `Node`, boucle de pilotage (D-068) ; export JSON des métriques, Prometheus derrière la fonctionnalité `prometheus` (D-057) | toutes sauf `mx-sim` et les adaptateurs ; `serde`, `toml` ; `mx-store-redb`, `mx-transport-zenoh` et `mx-fec` derrière les fonctionnalités `redb`, `zenoh`, `fec` ; crates d'export à fixer au PRD de la tranche 9 | 9 |
| `mx-adapter-hydris` | `Adapter` vers HYDRIS (D-061) | `matrix` | 9 (Q-2b) |
| `mx-adapter-cot` | `Adapter` Cursor-on-Target : XML CoT → `obs` compactes (D-063) | `matrix`, un analyseur XML | 9 |
| `mx-fec` | décorateur de `Transport` : RaptorQ ; redondance selon la perte mesurée (D-067) | `mx-core`, `mx-ports`, `raptorq` | 10, conditionnelle |
| `mx-link` | supervision des liens : signes de vie, suspicion phi accrual, pertes, RTT, débit estimé, ETX, sondes indirectes, classification lien coupé / nœud perdu / partition ; temps reçu en paramètre (D-053) | `mx-core` | 11 |

Hors des crates : `bench/` à la racine (Docker Compose, profils `tc netem`, scripts) pour le
banc réel de la tranche 13 ; il ne contient pas de code Rust (D-059). Les adaptateurs vivent
sous `crates/` (D-072).

**Règle de dépendance** : aucune crate du cœur (`mx-core`, `mx-ports`, `mx-crypto`,
`mx-registry`, `mx-dag`, `mx-crdt`, `mx-sched`, `mx-custody`, `mx-sync`, `mx-engine`,
`mx-metrics`, `mx-link`) ne
dépend de Zenoh, d'HYDRIS, d'un stockage précis ni d'un runtime asynchrone. La règle est une
**liste blanche de crates externes par crate du cœur** (D-017, D-035) : `minicbor` et
`thiserror` pour `mx-core`, `thiserror` pour `mx-ports` et `mx-registry`, `sha2`
(`default-features = false`), `ed25519-dalek` (`fast`, `zeroize`) et `thiserror` pour
`mx-crypto` (D-087), etc. Le contrôle est en place via `xtask` (`check-deps`, qui vérifie
aussi que `VerifiedOp::assume_verified` n'est appelé que par `mx-crypto` et du code de test,
D-025 ; `check-core-lints` ; `check-hygiene`).

À la tranche 0, les crates étaient vides et ne déclaraient aucune dépendance : le workspace
refuse les dépendances inutilisées (`cargo::unused_dependencies = "deny"`), et chacune est
ajoutée par l'issue qui s'en sert.

### 4.2 Ports

Source de vérité : [`crates/mx-ports/src/lib.rs`](../crates/mx-ports/src/lib.rs), où chaque
trait est documenté. Contrat **figé** à la fin de la tranche 1 (D-031, D-045, D-051,
D-078). Résumé :

```rust
// Pas de port Codec : l'encodage canonique est un ensemble de fonctions de mx-core
// (D-017, D-031).

pub trait Signer {
    fn public_key(&self) -> PublicKey;
    fn sign(&self, msg: &[u8]) -> Signature;
}
// La vérification est une fonction pure de mx-crypto, pas un port.

pub trait Store {
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError>; // idempotent
    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError>;
    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError>;
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError>;
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError>;
    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize)
        -> Result<Vec<SyncKey>, StoreError>; // parcours ordonné pour la réconciliation
}

pub trait Scheduler { // une instance par lien
    fn enqueue(&mut self, item: Outgoing);
    fn promote(&mut self, id: &OpId, to: Priority); // héritage de priorité (D-013)
    fn next_frame(&mut self, budget_bytes: usize) -> Option<Frame>;
}

pub trait CustodyPolicy {
    fn take_custody(&mut self, op: &OpMeta, from: &NodeId, now: Millis) -> bool;
    fn on_ack(&mut self, op: &OpId, by: &NodeId);
    fn due_for_retransmit(&mut self, now: Millis) -> Vec<OpId>;
}

pub trait Reconciler {
    fn initiate(&mut self, store: &dyn Store, peer: &NodeId, budget_bytes: usize)
        -> Result<SyncMessage, StoreError>;
    fn handle(&mut self, store: &dyn Store, peer: &NodeId, msg: &SyncMessage,
              budget_bytes: usize) -> Result<ReconcileStep, ReconcileError>;
    // ReconcileStep : réponse éventuelle + OpId à envoyer + OpId à demander
}

pub trait Transport { // implémenté par les adaptateurs, piloté par la façade
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError>;
    fn poll_recv(&mut self) -> Option<(NodeId, Frame)>; // émetteur annoncé, non authentifié
}

pub trait Adapter { // côté système hôte, implémenté par l'intégrateur
    fn poll_write(&mut self) -> Option<LocalWrite>;
    fn publish(&mut self, update: EntityUpdate);
}

pub trait OrderHandler {} // volontairement vide, aucune implémentation (D-011)
```

Écarts par rapport à l'esquisse de la version précédente de ce document (P-6) :

- `Store` reçoit et rend des `VerifiedOp` : le type porte l'invariant « rien n'est stocké
  sans vérification ». `sync_keys` remplace « itération ordonnée pour la réconciliation ».
- `Scheduler::promote` rend explicite l'héritage de priorité de D-013 ; une instance par
  lien.
- `CustodyPolicy` prend `now: Millis`, du temps local monotone, et non un `Hlc` : une
  échéance de réémission ne voyage pas et n'a pas à être ordonnée entre nœuds.
  `take_custody` prend `&mut self`, puisqu'elle arme une réémission.
- `Reconciler` reçoit le `Store` à parcourir et le budget d'octets d'une trame.
- `Adapter::poll_write` remplace `on_local_write` : la façade relève les écritures de
  l'hôte, au lieu d'appeler une méthode d'écriture sur l'adaptateur.
- Le port `Codec` et `CodecError` sont retirés (D-017, D-031) : un port implémenté par
  `mx-core` créerait un cycle avec `mx-ports`, et le format, qui définit `OpId`, n'a
  qu'une implémentation légitime. L'encodage devient des fonctions de `mx-core`.

Après le gel (D-051) : chaque ajout à un port passe par une décision, dans la tranche qui
en a besoin (requête « l'opération est-elle sécurisée ? » de `CustodyPolicy` en tranche 5,
suppression dans `Store` en tranche 7). `Transport` ne change pas pour les multi-liens :
une instance par lien, et c'est le moteur qui porte l'identifiant de lien dès la tranche 3.

## 5. Flux d'une opération

Le moteur reçoit des **événements** et rend des **actions**. Leur liste exacte est fixée à
la tranche 3 ; la forme visée est :

| Événement (entrée) | Action (sortie) |
|---|---|
| `LocalWrite(write, now)` | `Send { to, frame }` |
| `FrameReceived { from, frame, now }` | `Publish(update)` |
| `Tick(now)` | |
| `LinkUp(peer)`, `LinkDown(peer)` | |

La boucle de la façade (ou de `mx-sim`, en temps virtuel) :

```text
répéter :
    tant que Adapter::poll_write() rend une écriture : moteur ← LocalWrite
    tant que Transport::poll_recv() rend une trame    : moteur ← FrameReceived
    moteur ← Tick(maintenant)
    pour chaque action : Send → Transport::send ; Publish → Adapter::publish
```

### 5.1 Écriture locale `state`

```mermaid
sequenceDiagram
  participant H as Hôte (Adapter)
  participant F as matrix
  participant E as mx-engine
  participant S as Store
  participant C as CustodyPolicy
  participant Q as Scheduler (par lien)
  F->>H: poll_write()
  H-->>F: LocalWrite
  F->>E: LocalWrite(write, now)
  E->>S: heads(entity)
  Note over E: Operation (parents = têtes, au plus 3 ; HLC)
  Note over E: mx-core encodage canonique ; OpId = SHA-256 (mx-crypto)
  Note over E: Signer::sign(contexte ‖ OpId) ; compression éventuelle sur le fil (formes 3 à 5)
  E->>S: insert(VerifiedOp)
  Note over E: fusion CRDT (mx-crdt)
  E->>C: take_custody(meta, soi, now)
  E->>Q: enqueue(Outgoing), promote(parents) si Flash
  E-->>F: Publish(update), puis Send(trame) quand un lien a du budget
  F->>H: publish(update)
```

Une écriture `obs` suit le même chemin, sans parents ni garde ; la file de l'ordonnanceur
ne garde que la dernière `obs` de chaque entité.

### 5.2 Réception

```mermaid
sequenceDiagram
  participant T as Transport
  participant F as matrix
  participant E as mx-engine
  participant S as Store
  T-->>F: poll_recv() → (émetteur, trame)
  F->>E: FrameReceived
  Note over E: mx-core décodage (rejet du non-canonique)
  Note over E: forme compressée → résolution (dictionnaire, registre, journal, borne 16 essais)
  Note over E: classe order ou cellule _mx de l'hôte → rejet (D-011, D-029)
  Note over E: vérification stricte (verify_strict, unitaire ou une à une, mx-crypto)
  Note over E: registre auteur autorisé à cet HLC (mx-registry) ; AccessPolicy (tranche 5)
  Note over E: HLC ≤ maintenant + dérive max (D-022)
  alt parents absents
    Note over E: mise en attente, demande ciblée des parents
    E-->>F: Send(demande)
  else parents présents
    E->>S: insert(VerifiedOp)
    Note over E: fusion CRDT, garde, mise en file pour les autres liens
    E-->>F: Publish(update), Send(acquittement)
  end
```

### 5.3 Retour de partition

`LinkUp(peer)` → `Reconciler::initiate` → échange de messages bornés par le budget d'une
trame → `to_send` est mis en file avec la priorité de chaque opération (les `Flash`
partent d'abord) ; `to_request` produit des demandes ciblées. Les plages `Flash` sont
réconciliées en premier (P-2).

### 5.4 Échéances

`Tick(now)` → `CustodyPolicy::due_for_retransmit(now)` → les opérations échues sont remises
en file. La réconciliation périodique se déclenche de la même façon.

## 6. Mesures attendues

Chaque tranche mesure ce qui la concerne et le note dans son résumé :

- surcoût en octets par opération (en-tête, signature, preuve de lot) ;
- coût CPU de la signature et de la vérification par opération et par lot ;
- octets et allers-retours nécessaires pour converger après une partition de N opérations ;
- délai de livraison `Flash` sous charge `Routine` saturante ;
- débit utile, délai et convergence sous 5, 10, 20, 30 et 50 % de perte (simulateur) ;
- temps de détection d'une coupure de lien.

Les quatre chiffres qui comptent (D-060) : surcoût par opération (tranches 1 et 2) ;
rattrapage par plages contre `NaiveHeads` (tranche 6) ; délai `Flash` sur liens
hétérogènes (tranche 11) ; pertes et reconvergence HYDRIS seul contre HYDRIS avec mx
(tranche 14). Le détail par tranche est dans [PLAN.md §1](PLAN.md#1-découpage-par-tranches).

## 7. Risques et questions ouvertes

Les risques (R-1 à R-15), avec leur parade et leur tranche, sont suivis dans
[PLAN.md §4](PLAN.md#4-risques). Questions ouvertes :

- **Q-1** (EN PARTIE FERMÉE) : l'enrôlement et la révocation de clés sont tranchés
  (D-026 à D-029, registre en tranche 1) ; reste la politique d'accès par préfixe
  (`AccessPolicy`, tranche 5). Voir 3.5.
- **Q-2a** (FERMÉE) : API publique d'HYDRIS. Protobuf sur gRPC (`projectqai/proto`) ;
  envoi d'entités via `WorldService.push` ; plugins TypeScript via `attach()` de
  `@projectqai/proto/device`. Sources : <https://projectqai.github.io/docs/developer> et
  <https://projectqai.github.io/docs/developer/plugins>.
- **Q-2b** (OUVERTE) : plugins natifs. Hypothèses non documentées, issues d'une lecture du
  code au commit du 9 novembre 2026 : connexion par `HYDRIS_SERVER` / `HYDRIS_TOKEN` ;
  `WatchEntities` en diff ; `Controller.origin` pour les nœuds étrangers ; restriction
  d'écriture du builtin federation dans `engine/world.go`. S'y ajoutent (D-061) : plugin
  natif Rust sur le modèle de `plugins/ros2` ; désactivation ou encadrement de la
  fédération intégrée (pas de double synchronisation) ; point d'extension à demander à
  Project Q, écrit dans `INTEGRATION.md` ; signature des octets protobuf tels qu'émis. À
  confirmer ou corriger par `integrateur-hydris` (décision D-NNN) avant toute
  implémentation de `mx-adapter-hydris`.
