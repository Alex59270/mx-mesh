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

### Spike 1 — Vérification réelle d'HYDRIS (`Q-2b`, lecture seule, 1–2 h) *(TERMINÉ — acté en `D-132`)*
- [x] **1.1** Re-vérifier le code/la doc actuelle d'HYDRIS (`projectqai/hydris@cf304aa`, 2026-12-11 : `WatchEntities`, `Controller.node`/`origin`, `engine/world.go:728-731`, fédération `enabled: false`, `builtin/tak`/`meshtastic`/`lora`).
- [x] **1.2** Mesurer/relever la **taille réelle des payloads HYDRIS** (`55–89 o` diff minimal `obs` en `latitude_e7`, `176–251 o` entité complète → confirme le Palier 2 `256–400 o`).
- [x] **1.3** Conclure franchement : **`mx-adapter-cot` (TAK/CoT) + démo générique** prioritaires en `T9a` ; **HYDRIS** passe en adaptateur optionnel (`T9b`/`T14`), registre LWW opaque conservé en T4 (`D-132`).

### Spike 2 — Architecture du chiffrement de lien & sécurité globale (`M-1` / `M-3` / `docs/SECURITE.md`) *(TERMINÉ — acté en `D-134`, `D-135`)*
- [x] **2.1** Affiner **`mx-crypto-link`** 3 modes (`Noise_XX` clé X25519 dédiée attestée par `Signer` / `AEAD-PSK` rotatif 0-RTT AES-256-GCM ou XChaCha20 sur MCU / `External` opt-out, `D-134`).
- [x] **2.2** Fixer le contrat **« sécurisé par défaut, désactivable explicitement »** (`mx.toml`, `reason` obligatoire pour `external`, distinction « payload chiffré » vs « lien chiffré » dans `docs/INTEGRATION.md` §9).
- [x] **2.3** Clarifier la règle anti-abus pour le **seuil admin asymétrique (#90)** : 3 verrous combinés (horizon profond `== 0` au seuil *k*, quota `R_max`/fenêtre, invalidation post-horizon d'un admin révoqué au seuil *k*, `D-135`).
- [x] **2.4** Préparer l'inventaire complet des menaces `M-1` à `M-12` inscrit dans `docs/SECURITE.md` (`D-064`).

### Spike 3 — Puissance de calcul, mémoire, `#![no_std]` et profilage T3 *(TERMINÉ — acté en `D-129`, `D-131`)*
- [x] **3.1** Auditer les 6 crates du cœur : seulement 3 `HashMap`/`HashSet` (tous dans `mx-crypto`) → passage `#![no_std]` + `alloc` (`BTreeMap`/`BTreeSet`, sans `hashbrown`, ~0,5 j + verrou CI `--no-default-features`, `D-129`).
- [x] **3.2** Chiffrer les **4 classes matérielles** (`Classe 0` MCU ~60–90 Ko RAM mode `leaf`, `Classe 1` ~6–15 Mo, `Classe 2` passerelle, `Classe 3` WASM, `max_verifs_per_tick`, `D-131`).
- [x] **3.3** Analyser les 3 hotspots **B3** (`engine.rs:866, 833, 811`) + scan `parents_by_prefix` à 10 000 ops (gain ×3 000–×8 000 via `Store::ops_by_prefix`, `D-129`).

### Spike 4 — Produit, Business Model, universalité des connexions et démo
- [ ] **4.1** Mener la **session Gemini dédiée Business Model** à partir de [`pack-business-model-mx.md`](pack-business-model-mx.md) et reporter les conclusions stratégiques *(session séparée)*.
- [x] **4.2** Choisir **3 scénarios pilotes civils** (sécurité civile ATAK-CoT, robotique d'inspection, maritime/capteurs multi-jours) remplaçant « drones de spectacle » (`D-136`).
- [x] **4.3** Cadrer l'évolution de l'issue `#144` (`tools/mx-console/` Phase 1 T6 + Phase 2 Docker T9a + proxy chaos UDP *userspace* Windows/WSL2 `R-15`, commenté sur `#144` et acté en `D-136`).

---

## Phase 2 — 1ʳᵉ Revue d'architecture post-T3 (`/improve-codebase-architecture`, D-052 / D-064) *(TERMINÉE — PR `revue-archi-post-t3`)*
- [x] **2.1** Lancer la revue d'architecture formelle sur le dépôt (rapport HTML visuel + 6 candidats + maintien `D-017` sur `mx-core`).
- [x] **2.2** Mettre à jour `docs/SECURITE.md` (`M-1` à `M-12`, D-064).
- [x] **2.3** Acter `D-129` à `D-136` dans `docs/DECISIONS.md`, mettre à jour `docs/PLAN.md`, `docs/ARCHITECTURE.md`, `docs/INTEGRATION.md`, `docs/LIMITES.md`, `GLOSSARY.md`, `UNDERSTANDING.md`, `README.md`, et ouvrir les **6 issues de refactor pré-T4** (`D-129`).

---

## Phase 3 — Critères « Go / No-Go » avant d'ouvrir `/grill-with-docs` Tranche 4
On lance le cadrage de la Tranche 4 quand ces **5 portes** sont vertes :
- [x] **Porte 1** : `docs/recherche/reflexion-post-t3.md` et les décisions de la revue post-T3 sont fusionnés sur `main`.
- [x] **Porte 2** : les correctifs pré-T4 structurants (**2A** `_mx`, **2C** index `Store`, **B3** chemin chaud `mx-engine`) sont fusionnés et verts en CI.
- [x] **Porte 3** : le **Spike HYDRIS Q-2b** est clos (`D-132`, registre opaque LWW conservé en T4, HYDRIS optionnel `T9b`/`T14`).
- [x] **Porte 4** : `docs/SECURITE.md` et `docs/PLAN.md` sont à jour (nouvel ordre MVP + classes matérielles).
- [x] **Porte 5** : les questions prêtes pour T4 sont alignées (**CRDT hybride** Pure Op-Based sur DAG + état matérialisé borné + `fold_heads` CBOR neutre, **levée `DriftExceeded` L-4** sur `state`/`_mx`, **horizon de purge T7 bornant D-028**, issue `#211` `RetryLimit = 8` + backoff/jitter, benchmark cible contrainte). Cadrage fait le 2026-12-16 : D-137 à D-143 ; l'horizon de purge bornant D-028 est renvoyé au cadrage T7a (D-140).
