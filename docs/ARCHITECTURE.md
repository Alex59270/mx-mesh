# Architecture

> Statut : **proposition, tranche 0**, en attente de validation.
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
- réconciliation après partition, garde (custody) des données jusqu'à acquittement.

Hors périmètre, définitivement : toute logique de contrôle d'armes ou de décision
d'engagement. La classe `order` est une **interface vide** (D-011).

## 2. Hypothèses sur le réseau

| Contrainte | Hypothèse de dimensionnement |
|---|---|
| Débit | de 1 kbit/s à quelques Mbit/s, très asymétrique |
| Trame utile | ≥ 200 octets ; une opération courante doit tenir dans une trame |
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

- 5 segments exactement ; chaque segment : `[a-z0-9_-]{1,64}` (D-015).
- `class` ∈ `obs` | `state` | `order` (D-010).
- Le nom est l'**identifiant d'entité**. La clé Zenoh correspondante est le même nom
  **sans le `/` initial** : Zenoh interdit les clés commençant par `/` ainsi que les
  caractères `* $ ? #` (D-015).

### 3.2 Opération

| Champ | Type | Rôle |
|---|---|---|
| `version` | u8 | version du format, 1 au départ |
| `id` | nom d'entité | entité visée (D-005) |
| `parents` | `[Hash32]` | têtes connues **de la même entité** au moment de l'écriture (D-006) |
| `hlc` | u64 | horloge logique hybride : 48 bits ms + 16 bits compteur (D-008) |
| `author` | `[u8; 32]` | clé publique Ed25519 de l'auteur |
| `class` | u8 | `obs` / `state` / `order` |
| `priority` | u8 | `Flash` > `Immediate` > `Routine` |
| `payload` | bytes | contenu propre à la classe, lui-même en CBOR déterministe |

- **Encodage** : tableau CBOR positionnel (pas de map), forme préférée la plus courte,
  longueurs définies, aucun flottant dans l'en-tête : déterministe au sens RFC 8949 §4.2
  par construction. Au décodage, l'octet-chaîne doit se ré-encoder à l'identique, sinon
  il est rejeté (D-004).
- **Identifiant d'opération** : `OpId = BLAKE3(contexte ‖ cbor(op))`, avec séparation de
  domaine (D-005).
- **Signature** : Ed25519 sur `contexte_sig ‖ OpId`, vérification stricte
  (`verify_strict`, anti-malléabilité). Signature par lots possible : racine de Merkle
  signée (D-009).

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
- **Question ouverte (Q-1)** : l'autorisation d'écrire sous un préfixe
  (`/t1/c42/...`) et l'exclusion d'une clé compromise demandent une politique d'accès.
  Elle ne figure pas dans la liste des traits imposés : je propose un port
  `AccessPolicy` à la tranche 5.

## 4. Architecture hexagonale

Le cœur est **sans entrées-sorties (sans-IO)** (D-002) : une machine à états qui reçoit
des événements (octets reçus, écriture locale, tic d'horloge) et produit des actions
(trames à émettre, état à publier). Pas d'`async`, pas de runtime, pas de réseau, pas de
disque. Ce sont les adaptateurs qui pilotent la boucle.

```mermaid
flowchart LR
  subgraph Adapters_in[Adaptateurs entrants]
    H[mx-adapter-hydris]
  end
  subgraph Core[Cœur sans-IO]
    M[mx-model] --> P[mx-ports]
    P --> DAG[mx-dag]
    P --> CRDT[mx-crdt]
    P --> SCH[mx-sched]
    P --> CUS[mx-custody]
    P --> SYN[mx-sync]
  end
  subgraph Adapters_out[Adaptateurs sortants]
    COD[mx-codec-cbor]
    CRY[mx-crypto]
    SM[mx-store-mem]
    SR[mx-store-redb]
    TS[mx-transport-sim]
    TZ[mx-transport-zenoh]
  end
  F[matrix : façade] --> Core
  F --> Adapters_out
  H --> F
  SIM[mx-sim : simulation, hors façade] --> Core
  SIM --> TS
```

### 4.1 Crates

| Crate | Responsabilité | Dépendances autorisées | Tranche |
|---|---|---|---|
| `mx-model` | types du domaine : `EntityName`, `Operation`, `Hlc`, `DataClass`, `Priority`, `OpId`, `NodeId` | aucune (hors `std`, `thiserror`) | 1 |
| `mx-ports` | les traits (voir 4.2) | `mx-model` | 1 |
| `mx-codec-cbor` | `Codec` : CBOR déterministe | `mx-ports`, `minicbor` | 1 |
| `mx-crypto` | `Signer`, vérification, BLAKE3, arbre de Merkle | `mx-ports`, `blake3`, `ed25519-dalek` | 2 |
| `mx-dag` | journal : insertion causale, têtes, parents manquants | `mx-ports` | 3 |
| `mx-store-mem` | `Store` en mémoire (tests, simulation) | `mx-ports` | 3 |
| `mx-crdt` | fusion `obs` (LWW) et `state` (CRDT par deltas) | `mx-model` | 4 |
| `mx-sched` | `Scheduler` : files par priorité, budget d'octets, coalescence `obs` | `mx-ports` | 5 |
| `mx-custody` | `CustodyPolicy` : garde, acquittements, réémission | `mx-ports` | 5 |
| `mx-sync` | `Reconciler` : réconciliation d'ensembles après partition | `mx-ports` | 6 |
| `mx-transport-sim` | `Transport` simulé : perte, latence, partitions, débit | `mx-ports` | 6 |
| `mx-sim` | simulation déterministe : format des scénarios (`scenarios/*.toml`), exécuteur à temps virtuel et graine, collecte des mesures ; hors cœur, non réexporté par `matrix` (D-016) | `mx-model`, `mx-ports`, `mx-dag`, `mx-crdt`, `mx-sched`, `mx-custody`, `mx-sync`, `mx-codec-cbor`, `mx-crypto`, `mx-store-mem`, `mx-transport-sim`, `serde`, `toml`, `rand_chacha` | 6 |
| `mx-store-redb` | `Store` persistant | `mx-ports`, `redb` | 7 |
| `mx-transport-zenoh` | `Transport` Zenoh | `mx-ports`, `zenoh`, `tokio` | 8 |
| `matrix` | façade : assemble cœur et adaptateurs, API publique | toutes sauf `mx-sim` | 9 |
| `mx-adapter-hydris` | `Adapter` vers HYDRIS | `matrix` | 9 (Q-2b) |

**Règle de dépendance** : aucune crate du cœur (`mx-model`, `mx-ports`, `mx-dag`,
`mx-crdt`, `mx-sched`, `mx-custody`, `mx-sync`) ne dépend de Zenoh, d'HYDRIS, d'un
stockage précis ni d'un runtime asynchrone. Un test (`xtask` ou `cargo deny`) le vérifiera
dès la tranche 1.

### 4.2 Ports (esquisse, à figer à la tranche 1)

```rust
pub trait Codec {
    fn encode(&self, op: &Operation) -> Vec<u8>;
    fn decode(&self, bytes: &[u8]) -> Result<Operation, CodecError>; // rejette le non-canonique
}

pub trait Signer {
    fn node_id(&self) -> NodeId;
    fn sign(&self, msg: &[u8]) -> Signature;
}
// La vérification est une fonction pure de mx-crypto, pas un port.

pub trait Store {
    fn insert(&mut self, op: SignedOp) -> Result<Inserted, StoreError>;
    fn get(&self, id: &OpId) -> Result<Option<SignedOp>, StoreError>;
    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError>;
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<SignedOp>, StoreError>;
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError>;
    // + itération ordonnée pour la réconciliation
}

pub trait Scheduler {
    fn enqueue(&mut self, item: Outgoing);
    fn next_frame(&mut self, budget_bytes: usize) -> Option<Frame>;
}

pub trait CustodyPolicy {
    fn take_custody(&self, op: &OpMeta, from: &NodeId) -> bool;
    fn on_ack(&mut self, op: &OpId, by: &NodeId);
    fn due_for_retransmit(&mut self, now: Hlc) -> Vec<OpId>;
}

pub trait Reconciler {
    fn initiate(&mut self, peer: &NodeId) -> SyncMessage;
    fn handle(&mut self, peer: &NodeId, msg: SyncMessage) -> ReconcileStep; // réponse + OpId à demander/envoyer
}

pub trait Transport { // implémenté par les adaptateurs, piloté par `matrix`
    fn send(&mut self, to: Destination, frame: Frame) -> Result<(), TransportError>;
    fn poll_recv(&mut self) -> Option<(NodeId, Frame)>;
}

pub trait Adapter { // côté système hôte (HYDRIS)
    fn on_local_write(&mut self, write: LocalWrite);
    fn publish(&mut self, update: EntityUpdate);
}
```

## 5. Flux principaux

**Écriture locale `state`** : l'adaptateur émet une écriture → le cœur lit les têtes de
l'entité → construit l'opération (HLC, parents) → encode, hache, signe → `Store::insert`
→ CRDT appliqué → `Scheduler::enqueue` selon la priorité → `CustodyPolicy` arme la
réémission.

**Réception** : trame → décodage canonique → vérification de signature → (Q-1) contrôle
d'accès → si des parents manquent, mise en attente et demande ciblée → sinon insertion,
fusion CRDT, publication vers l'adaptateur, acquittement.

**Retour de partition** : `Reconciler::initiate` → échange de résumés compacts →
transfert des seules opérations manquantes, `Flash` d'abord.

## 6. Mesures attendues

Chaque tranche mesure ce qui la concerne et le note dans son résumé :

- surcoût en octets par opération (en-tête, signature, preuve de lot) ;
- coût CPU de la signature et de la vérification par opération et par lot ;
- octets et allers-retours nécessaires pour converger après une partition de N opérations ;
- délai de livraison `Flash` sous charge `Routine` saturante ;
- convergence sous 10, 30 et 50 % de perte (simulateur).

## 7. Risques et questions ouvertes

- **Q-1** : politique d'accès et révocation de clés (voir 3.5).
- **Q-2a** (FERMÉE) : API publique d'HYDRIS. Protobuf sur gRPC (`projectqai/proto`) ;
  envoi d'entités via `WorldService.push` ; plugins TypeScript via `attach()` de
  `@projectqai/proto/device`. Sources : <https://projectqai.github.io/docs/developer> et
  <https://projectqai.github.io/docs/developer/plugins>.
- **Q-2b** (OUVERTE) : plugins natifs. Hypothèses non documentées, issues d'une lecture du
  code au commit du 9 novembre 2026 : connexion par `HYDRIS_SERVER` / `HYDRIS_TOKEN` ;
  `WatchEntities` en diff ; `Controller.origin` pour les nœuds étrangers ; restriction
  d'écriture du builtin federation dans `engine/world.go`. À confirmer ou corriger par
  `integrateur-hydris` (décision D-NNN) avant toute implémentation de `mx-adapter-hydris`.
- **R-1** : le surcoût fixe par opération est important pour un lien à 1 kbit/s
  (`author` 32 o + signature 64 o + `parents` 32 o chacun). Une compression d'en-tête
  (index court d'auteur par cellule) sera mesurée à la tranche 6.
- **R-2** : la signature par lots ne fait gagner de la bande passante que si le lot
  voyage entier (D-009).
- **R-3** : nom du projet, voir D-001.
