# Architecture

> Statut : **proposition, tranche 0**, en attente de validation. Les propositions `P-n`
> renvoient à [PLAN.md §2](PLAN.md#2-propositions-de-cette-étape-à-valider).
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
disque. Ce sont la façade `matrix` et le simulateur `mx-sim` qui pilotent la boucle.

```mermaid
flowchart TB
  subgraph Hote[Système hôte]
    HY[mx-adapter-hydris]
  end
  F[matrix : façade, NodeConfig, NodeBuilder, boucle]
  SIM[mx-sim : simulation, hors façade]
  subgraph Core[Cœur sans entrées-sorties]
    ENG[mx-engine : machine à états du nœud]
    DAG[mx-dag]
    CRDT[mx-crdt]
    SCH[mx-sched]
    CUS[mx-custody]
    SYN[mx-sync]
  end
  subgraph Contrat[Contrat]
    P[mx-ports : traits]
    M[mx-model : types]
  end
  subgraph Pures[Bibliothèques pures]
    COD[mx-codec-cbor]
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
  F --> ENG
  F --> IO
  SIM --> ENG
  SIM --> SM
  SIM --> TS
  ENG --> DAG
  ENG --> CRDT
  ENG --> CRY
  ENG -. générique sur .-> P
  SCH -. implémente .-> P
  CUS -. implémente .-> P
  SYN -. implémente .-> P
  COD -. implémente .-> P
  IO -. implémente .-> P
  P --> M
```

Tous les crates dépendent de `mx-model`, et ceux qui implémentent ou utilisent un port
dépendent de `mx-ports`. Le moteur est **générique** sur les ports : `matrix` et `mx-sim`
choisissent les implémentations (`mx-sched`, `mx-custody`, `mx-sync`, un `Store`, un
`Codec`, un `Signer`) et les lui donnent. L'assemblage d'un nœud n'existe donc qu'à un
endroit (P-1).

### 4.1 Crates

| Crate | Responsabilité | Dépendances autorisées | Tranche |
|---|---|---|---|
| `mx-model` | types du domaine : `EntityName`, `Operation`, `SignedOp`, `VerifiedOp`, `OpMeta`, `Hlc`, `Millis`, `DataClass`, `Priority`, `OpId`, `NodeId`, `Signature` | aucune (hors `std`, `thiserror`) | 1 (déclarés en 0) |
| `mx-ports` | les traits (voir 4.2) et les types qu'ils échangent | `mx-model` | 1 (déclarés en 0) |
| `mx-codec-cbor` | `Codec` : CBOR déterministe | `mx-model`, `mx-ports`, `minicbor` | 1 |
| `mx-crypto` | `Signer`, vérification stricte et par lot, `OpId` (BLAKE3), racine de Merkle | `mx-model`, `mx-ports`, `blake3`, `ed25519-dalek` | 2 |
| `mx-dag` | journal : insertion causale par entité, têtes, parents manquants | `mx-model`, `mx-ports` | 3 |
| `mx-store-mem` | `Store` en mémoire (tests, simulation) | `mx-model`, `mx-ports` | 3 |
| `mx-engine` | machine à états du nœud : événements en entrée, actions en sortie ; générique sur les ports (P-1) | `mx-model`, `mx-ports`, `mx-crypto`, `mx-dag`, `mx-crdt` | 3, enrichi jusqu'à 6 |
| `mx-crdt` | fusion `obs` (LWW) et `state` (CRDT par deltas) | `mx-model` | 4 |
| `mx-sched` | `Scheduler` : files par priorité, budget d'octets, coalescence `obs` | `mx-model`, `mx-ports` | 5 |
| `mx-custody` | `CustodyPolicy` : garde, acquittements, réémission | `mx-model`, `mx-ports` | 5 |
| `mx-sync` | `Reconciler` : réconciliation par plages, messages bornés (P-2) | `mx-model`, `mx-ports` ; `negentropy` en test seulement | 6 |
| `mx-transport-sim` | `Transport` simulé : perte, latence, partitions, débit | `mx-model`, `mx-ports` | 6 |
| `mx-sim` | simulation déterministe : scénarios (`scenarios/*.toml`), exécuteur à temps virtuel et graine, mesures (D-016) | `mx-model`, `mx-ports`, `mx-engine`, les crates du cœur, `mx-codec-cbor`, `mx-crypto`, `mx-store-mem`, `mx-transport-sim`, `serde`, `toml`, `rand_chacha` ; `mx-fec` si la tranche 10 a lieu | 6 |
| `mx-store-redb` | `Store` persistant | `mx-model`, `mx-ports`, `redb` | 7 |
| `mx-transport-zenoh` | `Transport` Zenoh | `mx-model`, `mx-ports`, `zenoh`, `tokio` | 8 |
| `matrix` | façade : `NodeConfig` (TOML), `NodeBuilder`, `Node`, boucle de pilotage | toutes sauf `mx-sim` et `mx-adapter-hydris` ; `serde`, `toml` ; `mx-store-redb`, `mx-transport-zenoh` et `mx-fec` derrière les fonctionnalités `redb`, `zenoh`, `fec` | 9 |
| `mx-adapter-hydris` | `Adapter` vers HYDRIS | `matrix` | 9 (Q-2b) |
| `mx-fec` | décorateur de `Transport` : RaptorQ (P-3) | `mx-model`, `mx-ports`, `raptorq` | 10, conditionnelle |

**Règle de dépendance** : aucune crate du cœur (`mx-model`, `mx-ports`, `mx-dag`,
`mx-crdt`, `mx-sched`, `mx-custody`, `mx-sync`, `mx-engine`) ne dépend de Zenoh, d'HYDRIS,
d'un stockage précis ni d'un runtime asynchrone. Les bibliothèques pures `mx-codec-cbor` et
`mx-crypto` n'ont pas d'entrées-sorties et sont admises dans le cœur. Un test (`xtask` ou
`cargo deny`) le vérifiera dès la tranche 1.

À la tranche 0, les crates sont vides et ne déclarent encore aucune dépendance : le
workspace refuse les dépendances inutilisées, et chacune est ajoutée par l'issue qui s'en
sert.

### 4.2 Ports

Source de vérité : [`crates/mx-ports/src/lib.rs`](../crates/mx-ports/src/lib.rs), où chaque
trait est documenté. Contrat provisoire, figé à la tranche 1. Résumé :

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
- `Codec` reste un port, mais il définit le format et donc `OpId` : une seule
  implémentation légitime sur un réseau donné.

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
  Note over E: Operation (parents = têtes, HLC)<br/>Codec::encode, OpId = BLAKE3<br/>Signer::sign(contexte ‖ OpId)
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
  Note over E: Codec::decode (rejet du non-canonique)<br/>classe order → rejet (D-011)<br/>vérification stricte (mx-crypto)<br/>contrôle d'accès (Q-1, tranche 5)<br/>HLC ≤ maintenant + dérive max (D-008)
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
- convergence sous 10, 30 et 50 % de perte (simulateur).

## 7. Risques et questions ouvertes

Les risques (R-1 à R-13), avec leur parade et leur tranche, sont suivis dans
[PLAN.md §4](PLAN.md#4-risques). Questions ouvertes :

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
