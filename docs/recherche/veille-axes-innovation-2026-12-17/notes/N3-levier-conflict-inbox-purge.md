# N3 — Levier Conflict Inbox / MVR, Purge T7a & Atomicité (`4.1` + `4.2` + `4.3` + `4.4`)

> **Date** : 2026-12-17 · **Commit audité** : `3c51011` (`main`, post-refactors `D-129` et cadrage `D-137`..`D-148`)  
> **Portée** : note technique approfondie pour `docs/recherche/veille-axes-innovation-2026-12-17/`. **Ne décide rien seule** — prépare les cadrages T5/T7a/T9a et les compléments `docs/INTEGRATION.md`.  
> **Crates audités** : `mx-ports`, `mx-store-mem`, `mx-dag`, `mx-crdt`, `mx-core`, `mx-engine`.

---

## 1. Audit du code réel (`mx-store-mem`, `mx-dag`, `mx-crdt`, `mx-ports`, `mx-engine`)

### 1.1 Le port `Store` (`crates/mx-ports/src/lib.rs`)

Le trait `Store` (`L183-298`, vérifié *object-safe* par `crates/mx-ports/tests/contract.rs:121`) expose six méthodes obligatoires et trois méthodes indexées avec repli par défaut via `scan_sync_keys` (`L302-315`) :

| Méthode | Signature / Rôle | État réel |
|---|---|---|
| `insert` (`L193`) | `(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError>` | Idempotent ; remplace une `obs` plus ancienne, conserve tout `state`. |
| `get` (`L200`) | `(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError>` | Lecture unitaire par `OpId`. |
| `heads` (`L208`) | `(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError>` | Opérations `state` de `entity` qu'aucune autre op ne cite comme parent. |
| `latest_obs` (`L216`) | `(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError>` | Dernière `obs` retenue selon `(hlc, author, OpId)`. |
| `missing_parents` (`L223`) | `(&self) -> Result<Vec<OpId>, StoreError>` | Parents cités mais absents du `Store`. |
| `sync_keys` (`L231`) | `(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError>` | Pagination ordonnée par `(Hlc, OpId)` pour la future réconciliation (`mx-sync`). |
| `ops_by_prefix`, `entity_ops`, `entities_by_author` (`L242-297`) | Indexation ajoutée par `D-129` | Surchargés en $O(\log N)$ dans `MemStore`. |

**Constat clé pour T7a** : le port `Store` ne possède aujourd'hui **aucune primitive de suppression, de purge d'opérations `state`, ni de stockage/lecture d'instantané superficiel** (prévu à l'issue de la tranche 7a par `D-051` et `docs/ARCHITECTURE.md` §4.2). Côté adaptateur, `Adapter::publish(&mut self, update: EntityUpdate)` (`L414`) ne transporte que `{ entity: EntityName, hlc: Hlc, value: Vec<u8> }` (`L121-128`) : aucun canal de signalement de conflit ou d'anomalie n'existe dans `mx-ports`.

### 1.2 Représentation dans `mx-store-mem` (`crates/mx-store-mem/src/lib.rs`)

`MemStore` (`L30-39`) maintient huit structures en mémoire :

```rust
pub struct MemStore {
    ops: HashMap<OpId, VerifiedOp>,
    op_ids: BTreeSet<OpId>,
    state_ops: HashMap<EntityName, BTreeSet<OpId>>,
    cited: HashSet<OpId>,
    latest_obs: HashMap<EntityName, OpId>,
    author_entities: HashMap<PublicKey, BTreeSet<EntityName>>,
    missing: BTreeSet<OpId>,
    keys: BTreeSet<SyncKey>,
}
```

- **Têtes (`heads`, `L118-127`)** : `MemStore::heads` calcule `self.state_ops.get(entity).into_iter().flatten().filter(|id| !self.cited.contains(id)).copied().collect()`. Bien que `D-140` acte la création d'un index incrémental avant les mesures de croissance T4, dans le code actuel pré-T4 `MemStore::heads` reste en $O(|state\_ops(entity)|)$ et `cited` ne rétrécit jamais.
- **`obs` (`insert`, `L74-93`, `obs_rank`, `L57-60`, `latest_obs`, `L129-135`)** : classement total par `(op.hlc(), op.author(), *id)`. Si l'`obs` entrante gagne, l'ancienne `obs` (`superseded`) est **physiquement supprimée** de `ops`, `op_ids`, `keys` et retirée de `author_entities` — la révocation ultérieure de l'auteur laisse donc l'entité sans valeur de repli (`D-138`).
- **`state` (`insert`, `L94-110`)** : chaque opération `state` entre dans `ops`, `op_ids`, `keys`, `author_entities` et `state_ops[entity]`. Aucune suppression ni compaction n'existe.

### 1.3 Insertion causale et garde-fous dans `mx-dag` (`crates/mx-dag/src/lib.rs`)

- **Cloisonnement par entité (`ForeignParent`, `L37-38`, `L106-125`)** : `mx_dag::insert` court-circuite `DataClass::Obs` (`L62-68`). Pour `DataClass::State`, `check_parents` lit chaque parent via `store.get(parent)` : `None` → `DagError::MissingParents` ; `Some(found) if found.op().id() != op.op().id()` → `DagError::ForeignParent`.
- **Détection d'équivoque (`L79-92`)** : parcourt `store.heads(op.op().id())?` et vérifie s'il existe une tête `head` non citée dans `op.op().parents()` ayant le même auteur.
- **Repli des têtes (`fold_heads`, `L134-143`)** : en écriture locale (`Engine::plan_write`, `crates/mx-engine/src/engine.rs:395-408`), lorsque `heads.len() > MAX_PARENTS` (`MAX_PARENTS = 3`), `fold_heads` crée des opérations intermédiaires de fusion avec `payload: Vec::new()`.

### 1.4 État de `mx-crdt` (`crates/mx-crdt/src/lib.rs`)

`mx-crdt/src/lib.rs` ne contient aujourd'hui que l'en-tête documentaire et les lints `#![no_std]` / `#![forbid(unsafe_code)]` (`L1-19`).

### 1.5 Admission HLC et `AwaitingParents` dans `mx-core` / `mx-engine`

- **Admission HLC (`crates/mx-core/src/hlc.rs:62-77`, `crates/mx-engine/src/engine.rs:739-756`)** : `Engine::admit` applique encore `DEFAULT_MAX_DRIFT_MS = 5_000` uniformément sur toutes les classes (`D-137` reste à coder en T4). `Engine` publie aujourd'hui `Action::Publish(update_of(op))` avec le payload brut reçu.
- **`AwaitingParents` (`engine.rs:635-650, 697-707`, `pending.rs:21-205, 276-334`)** : buffer FIFO borné (`parents_wait_capacity = 64`), backoff exponentiel (`retry_limit = 3` aujourd'hui, `8` + aléa en T4 `D-141`). `Engine::answer` (`engine.rs:484-510`) ne filtre pas encore l'horizon de révocation (`D-138`).

---

## 2. Spécification du levier « Conflict Inbox / Multi-Value Register (MVR) » (T7a–T9a)

### 2.1 Principe : exploiter `heads.len() > 1` à zéro octet sur le fil `v1-rc` (`D-130`)

Lorsque deux nœuds écrivent concurremment sur la même entité pendant une coupure réseau, aucune des deux opérations ne cite l'autre dans `parents`. Après reconnexion, l'index incrémental des têtes (`D-140`) vérifie naturellement **`heads.len() > 1`**.

**Distinction sémantique indispensable :**
1. **Niveau DAG (`Store::heads`)** : `heads.len() > 1` signale une concurrence causale sur l'entité ($O(1)$ à tester une fois `D-140` en place).
2. **Niveau CRDT (`mx-crdt`)** :
   - **Registre LWW / MVR (entité mono-registre)** : chaque tête concurrente (en traversant les `NoOp` de `fold_heads` à payload vide) porte une valeur candidate non dominée. Dès que $> 1$ valeur distincte survit, il y a **conflit MVR**.
   - **Structure `OR-map` (entité multi-champs)** : deux écritures concurrentes sur *deux clés distinctes* fusionnent sans conflit ; deux écritures concurrentes sur *la même clé `k`* laissent 2 branches concurrentes exposées en conflit MVR, tout en conservant le départage LWW par défaut.
   - **Ensemble `OR-set` (`D-139`)** : pas de conflit LWW (l'ajout gagne).

**Résolution du conflit à `0` octet supplémentaire sur le fil :**  
Quand un opérateur ou une règle hôte tranche le conflit, il émet un `LocalWrite` ordinaire. `Engine::plan_write` lit `store.heads(&entity)`, cite causalement toutes les têtes conflictuelles (repliées par `fold_heads` si `> 3`) et ramène `heads.len()` à `1` sur tout le maillage de manière convergente.

> **Piège `fold_heads` (`engine.rs:395-408`)** : le résolveur MVR dans `mx-crdt` doit traiter toute opération à payload vide (`NoOp` de `fold_heads`) comme transparente au niveau de chaque clé d'`OR-map`, afin qu'une fusion DAG déclenchée par une autre clé n'efface pas un conflit non résolu.

### 2.2 API proposée sur `mx-crdt`, `mx-ports` et `matrix`

```rust
/// Une branche concurrente non dominée causalement pour un registre ou une clé d'OR-map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictBranch {
    pub op_id: OpId,
    pub hlc: Hlc,
    pub author: PublicKey,
    pub value: Vec<u8>,
}

/// Descripteur complet d'un conflit actif sur une entité `state`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadConflict {
    pub entity: EntityName,
    pub key: Option<Vec<u8>>,
    pub lww_winner: OpId,
    /// Triées par ordre décroissant `(hlc, author, op_id)` (1ère entrée = `lww_winner`).
    pub branches: Vec<ConflictBranch>,
}
```

- **`mx-crdt`** : lecture duale — `read_lww(&entity)` par défaut (SEC stricte, 100 % rétrocompatible) + `read_conflicts(&entity) -> Vec<ReadConflict>` (zéro allocation si aucun conflit).
- **`mx-ports` (`D-051`)** : méthode par défaut non cassante sur `Adapter` : `fn publish_conflict(&mut self, _conflict: ReadConflict) {}` (plus notification de résolution quand `branches.len() <= 1`).
- **`matrix` (T9a)** : `node.conflicts(&entity)`, `node.list_conflicts()`, et option `mx.toml` `[crdt] conflict_inbox = true | false` (`false` par défaut sur capteur pur Classe 0).

### 2.3 Surcoût RAM en Classe 0 (borné par `#89`)

Sous le plafond de têtes concurrentes `#89` ($H_{\max} = 8$ à $16$ en T5) :
- **Au repos (`heads.len() <= 1`)** : **0 o** supplémentaire.
- **En conflit actif (lecture paresseuse des payloads via `Store::get`)** : `OpId` (32 o) + `Hlc` (8 o) + `PublicKey` (32 o) = **72 o/branche**, soit **$16 \times 72 = 1\,152\text{ o}$ (~1,1 Ko)** par entité en conflit actif (ou ~2,2 Ko avec payloads 64 o en cache).
- **Classe 0 (`128–512 Ko RAM`, `D-131`)** : avec lecture paresseuse + cache LRU borné `D-142`, le surcoût reste **$< 2\text{ Ko}$** sans menacer l'enveloppe mémoire de la Classe 0.

### 2.4 Cas d'usage concret sur `mx-adapter-cot` (T9a)

Sur `/t1/secours/state/road/rn9_km12` (`OR-map`), pendant une coupure radio de 2 h, l'équipe **Alpha** écrit `status = "BLOCKED_LANDSLIDE"` (14:10) et l'équipe **Bravo** écrit `status = "PASSABLE_4X4"` (14:12).
- **Sans Conflict Inbox** : Bravo écrase silencieusement Alpha par LWW ; la carte ATAK peut engager un véhicule vers l'éboulement.
- **Avec Conflict Inbox / MVR** : à la reconnexion, `heads.len() == 2` déclenche `publish_conflict` → `mx-adapter-cot` annote `<remarks>[CONFLIT MX - 2 MAJ concurrentes] Alpha@14:10: BLOCKED_LANDSLIDE | Bravo@14:12: PASSABLE_4X4</remarks>` avec alerte ATAK → le PC secours valide `BLOCKED_LANDSLIDE` → un `LocalWrite` cite `[op_A, op_B]` et clôt le conflit sur tout le maillage en une seule trame `v1-rc`.

---

## 3. Architecture du triptyque T7a : Purge / Instantanés superficiels / Révocation rétroactive `D-028` / Nœud mort

### 3.1 Analyse des 4 cas limites critiques

1. **Cas (a) — Révocation d'une clé antérieure à l'horizon de purge (`horizon_rev < H_snap`)** :
   - La frontière de snapshot `F_snap` borne explicitement la fenêtre de rétractabilité automatique de `D-028` (`D-140`).
   - Toutes les ops de la clé `K` dans le suffixe `[F_snap .. heads]` sont immédiatement retirées.
   - Si `K` figure dans `authors_in_snapshot: BTreeSet<PublicKey>` du manifeste de snapshot, `mx-engine` émet une alerte d'audit explicite **`SnapshotTainted { entity, revoked_author, horizon_rev, snapshot_hlc }`** vers la console `#144` et `mx-metrics`. Sur gardiens Classe 2, fixer $\Delta_{\text{retention}}$ au-dessus du délai opérationnel de détection de vol (7–30 j).
2. **Cas (b) — Opération concurrente tardive citant un parent purgé (`AwaitingParents` infini)** :
   - Sans garde-fou, `mx_dag::insert` renvoie `MissingParents` en boucle et `mx-sync` ré-injecte l'opération à l'infini.
   - **Solution T7a** : déplacer les `(OpId, EntityName)` purgés vers une table disque compacte `purged_ops` dans `mx-store-redb` (~3,2–6 Mo pour 100k ops). À l'ingestion, si un parent absent est dans `purged_ops` : mauvais `EntityName` → `ForeignParent` ; même entité → **refus immédiat `Refusal::BeforePurgeHorizon`** (jamais mis en `AwaitingParents`, aucune `ParentsRequest`). Le nœud lent récupère le snapshot courant et re-base sa mutation locale sur les têtes actuelles.
3. **Cas (c) — Autorité qui signe un instantané superficiel** :
   - **Phase 1 (T7a MVP)** : compaction **strictement locale** dans `mx-store-redb` (0 octet sur `v1-rc`, le nœud ne compacte que les ops qu'il a vérifiées par `verify_strict`).
   - **Phase 2 (rattrapage d'un nœud neuf rejoignant après purge)** : exiger une **attestation à seuil de `k` gardiens (`D-054`, $k \ge 2$) ou d'une clé d'administration de l'ancre** sur `(entity, F_snap, H_snap, sha256(snapshot_state), authors_in_snapshot)`. Jamais un nœud isolé seul.
4. **Cas (d) — Condition de garde (`k` gardiens `D-054`) et nœud mort (`L-5`)** :
   La purge jusqu'à `F_snap` exige la conjonction de 4 préconditions :
   1. **Sécurisation `D-054`** : toutes les ops sous `F_snap` sont acquittées par `k` gardiens (`>= 1` pour un nœud `leaf` Classe 0 saturé).
   2. **Rétention `D-028`** : âge `now - max_hlc(F_snap) >= retention_window`.
   3. **Stabilité causale & nœud mort (`L-5`, `D-140`)** : une révocation à horizon vaut déclaration de nœud mort ; option complémentaire `expires_at` / statut `Decommissioned` en T5 (`N4`).
   4. **Éviction graduée sous quota critique** : (1) `obs` inactives, (2) `state` sécurisées les plus anciennes, (3) refus d'ingestion `Routine` avant de toucher à un `Flash` non sécurisé.

### 3.2 Extensions ciblées de `mx-ports::Store` à cadrer en T7a (`D-051`)

```mermaid
flowchart TD
    OP["Opérations state dans redb"] --> C1{"1. Sécurisé par k gardiens<br/>(D-054) ?"}
    C1 -- Non --> KEEP["Conserver dans le journal"]
    C1 -- Oui --> C2{"2. Âge >= fenêtre rétention<br/>(D-028) ?"}
    C2 -- Non --> KEEP
    C2 -- Oui --> C3{"3. Stabilité causale OK<br/>(pairs vivants + révoqués L-5) ?"}
    C3 -- Non --> KEEP
    C3 -- Oui --> SNAP["Écrire Snapshot superficiel + authors_in_snapshot"]
    SNAP --> PURGE["Purger ops < F_snap · Déplacer (OpId, EntityName) -> purged_ops"]
```

- `fn is_purged(&self, id: &OpId) -> Result<Option<EntityName>, StoreError>` (repli par défaut `Ok(None)`).
- `fn snapshot(&self, entity: &EntityName) -> Result<Option<EntitySnapshot>, StoreError>` et `fn compact_entity(&mut self, entity: &EntityName, snapshot: EntitySnapshot, remove_ids: &[OpId]) -> Result<(), StoreError>` (transaction ACID unique `redb`).

---

## 4. Règle d'atomicité v1 (`4.3`) & garde-fous HLC (`4.4`)

### 4.1 Bloc prêt à intégrer dans `docs/INTEGRATION.md` (`4.3`)

> **Atomicité des données : une entité `OR-map` = une unité atomique (v1).**  
> `mx` garantit l'ordre causal et la convergence à l'intérieur d'une seule entité (`/theatre/cell/state/type/id`) ; toute référence inter-entités est rejetée (`ForeignParent`). Regroupez dans une **seule entité `state` de type `OR-map`** tous les champs devant évoluer atomiquement (la mise à jour multi-clés dans un seul `LocalWrite` est atomique). Séparer un invariant métier sur deux entités expose à des **lectures déchirées (*torn reads*)** par priorité (`Flash` vs `Routine`, `D-013`) ou par réplication partielle (`AccessPolicy` T5 / mode `leaf` Classe 0). Au-delà du Palier 1 (`196 o`), utiliser le Palier 2 (`256–400 o`) ou n'émettre que le delta des clés modifiées.

### 4.2 Garde-fous HLC : détecter une RTC locale aberrante (2099 ou 1970) (`4.4`)

Avec `D-137` seul, un nœud dont la RTC saute en **2099** voit ses écritures `state` admises partout (écrasant les tie-breaks LWW), ses `obs` rejetées partout, et **ne déclenche pas** `remote > now + max_clock_pull` en recevant des pairs sains (2026) !

**Quatre garde-fous concrets (T4 / T6 / T7a) :**
1. **Double compteur directionnel d'anomalie dans `mx-engine` (`D-137`)** : `hlc_ahead_anomalies` (`remote > now + max_clock_pull`) **et** `hlc_behind_anomalies` (`now > remote + max_clock_pull`, qui détecte une RTC locale bloquée en 2099).
2. **Diagnostic différentiel (`matrix` / `mx-metrics` / console `#144`)** : 1 auteur en avance → pair distant suspect ; ≥ 2 auteurs (ou majorité) simultanément en avance → `LocalClockLikelyBehind` (pile CMOS/1970) ; ≥ 2 auteurs simultanément en retard → `LocalClockLikelyAhead` (RTC locale en 2099).
3. **Verrou de continuité au démarrage (`mx-store-redb`, T7a/T9a)** : persister `last_local_hlc` dans `redb` et lever `ClockJumpDetected` si l'horloge OS recule sous `last_local_hlc` ou saute de $> 1\text{ an}$.
4. **Sécurité de l'horizon `D-028` côté outil admin** : ne jamais fixer `horizon` depuis l'horloge locale si `LocalClockLikelyAhead/Behind` est actif ; proposer par défaut le dernier HLC sain observé de la clé cible dans le journal.

---

## 5. Synthèse des actions recommandées par tranche

| Tranche | Action issue de N3 | Prérequis / Impact fil `v1-rc` |
|---|---|---|
| **T4** | Index incrémental `heads` dans `MemStore` (`D-140`) + double compteur d'anomalie HLC (`ahead` + `behind`) dans `D-137`. | 0 octet sur le fil. |
| **T5** | Plafond de têtes `#89` (`8–16`) ; arbitrer `expires_at` dans `_mx` (`N4`). | Additif `_mx` avant `format-v1.0`. |
| **T7a** | Triptyque Purge : `purged_ops` + `BeforePurgeHorizon`, compaction locale conditionnée (`k` gardiens + rétention + mort `L-5`), alerte `SnapshotTainted`. | Extensions `Store` (`D-051`) ; 0 o sur `v1-rc`. |
| **T7a–T9a** | Activer **Conflict Inbox / MVR** (`ReadConflict`, `Adapter::publish_conflict`, intégration `mx-adapter-cot`). | 0 octet sur `v1-rc` ; résolution par `LocalWrite`. |
| **T9a** | Ajouter la section atomicité `OR-map` / *torn reads* et diagnostic HLC dans `docs/INTEGRATION.md`. | Documentation uniquement. |
