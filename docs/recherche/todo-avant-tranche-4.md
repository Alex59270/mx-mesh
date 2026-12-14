# To-Do avant d'ouvrir la Tranche 4 (`mx`)

> **Objectif** : profiter de la clôture propre de la Tranche 3 (PRD `#152` fermé, PR `#202` et `#203` sur `main`) pour **approfondir les réflexions structurantes**, **dé-risquer les angles morts** et mener la **1ʳᵉ revue d'architecture des 3 tranches réalisées** (D-052 / D-064) avant de lancer `/grill-with-docs` sur la Tranche 4.
> **Portée** : **feuille de route de travail — ne décide rien seule** (seules les décisions `D-NNN` dans [`docs/DECISIONS.md`](../DECISIONS.md) font foi).
>
> **Références associées** : [`reflexion-post-t3.md`](reflexion-post-t3.md) et [`pack-business-model-mx.md`](pack-business-model-mx.md).

---

## Phase 0 — Mise au propre de la base Git
- [x] **0.1** Rebaser/mettre à jour la branche de documentation sur `origin/main` (PR `#202` mesures rejouées et PR `#203` vulgarisation T3).
- [x] **0.2** Ouvrir une PR dédiée (`docs/recherche/reflexion-post-t3.md`, `docs/recherche/pack-business-model-mx.md`, `docs/recherche/todo-avant-tranche-4.md`, `CLAUDE.md`, `docs/LIMITES.md`) pour intégrer la base commune avant la revue d'architecture.
- [x] **0.3** Trier sans pitié les **7 issues `Outillage`** ouvertes après la rétro T3 (`#201`, `#204` à `#210`) :
  - Gardées actives (`ready-for-agent`, jalon `Outillage`) : `#205` (`bug` concurrence `code-review.yml`) et `#201` (`enhancement` `check-docs`/`check-hygiene` sur PR docs seules).
  - Laissées en backlog (`needs-triage`, avec `#209` reliée à `#149`) dans l'esprit du **moratoire outillage `D-110`** (échu au gel v1 `#88`, à reconduire par une nouvelle `D-NNN` si validé en revue) pour ne pas retarder la revue d'architecture ni T4.

---

## Phase 1A — Revue détaillée des 6 petits points bloquants *(TERMINÉE — intégrée dans `reflexion-post-t3.md` §5bis)*
- [x] **B1 — Amorçage à froid (`unverified = 16`, auteur inconnu & `name_reply` impossible)** : `LinkUp` sync `_mx` en `Flash` + `unverified` configurable par classe (éviction aléatoire/par pair) + `NameHint` auto-certifiant (~52 o, `FORMAT §11`) + requalification en **gel de travail (`v1-rc`) jusqu'à T9a**.
- [x] **B2 — `RetryLimit` à 30 % de perte (issue `#211`) & dernière opération perdue (`D-126`)** : `RetryLimit = 8` par défaut + backoff/jitter (`3` sur MCU Classe 0) + bascule de voisin T5 + héritage `Flash` + garde `mx-custody` + doublement proactif `Flash` T11.
- [x] **B3 — Recul `state` lot de 50 (PR `#202` : 229k → 173k ops/s) & vrai coût chemin chaud** : 3 causes identifiées dans `engine.rs` (`verified.clone()`, `hold_for_unknown_author` SHA-256/Vec, `batch.clone()`) + extension mesure T3 en forme 3 sur store de 10k ops.
- [x] **B4 — Passerelle multi-sauts entre paliers hétérogènes (`1 200 o` / `256–400 o` ↔ `200 o`)** : relaxation pragmatique vers palier terrain `~256–400 o` ; trames composites d'ops unitaires forme 3 pour le trafic mixte ; lots Merkle réservés au backbone ≥ `1 000 o` ; fragmentation uniquement en décorateur `Transport` sous AEAD si un lien réel 200 o l'exige.
- [x] **B5 — Chiffrement de lien 0-RTT vs Noise (`mx-crypto-link`)** : 3 modes (`Noise IK` défaut IP unicast / `AEAD-PSK` rotatif 0-RTT radio courte-broadcast-MCU / `External` opt-out explicite).
- [x] **B6 — Architecture unifiée UX (`#144` fin T6) et banc Docker Windows/WSL2 (`R-15` fin T9a)** : réutilisation `tools/mx-console/` (trace NDJSON, export TOML), Phase 2 Docker avancée de T13 → T9a avec proxy chaos UDP *userspace* de repli sous Windows/WSL2.

---

## Phase 1B — Pack « Business Model » *(TERMINÉE — prêt pour la nouvelle session Gemini)*
- [x] **BM.1** Document autonome créé : [`pack-business-model-mx.md`](pack-business-model-mx.md) (7 différenciateurs uniques, carte concurrentielle, stack technologique complète + veille 2024–2026, propositions post-T3, repères business models Ditto / ZettaScale-Zenoh / Synadia-NATS / TAK / Anduril / Reticulum et 5 pistes de monétisation).
- [x] **BM.2** Liste des fichiers clés et prompt d'amorçage prêts en §6 de `pack-business-model-mx.md`.

---

## Phase 1C — Spikes de réflexion approfondie (sans coder de nouvelles features)

### Spike 1 — Vérification réelle d'HYDRIS (`Q-2b`, lecture seule, 1–2 h)
- [ ] **1.1** Re-vérifier le code/la doc actuelle d'HYDRIS (`WatchEntities`, `Controller.origin`, `engine/world.go`, fédération mesh native et support CoT natif) qui n'ont pas été relus depuis le 9 nov. 2026.
- [ ] **1.2** Mesurer/relever la **taille réelle des payloads HYDRIS** (pour vérifier s'ils tiennent dans le palier `200 o` ou exigent le palier `256–400 o`).
- [ ] **1.3** Conclure franchement : **HYDRIS** reste-t-il un démonstrateur v1 prioritaire (T9/T14) ou passe-t-il en adaptateur optionnel derrière **`mx-adapter-cot` (TAK/CoT)** + démo générique ?

### Spike 2 — Architecture du chiffrement de lien & sécurité globale (M-1 / M-3 / `docs/SECURITE.md`)
- [ ] **2.1** Affiner les détails cryptographiques du décorateur **`mx-crypto-link`** 3 modes (`Noise IK` / `AEAD-PSK` rotatif 0-RTT / `External` opt-out) : dérivation X25519 depuis Ed25519 ou clé dédiée, rotation douce `key_id`, comportement sur lien unidirectionnel.
- [ ] **2.2** Fixer le contrat de configuration **« sécurisé par défaut, désactivable explicitement »** (`mx.toml`) quand la radio/VPN chiffre déjà — et documenter la différence « payload chiffré par l'hôte » vs « lien chiffré ».
- [ ] **2.3** Clarifier la règle anti-abus pour le **seuil admin asymétrique (#90)** : faut-il un garde-fou si un admin compromis révoque des nœuds individuels en rafale avant d'être lui-même révoqué ?
- [ ] **2.4** Préparer l'inventaire complet des menaces à inscrire dans `docs/SECURITE.md` (D-064 : R-4, R-7, R-8, M-1 à M-3, signes de vie non authentifiés D-053, L-13, L-14, L-15).

### Spike 3 — Puissance de calcul, mémoire, `#![no_std]` et profilage T3
- [ ] **3.1** Auditer les crates du cœur (`mx-core`, `mx-ports`, `mx-crypto`, `mx-registry`, `mx-dag`, `mx-engine`) pour estimer l'effort exact d'un passage en **`#![no_std]` + `alloc`** (remplacement `std::collections` par `alloc::collections` / `hashbrown`, `thiserror` 2 `no_std`, garde-fou CI `--no-default-features`).
- [ ] **3.2** Chiffrer le **budget RAM/CPU par classe de nœud** (Classe 0 MCU ESP32/STM32, Classe 1 ARM/Android/Pi, Classe 2 Passerelle, Classe 3 WASM) : taille max `NameDictionary`, `unverified`, cache CRDT matérialisé, `MAX_RESOLUTION_TRIES` configurable, budget vérifs Ed25519/`Tick`.
- [ ] **3.3** Mesurer l'impact réel des 3 correctifs identifiés en **B3** (`engine.rs:866`, `833`, `811`) et du scan `parents_by_prefix` en forme compressée 3 sur un store de 10 000 ops.

### Spike 4 — Produit, Business Model, universalité des connexions et démo
- [ ] **4.1** Mener la **session Gemini dédiée Business Model** à partir de [`pack-business-model-mx.md`](pack-business-model-mx.md) et reporter les conclusions stratégiques.
- [ ] **4.2** Choisir **2 à 3 scénarios pilotes civils/terrain concrets** (ex. sécurité civile / ATAK-CoT en zone blanche, drones/robotique MAVLink longue endurance, capteurs maritimes/isolés) pour remplacer « drones de spectacle » (D-124) et guider les benchmarks.
- [ ] **4.3** Cadrer l'évolution de l'issue `#144` (`tools/mx-console/`) pour aligner Phase 1 (T6) et Phase 2 Docker avancée (T9a + proxy chaos UDP *userspace* Windows/WSL2).

---

## Phase 2 — 1ʳᵉ Revue d'architecture post-T3 (`/improve-codebase-architecture`, D-052 / D-064)
- [ ] **2.1** Lancer la revue d'architecture formelle sur le dépôt (avec `docs/recherche/reflexion-post-t3.md`, `docs/LIMITES.md` et les conclusions des Spikes 1 à 4).
- [ ] **2.2** Mettre à jour `docs/SECURITE.md` (liste des menaces complète fin T3, D-064).
- [ ] **2.3** Re-challenger puis acter les décisions `D-NNN` retenues dans `docs/DECISIONS.md` et ouvrir les issues de refactor pré-T4 :
  - **Gel de travail (`v1-rc`)** jusqu'à T9a ;
  - **2A** : `_mx` avec `parents = []` + clés d'ancre dans `author_candidates` (corrige révocations > 200 o et L-14) ;
  - **2C** : enrichir `mx-ports::Store` (procédure D-051) avec `ops_by_prefix`, `entity_ops` et `entities_by_author` (avec implémentation par défaut + vrais index dans `mx-store-mem`) ;
  - **B3** : supprimer les clones et SHA-256 redondants dans `mx-engine/src/engine.rs` + rejouer la mesure T3 en forme 3 sur store de 10k ops ;
  - **Matériel** : passage `#![no_std]` + `alloc` du cœur + vérification CI (si confirmé par Spike 3.1) ;
  - **Plan & Docs** : mise à jour de `docs/PLAN.md` (réordonnancement Palier MVP `T4 → T5 → T6 → (T7a ∥ T8) → T9a` avant `T11`, 3 paliers `frame_bytes`, UX `#144` T6/T9a, sortie de RLNC du chemin critique T6) + exemple civil dans `docs/ARCHITECTURE.md` et `UNDERSTANDING.md`.

---

## Phase 3 — Critères « Go / No-Go » avant d'ouvrir `/grill-with-docs` Tranche 4
On lance le cadrage de la Tranche 4 quand ces **5 portes** sont vertes :
- [ ] **Porte 1** : `docs/recherche/reflexion-post-t3.md` et les décisions de la revue post-T3 sont fusionnés sur `main`.
- [ ] **Porte 2** : les correctifs pré-T4 structurants (**2A** `_mx`, **2C** index `Store`, **B3** chemin chaud `mx-engine`) sont fusionnés et verts en CI.
- [ ] **Porte 3** : le **Spike HYDRIS Q-2b** est clos (on sait si le registre opaque HYDRIS D-061 a une contrainte de taille précise pour T4).
- [ ] **Porte 4** : `docs/SECURITE.md` et `docs/PLAN.md` sont à jour (nouvel ordre MVP + classes matérielles).
- [ ] **Porte 5** : les questions prêtes pour T4 sont alignées (**CRDT hybride** Pure Op-Based sur DAG + état matérialisé borné + `fold_heads` CBOR neutre, **levée `DriftExceeded` L-4** sur `state`/`_mx`, **horizon de purge T7 bornant D-028**, issue `#211` `RetryLimit = 8` + backoff/jitter, benchmark cible contrainte).
