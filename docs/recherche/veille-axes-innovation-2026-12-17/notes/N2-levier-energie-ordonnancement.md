# Note technique N2 — Efficacité énergétique locale, ordonnancement et représentation (`5.1` + `3.1` + `5.2`)

> **Date** : 2026-12-17 · **Commit audité** : `3c51011` (`main`, post-cadrage T4 `D-137` à `D-148`)  
> **Périmètre veille** : `5.1` (Efficacité énergétique), `3.1` (Frontière stochastique), `5.2` (Compression/représentation)  
> **Portée** : note technique d'audit et de conception (**ne décide rien seule** — tout arbitrage retenu passe par décision `D-NNN` dans `docs/DECISIONS.md`).  
> **Code et documents audités** : `crates/mx-ports/src/lib.rs`, `crates/mx-sched/src/lib.rs`, `crates/mx-custody/src/lib.rs`, `crates/mx-engine/src/{engine,emission,frame,pending,resolver}.rs`, `crates/mx-crypto/src/{lib,unit,batch,compressed,compressed_batch,wire}.rs`, `crates/mx-core/src/lib.rs`, `crates/mx-sim/src/lib.rs`, `crates/mx-transport-sim/src/lib.rs`, `docs/RESULTATS.md`, `docs/DECISIONS.md`, `docs/FORMAT.md`, `docs/LIMITES.md`, `docs/SECURITE.md`.

---

## Synthèse exécutive

1. **Code réel (`T3` + pré-`T4`)** : `mx-sched` (19 l.) et `mx-custody` (18 l.) sont des squelettes vides. **`mx-ports` ne contient aucun trait `LinkMonitor`** (`mx-link` arrive en T11 comme crate du cœur sans port dédié, `D-053`). `Engine` (`mx-engine/src/engine.rs`) émet encore immédiatement une trame unitaire clonée sur tous les liens, répond sans plafond aux `ParentsRequest` (`L-13`), et vérifie les signatures sans plafond `max_verifs_per_tick` (`D-131`).
2. **Physique radio vs CPU Classe 0** : sur LoRa EU868 (1 % *duty-cycle* = **36 s/h**), une trame `mx` de **162–200 o** consomme **261–318 ms** en SF7 (max **113–138 trames/h**, soit **~79–96 `state`/h** sous 30 % de perte) et **1,52–1,85 s** en SF10 brut (max **19,5–23,7 trames/h**, tombant à **~5,6–6,8 `state`/h** sous 30 % de perte si 1 parent manque). Le temps d'antenne domine d'un facteur **17× à 615×** une vérification Ed25519 Classe 0 (`3–15 ms`, `D-131`), **sauf en cas de rafale de résolution (`MAX_RESOLUTION_TRIES = 16` → 48–240 ms de blocage CPU)**.
3. **Leviers à fort ROI sans rouvrir `v1-rc`** :
   - **T5 (`mx-sched` + `mx-custody`)** : coalescence des `obs`, trames composites (`FORMAT §11`, max 8 blocs, **`Flash` jamais retardé**, `D-013`), crédits par pair sur `ParentsRequest` (`L-13` / `M-8`), seau à jetons *duty-cycle* optionnel par lien avec réserve `Flash`, et refus local de garde en mode `leaf` / batterie faible.
   - **T6 (`mx-sim` + `mx-metrics`)** : proxy énergétique déterministe sans unité matérielle (`bytes_tx`, `frames_tx`, `ed25519_verifs`, `ed25519_signs`) + lots Merkle forme 4 en rattrapage Palier 3 (`≥ 1 000–1 200 o`, `D-147`).
   - **T11 (`mx-link` + `ScoredPolicy`)** : exposer `PowerClass` (`Mains` / `BatteryHigh` / `BatteryLow` / `EnergyHarvest`) protégé contre `R-14` (`M-7`).

---

## 1. État réel du code audité

### 1.1 Ports actuels dans `crates/mx-ports/src/lib.rs`

| Trait | Méthodes exactes dans `crates/mx-ports/src/lib.rs` | État & observations d'audit |
|---|---|---|
| `Signer` | `public_key(&self) -> PublicKey` · `sign(&self, msg: &[u8]) -> Signature` | Implémenté par `mx-crypto::Ed25519Signer`. Aucun compteur d'appels. |
| `Store` | `insert`, `get`, `heads`, `latest_obs`, `missing_parents`, `sync_keys`, `ops_by_prefix`, `entity_ops`, `entities_by_author` | Indexation ajoutée en pré-T4 (`D-129`, clôt `L-15`). |
| `Scheduler` | `enqueue(&mut self, item: Outgoing)` · `promote(&mut self, id: &OpId, to: Priority)` · `next_frame(&mut self, budget_bytes: usize) -> Option<Frame>` | **Une instance par lien** (`L319`). Aucune implémentation ni appel dans `mx-engine`. |
| `CustodyPolicy` | `take_custody(&mut self, op: &OpMeta, from: &NodeId, now: Millis) -> bool` · `on_ack` · `due_for_retransmit` | Manque la requête « sécurisée ? » (T5, `D-054`) et tout signal énergie/lien (`ScoredPolicy`, T11). |
| `Reconciler` | `initiate`, `handle` | `mx-sync` est encore un squelette vide (T6). |
| `Transport` | `send`, `poll_recv` | Aucune métrique de débit ou *duty-cycle* sur le port. |
| `Adapter` | `poll_write`, `publish` | Aucune remontée de classe d'alimentation hôte. |
| **`LinkMonitor`** | **N'EXISTE PAS** | Absent de `mx-ports` (`mx-link` sera un crate du cœur en T11, `D-053`). |

### 1.2 Écarts structurels dans `mx-engine` et points d'insertion exacts

1. **Émission immédiate sans ordonnanceur** : `EngineConfig` (`engine.rs:74-91`) ne porte qu'un seul `frame_budget` (`DEFAULT_FRAME_BUDGET = FrameBudget(200)`) ; `local_write` (`engine.rs:349-378`) clone la trame sur tous les liens ; `emission.rs` n'émet jamais les formes 1/4 (lots) ni de trame composite.
2. **`ParentsRequest` non régulées (`L-13`)** : `Engine::answer` (`engine.rs:484-510`) répond sans crédit par pair.
3. **Vérifications Ed25519 non bornées** : `open_wire` (`mx-crypto/src/wire.rs:64`) tente jusqu'à `MAX_RESOLUTION_TRIES = 16` vérifications par trame (`compressed.rs:19`), et `Engine::settle` (`engine.rs:534-561`) rappelle `reopen_unverified` (`engine.rs:563-595`) à chaque insertion.

| Fonction visée | Point d'insertion exact dans le code |
|---|---|
| **Proxy TX (`bytes_tx`, `frames_tx`)** | `crates/mx-sim/src/lib.rs:519-545` (`Simulation::send`) et `TraceEntry::{Sent, Lost}` (`lib.rs:64-75`) |
| **Proxy CPU (`ed25519_signs`, `ed25519_verifs`)** | `Engine::build` (`engine.rs:438`) + retour du nombre réel d'appels `verify_strict` dans `mx-crypto::wire::open_wire` / `Engine::open_body` (`engine.rs:652`) vers `mx-metrics` (T6) |
| **Coalescence & crédits TX** | `Engine::local_write` → `Scheduler::enqueue` ; `Engine::answer` → file `Routine`/crédits `L-13` ; `Engine::tick` → drainage `Scheduler::next_frame` par `LinkId` ; `frame.rs` → tag composite `0x02` |
| **Plafond CPU `Tick` (`D-131`, `D-142`)** | `Engine::receive` (`engine.rs:443`) + `Engine::settle` + `Engine::tick` via budget `verifs_budget` |

---

## 2. Modèle quantitatif du budget énergétique & *duty-cycle* radio

### 2.1 Temps d'antenne (ToA) sur LoRa EU868 (1 % = `36 000 ms/h`)

Paramètres Semtech `BW = 125 kHz`, `CR = 4/5`, préambule 8 symboles, en-tête explicite, CRC activé. *(Rappel `LIMITES.md §L-1` : en LoRaWAN EU868, SF10–SF12 est limité à 51 o ; le profil SF10 ci-dessous vaut donc pour **LoRa brut / MeshCore / SX1262** jusqu'à 255 o, tandis que SF7 passe en LoRaWAN et LoRa brut.)*

| Profil radio (`BW=125 kHz, CR=4/5`) | Taille trame (o) | ToA exact (ms) | Trames max / h (0 % perte) | `obs` reçues / h *(30 % perte)* | `state` livrés / h *(30 % perte)* | `state` + 1 parent manquant *(30 % perte)* |
|---|---:|---:|---:|---:|---:|---:|
| **SF7** ($T_{sym} = 1{,}024\text{ ms}$) | **162 o** (`obs` 64 o) | **261,4 ms** | **137,7 / h** | **96,4 / h** | **96,4 / h** | **39,7 / h** |
| **SF7** + AEAD lien (~20 o) | **182 o** | **292,1 ms** | **123,2 / h** | **86,3 / h** | **86,2 / h** | **35,5 / h** |
| **SF7** (Palier 1 max) | **196–200 o** | **312,6–317,7 ms** | **113,3–115,2 / h** | **79,3–80,6 / h** | **79,3–80,6 / h** | **32,7–33,2 / h** |
| **SF10** ($T_{sym} = 8{,}192\text{ ms}, DE=0$) | **162 o** | **1 517,6 ms** | **23,7 / h** | **16,6 / h** | **16,6 / h** | **6,8 / h** |
| **SF10** (Palier 1 max, $DE=0$) | **196–200 o** | **1 804,3–1 845,2 ms** | **19,5–20,0 / h** | **13,7–14,0 / h** | **13,6–14,0 / h** | **5,6–5,8 / h** |
| **SF10** ($DE=1$ LDRO) | **162–196 o** | **1 845,2–2 213,9 ms** | **16,3–19,5 / h** | **11,4–13,7 / h** | **11,4–13,6 / h** | **4,7–5,6 / h** |

**Conséquence directe** : en SF10 (ou radio 1 kbit/s), chaque trame économisée par coalescence des `obs` ou regroupement d'accusés libère **4 à 5 % du quota horaire légal** d'un nœud.

### 2.2 Comparaison coût radio vs coût CPU Classe 0 (`Ed25519`)

| Poste (1 opération ~162 o) | Durée active Classe 0 MCU | Ratio vs 1 vérif Ed25519 (`3–15 ms`) | Facteur critique réel |
|---|---:|---:|---|
| **TX LoRa SF7** (162–200 o) | **261–318 ms** | **17× – 106×** | Dominant (radio TX + quota 36 s/h) |
| **TX LoRa SF10** (162–200 o) | **1 518–1 845 ms** | **101× – 615×** | Ultra-dominant (4–5 % du budget horaire/trame) |
| **1 vérif Ed25519 nominale** (`D-131`) | **3–15 ms** | **1×** | Faible à l'unité (`51 µs` sur x86_64) |
| **1 trame ambiguë (`MAX_RESOLUTION_TRIES = 16`)** | **48–240 ms** | **16×** | **Alerte CPU** : atteint le temps d'une trame SF7 (`D-131` réduit à 4 tries → 12–60 ms) |
| **1 signature Ed25519** (est. ratio ×0,4) | **~1,2–6 ms** | **~0,4×** | Amortissable en lot forme 4 au Palier 3 (`D-147`) |

### 2.3 Proxy énergétique déterministe dans `mx-sim` (T6)

Quatre compteurs bruts sans unité matérielle (médiane et p99 publiés séparément dans `docs/RESULTATS.md` conformément à `D-146`) :
- `bytes_tx` *(par nœud et lien)* : temps d'air variable.
- `frames_tx` *(par nœud et lien)* : coût fixe par paquet (préambule, réveil PA, en-tête AEAD).
- `ed25519_verifs` *(par nœud)* : appels **effectifs** à `verify_strict` (y compris candidats rejetés).
- `ed25519_signs` *(par nœud)* : signatures émises (ops, racines de lots, accusés de garde).

---

## 3. Architecture de la coalescence & des crédits dans `mx-sched` (T5–T6)

```mermaid
flowchart LR
    IN["enqueue(Outgoing) / answer()"] --> CLASS{"Priorité / Type"}
    CLASS -->|Flash ou _mx| QF["File Flash FIFO (zéro délai)"]
    CLASS -->|Immediate| QI["File Immediate (coalescence obs)"]
    CLASS -->|Routine + ParentsReply| QR["File Routine (coalescence obs + crédits L-13)"]

    QF --> ARB["Arbitre strict D-013 + Réserve Routine 5 %"]
    QI --> ARB
    QR --> ARB

    ARB --> COMP["Trame composite (FORMAT §11, max 8 blocs) ou Lot forme 4 (T6 Palier 3)"]
    COMP --> TB["DutyCycleBucket optionnel (réserve 15-20 % Flash/_mx)"]
    TB --> OUT["next_frame(budget_bytes) -> Option<Frame>"]
```

Quatre mécanismes dans `mx-sched` sans modifier la signature du port `Scheduler` :
1. **Coalescence des `obs` en file (T5)** : une `obs` plus récente remplace l'ancienne en place selon `(hlc, author, id)` sans jamais déclasser un `Flash` en attente.
2. **Trames composites *work-conserving* (T5, Paliers 2/3, `FORMAT §11`)** : type de trame `0x02` borné à `MAX_COMPOSITE_BLOCKS = 8` ; dès qu'un bloc prioritaire (`Flash`) part sans délai, `next_frame` complète l'espace restant jusqu'à `budget_bytes` avec les blocs déjà prêts (accusés de garde, `ParentsRequest`, `Immediate`/`Routine`).
3. **Lots Merkle forme 4 en rattrapage (T6, Palier 3 `≥ 1 000–1 200 o`, `D-147`)** : uniquement pour le rattrapage mono-auteur (`seal_batch` exige un auteur commun, `batch.rs:68`) ; **36 o/op** de surcoût à N=10 contre **97 o/op** en unitaire (**−63 %** et **10× moins de signatures**). Jamais d'attente de lot pour `Flash`.
4. **Crédits anti-DoS `L-13` + `DutyCycleBucket` local** : réponses `answer` plafonnées en sous-file `Routine` ; seau à jetons *duty-cycle* optionnel par lien (`ratio_permille = 10` pour EU868 1 %) avec **réserve dédiée de 15–20 % pour `Flash` et `_mx`** bloquant `Routine`/`Immediate` non critique avant saturation réglementaire.

---

## 4. Entrée énergie dans `ScoredPolicy` (T11) & frontière avec `D-148`

Énumération `PowerClass { Mains, BatteryHigh, BatteryLow, EnergyHarvest }`.

**Trois verrous contre le vecteur d'attaque `R-14` (`M-7`, signes de vie non authentifiés `D-053 §3`) :**
1. **Refus local de garde (`0` octet)** : un nœud `leaf` (T5) ou `BatteryLow` (T11) renvoie `false` dans `CustodyPolicy::take_custody` pour les ops tierces sans dépendre d'aucun pair.
2. **Source authentifiée uniquement** : **interdiction absolue** de lire `PowerClass` depuis un signe de vie non signé. La classe d'alimentation des pairs provient du **rôle déclaré** (`_mx`/config, `D-054`) ou de l'**`obs` signée d'état de lien** déjà prévue par `D-053` pt 1 (`/{theatre}/{cell}/obs/link/{key_fp}`), quantifiée à 2 bits avec hystérésis.
3. **Poids borné + réputation locale** : dans `ScoredPolicy` (T11), le bonus `PowerClass` ne peut jamais écraser l'ETX local ni l'historique réel d'accusés signés honorés par le gardien.

**Frontière `D-148`** : zéro code stochastique dans le cœur pendant T4–T6 ; l'expérience post-T6 vit exclusivement dans le harnais `mx-sim` et s'évalue contre le proxy énergétique (§2.3) incluant la variante « contacts manipulés » (`R-14`).

---

## 5. Plan d'action par tranche (T5, T6, T11) et hors périmètre

- **T5** : `mx-sched` (priorités strictes `D-013`, coalescence `obs`, composites max 8 blocs, crédits `L-13`, `DutyCycleBucket` optionnel) + branchement par `LinkId` + mode `leaf` / `max_verifs_per_tick` + refus local de garde.
- **T6** : proxy énergétique déterministe dans `mx-metrics` / `mx-sim` + `mx-transport-sim` avec débit/file/fenêtres (`D-055`) + lots forme 4 Palier 3 (`D-147`) + expérience stochastique hors cœur post-T6 (`D-148`).
- **T11** : `PowerClass` dans `ScoredPolicy` (protégé anti-`R-14`) + couplage contre-pression `mx-link` / `DutyCycleBucket`.
- **Fermement hors périmètre** : RL / fédéré (`3.2`), communication sémantique neuronale (`3.3`), compression générique dynamique / dictionnaires négociés (`5.2`), routage DTN cœur (`3.1`), et modélisation matérielle en mWh dans `mx-sim`.
