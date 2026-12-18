# Rapport de vérification et cadrage — 5 critiques techniques externes (2026-12-18)

> **Date** : 2026-12-18 · **Base vérifiée** : `origin/main` au commit `1722324` (après fusion de PR `#269` `#239` et PR `#270` `#240`)  
> **Branche de travail locale** : `docs/verification-5-points-2026-12-18` (non poussée, en attente de validation finale avant PR)  
> **Portée** : vérification factuelle (Phase 1), réflexion de cadrage (Phase 2) et intégration des décisions arbitrées par l'utilisateur (`D-157`, `D-158`, `D-159`) dans les documents normatifs (Phase 3). **Aucun code Rust modifié.**

---

## 1. Tableau récapitulatif

| Point | Sujet | Verdict Phase 1 | Action prise (Phases 2–3) | Fichiers créés / modifiés | Issue créée |
|---|---|---|---|---|---|
| **P1** | `k`-gardiens dans 196 o utiles | **Partiellement vraie** *(fausse sur la mécanique « `k` signatures dans 196 o » ; vraie sur `mx-custody` squelette et absence de décompte exact)* | Note de cadrage 1 page + intégration de **`D-159`** (auteur hors `k`, orientation préfixes 16 o, limite `< 3 nœuds`) après arbitrage utilisateur | `docs/recherche/note-k-gardiens-budget.md`, `docs/DECISIONS.md` (`D-159`, `D-054`), `docs/LIMITES.md` (`L-3`) | Aucune *(format binaire confirmé au PRD T5)* |
| **P2** | Borne CRDT (`#240` et T7a) | **Partiellement vraie** *(fausse sur `#240` — déjà fermée PR `#270` — et sur la croissance d'état à livraison complète ; vraie sur le mécanisme T7a non spécifié)* | Note de cadrage 1 page intégrant les mesures réelles `#240`, comparant 3 mécanismes candidats pour T7a + protocole T6 « nœud perdu » + vigilance anti-manipulation détection nœud mort | `docs/recherche/note-borne-crdt-t7a.md` | Aucune *(questions déjà ouvertes par `D-153`)* |
| **P3** | Chiffrement au repos (`threat model`) | **Confirmée** *(aucune `D-NNN` sur le chiffrement au repos du journal `redb` ; `M-2` ne couvre que le dictionnaire)* | Intégration de **`D-157`** (responsabilité hôte, risque accepté v1) après arbitrage utilisateur + mise à jour `SECURITE.md`, `INTEGRATION.md`, `LIMITES.md` | `docs/DECISIONS.md` (`D-157`, `D-093`), `docs/SECURITE.md` (`M-2`), `docs/INTEGRATION.md` (§9), `docs/LIMITES.md` (`L-17`) | **`#273`** *(à clore à la fusion)* |
| **P4** | Portée réelle de l'HLC sous partition | **Partiellement vraie** *(aucune mention de « LWW sémantique » dans le dépôt, mais `ARCHITECTURE.md` n'explicite pas le caractère arbitraire du départage HLC sous partition)* | Ajout d'un paragraphe factuel (6 lignes) dans `docs/ARCHITECTURE.md` §3.2 appliquant `D-137` | `docs/ARCHITECTURE.md` (§3.2, l. 96–101) | Aucune |
| **P5** | `alloc` vs Classe 0 (*bare metal*) | **Partiellement vraie** *(fausse sur `D-131` : `D-131` mentionne explicitement `#![no_std]` + `alloc` sur 128–512 Ko RAM ; vraie sur l'absence de prérequis explicite dans `INTEGRATION.md`/`LIMITES.md` et `#241` ouverte)* | Intégration de **`D-158`** (`no_std + alloc` uniquement, *bare metal* sans *heap* hors v1) après arbitrage utilisateur + mise à jour `INTEGRATION.md`, `LIMITES.md` | `docs/DECISIONS.md` (`D-158`, `D-131`), `docs/INTEGRATION.md` (§4), `docs/LIMITES.md` (`L-18`) | **`#274`** *(à clore à la fusion)* |

---

## 2. Traitement détaillé par point (Phases 1 → 2 → 3)

### P1 — `k`-gardiens dans 196 o utiles : le différenciateur n° 1 tient-il dans le budget ?

#### (a) Verdict de vérification : **Partiellement vraie** (avec erreur de mécanique dans la critique)

- **Confirmé (vrai)** :
  1. `crates/mx-custody/src/lib.rs` est un squelette de **18 lignes `src`**, **0 test**, dernier commit `5f1ba85` (2026-12-15, PR `#227` / `#218` `#![no_std]`).
  2. `D-054` (`docs/DECISIONS.md:1263-1305`, amendée par `D-133` qui reporte `ScoredPolicy` en T11, complétée par `D-152`) est l'unique décision définissant la garde par réplication `k` (`k = 2` par défaut pour `state` et `_mx`, `k = 0` pour `obs`, accusé de garde signé et groupé).
  3. Aucun décompte octet par octet ni borne du nombre d'`OpId` par accusé au palier 1 (`196 o`) n'existe dans `docs/` ou `crates/` (seul `docs/recherche/reflexion-post-t3.md:130` cite de façon informelle « ~10–15 `OpId` » sur le palier 2 `256–400 o`).
- **Réfuté / Nuancé (faux ou confus dans la critique)** :
  1. **La question « combien de gardiens tiennent dans 196 o » repose sur une prémisse mécanique erronée** : dans `D-054` et `crates/mx-ports/src/lib.rs:337` (`CustodyPolicy::on_ack(&mut self, op: &OpId, by: &NodeId)`), une trame d'accusé de garde ne transporte **jamais *k* signatures de *k* gardiens**. Chaque gardien signe et émet **son propre accusé** (1 signature Ed25519 = 64 o) ; le nœud compte localement *k* accusés distincts. Le plafond de 196 o borne donc le **nombre d'opérations groupées par accusé d'un seul gardien**, pas la valeur de `k`.
  2. **Révocation à horizon (`D-028`, `D-138`, `D-156`, PR `#250`/`#265`)** : le recalcul et le filtrage local `answer` livrés en T4 ne dépendent pas de `mx-custody`. Le caractère *best-effort* de propagation sous partition (*« La révocation ne voyage qu'avec la connectivité »*) est **déjà documenté** dans `docs/LIMITES.md` §L-3 point 3 (`l. 214-215`). En revanche, jusqu'à la livraison de `mx-custody` (`k = 2` pour `_mx`, T5) et `mx-sync` (T6), aucune garde ni réconciliation ne garantit la survie d'une révocation émise par un nœud ensuite détruit.

#### (b) Proposition de cadrage (Phase 2)
Rédiger une note de cadrage d'une page présentant le décompte exact d'un accusé signé individuel (~80–108 o fixes) :
- **Palier 1 (`196 o`)** : 2–3 `OpId` complets (32 o), **4–6 préfixes `OpId` 16 o (`D-084`)**, ou 1 racine de lot Merkle (32 o) ;
- **Palier 2 (`396 o`)** : 8–9 `OpId` 32 o ou 16–17 préfixes 16 o ;
- **Palier 3 (`1 196 o`)** : 32–33 `OpId` 32 o ou 60–62 préfixes 16 o.
Le budget de 196 o **tient mécaniquement** ; au cadrage T5, trancher : (1) préfixes 16 o + empreinte gardien 4 o (recommandé) vs `OpId` 32 o, et (2) « auteur hors `k` » pour que `k = 2` tolère un gardien perdu/hostile.

#### (c) Modifications appliquées (Phase 3)
- **Créé** : [`docs/recherche/note-k-gardiens-budget.md`](note-k-gardiens-budget.md) (note de cadrage complète d'une page, non décisionnelle).
- **Intégré après arbitrage utilisateur (2026-12-18)** : `D-159` dans `docs/DECISIONS.md` (statut `D-054` mis à jour selon `D-112`) et limite `< 3 nœuds` dans `docs/LIMITES.md` §L-3.

#### (d) Issue créée
Aucune (les points ouverts de `D-054` appartiennent au futur PRD T5).

---

### P2 — Borne de croissance CRDT : `#240` est ouvert, T7a n'est pas spécifié

#### (a) Verdict de vérification : **Partiellement vraie** (obsolète sur `#240` et sur l'état matérialisé)

- **Réfuté (faux sur `origin/main` `1722324`)** :
  1. **`#240` est FERMÉE** (PR `#270`, commit `1722324`, 2026-12-18 ; 2 commentaires, non assignée), tout comme **`#239`** (cache LRU borné, PR `#269`, commit `fe290a3`, 2026-12-18).
  2. **La mesure de croissance CRDT existe désormais dans `docs/RESULTATS.md`** (commit mesuré `1ee445b4`, `scripts/mesures-crdt.sh`, 30 graines, 3 nœuds, 8 entités, 1 000 ops, écart inter-séances = 0) et **infirme la critique sur la croissance d'état à livraison complète** : l'état matérialisé plafonne sur les éléments vivants (**1,5 à 3,3 marqueurs par élément vivant**, p99 5,2) ; c'est le **journal** qui croît linéairement (**176 à 211 o/op**).
  3. `docs/PLAN.md` l. 37 ne parle pas d'une « borne dure sur tombstones », mais de *« quotas, purge et horizon de purge bornant la rétroactivité D-028 »*.
- **Confirmé (vrai)** :
  1. **Le mécanisme concret de purge T7a n'est pas encore spécifié** : `D-054`, `D-140` et `D-153` posent les contraintes et questions ouvertes (nœud mort `L-5`, convergence face aux ops tardives, index 16 o `D-084`, signal d'audit sans collision `Snapshot`), sans arrêter le mécanisme.
  2. La croissance sous **nœud perdu définitivement ou partition très longue** (`R-10`, `L-5`) reste non mesurée (`docs/RESULTATS.md`, section `#240` : livraison complète par injection uniquement).

#### (b) Proposition de cadrage (Phase 2)
Rédiger une note de cadrage d'une page comparant **3 mécanismes candidats** pour T7a (Option 1 : fenêtre HLC locale ; Option 2 : point de contrôle d'état matérialisé par entité `D-006` ; Option 3 : purge sous stabilité causale + déclaration de nœud mort via `D-028`), avec recommandation argumentée (**combinaison Option 2 + Option 3**, rejet de l'Option 1 pure qui casse la convergence `D-153`) et protocole complémentaire T6 pour le scénario « nœud perdu » non couvert par `#240`.

#### (c) Modifications appliquées (Phase 3)
- **Créé** : [`docs/recherche/note-borne-crdt-t7a.md`](note-borne-crdt-t7a.md) (note de cadrage complète d'une page, non décisionnelle).
- `docs/DECISIONS.md` : **non modifié unilatéralement** (`D-153` renvoie déjà le choix au cadrage T7a).

#### (d) Issue créée
Aucune (`D-153` et `L-5` tracent déjà les questions pour le cadrage T7a).

---

### P3 — Chiffrement au repos : contradiction de *threat model*

#### (a) Verdict de vérification : **Confirmée** (avec nuance mineure sur `D-093`)

- **Confirmé (vrai)** :
  1. Le *threat model* inclut explicitement la capture physique de nœuds : `docs/ARCHITECTURE.md:59` (*« un nœud peut être perdu ou capturé : sa clé doit pouvoir être exclue »*), `docs/SECURITE.md:28,39,131` (`M-2`, `M-3`, `M-10`), `docs/LIMITES.md:33,152,197`, `docs/DECISIONS.md:469,503,2061` (`D-026`, `D-027`, `D-093`), `docs/brief/brief-v2.md:264`.
  2. **Aucune décision `D-NNN` dans `docs/DECISIONS.md` ne traite du chiffrement au repos du journal `redb` et de l'état CRDT.** `D-093` (`docs/DECISIONS.md:2065-2066`) ne porte que sur le **dictionnaire de noms** (*« le stockage chiffré est reporté »*).
  3. `docs/SECURITE.md:26-35` (`M-2`) ne couvre que la capture du dictionnaire de noms (*« Reporté. Le stockage chiffré du dictionnaire sur disque (T7/T15). »*), sans mentionner le journal `redb` ni les données CRDT en clair sur disque.
  4. Ni `mx-crypto-link` (`D-134`, T8 — transit) ni l'E2E (`D-145`, T15 — un nœud capturé autorisé détient les clés de groupe des données déjà reçues) ne protègent l'état au repos.

#### (b) Proposition de décision (Phase 2)
Trois options claires pour une future décision `D-NNN` (tranchée par l'utilisateur) :
- **Option A (Recommandée)** : responsabilité plateforme/OS (LUKS, FileVault, FBE, flash chiffrée) + risque accepté en v1 côté `mx` (bibliothèque sans-IO, hors gestion de keystore OS), inscrit dans `INTEGRATION.md` §9, `SECURITE.md` et `LIMITES.md`.
- **Option B** : chiffrement applicatif du journal au repos dans `mx-store-redb` dès T7a (clé fournie par l'hôte).
- **Option C** : risque accepté en v1 et chiffrement au repos reporté en T15 (avec `M-2` et l'E2E).

#### (c) Modifications appliquées (Phase 3)
- **Intégré après arbitrage utilisateur (2026-12-18)** : `D-157` dans `docs/DECISIONS.md` (statut `D-093` mis à jour selon `D-112`), `M-2` étendu dans `docs/SECURITE.md`, sous-section « Stockage au repos » dans `docs/INTEGRATION.md` §9 et limite `L-17` dans `docs/LIMITES.md`.

#### (d) Issue créée
- **Créée** : [**`#273`**](https://github.com/Alex59270/mx-mesh/issues/273) — *« Sécurité (T7a) : trancher le chiffrement au repos du journal redb et de l'état CRDT »* (labels `needs-triage`, `question`, `area:mesh` ; jalon `Tranche 7`).

---

### P4 — HLC : dire ce que le mécanisme fait vraiment

#### (a) Verdict de vérification : **Partiellement vraie**

- **Confirmé (vrai)** :
  1. `D-137` (`docs/DECISIONS.md:3036-3043`) lève bien le plafond de dérive sur `state` et `_mx` (*« l'ordre causal du DAG prime, l'HLC ne départage que des têtes concurrentes »*).
  2. `docs/ARCHITECTURE.md` (§3.2 l. 92–95 et §3.3 l. 108–109) et `README.md` (l. 38) mentionnent « dernière valeur » et « registre LWW » **sans jamais expliciter** que, sous partition multi-jours sans NTP, le départage `(hlc, author, OpId)` entre écritures concurrentes est **déterministe mais sémantiquement arbitraire**.
- **Nuancé (aucune contradiction formelle trouvée)** :
  1. Aucun fichier du dépôt ne revendique un « LWW sémantique » ni un « ordre sémantique » (`git grep` : 0 occurrence).
  2. `GLOSSARY.md:123-125` précise déjà que `(hlc, author, OpId)` *« ne départage que des écritures concurrentes »*.

#### (b) Proposition (Phase 2)
Insérer un paragraphe factuel de 6 lignes dans `docs/ARCHITECTURE.md` §3.2 (source d'architecture unique, `D-111`) explicitant la portée réelle de l'HLC sous partition conformément à `D-137` (sans nouvelle décision `D-NNN` nécessaire).

#### (c) Modifications appliquées (Phase 3)
- **Modifié** : `docs/ARCHITECTURE.md` (§3.2, lignes 96–101, toutes lignes ≤ 100 car.) — ajout du point **« portée réelle de l'HLC sous partition (D-137) »** indiquant que sur `state` l'ordre causal du DAG prime toujours, et que sous partition sans NTP le départage `(hlc, author, OpId)` des écritures concurrentes est **déterministe** (convergent) mais **sémantiquement arbitraire**, et non un *last-write-wins* chronologique garanti.

#### (d) Issue créée
Aucune.

---

### P5 — `alloc` vs « Classe 0 » : critère d'intégration non tranché

#### (a) Verdict de vérification : **Partiellement vraie** (fausse sur `D-131`, vraie sur le critère d'intégration explicite)

- **Réfuté (faux dans la critique externe)** :
  1. **Il est faux que `D-131` ne dise pas si la Classe 0 inclut `alloc`.** La section `- **Conséquences** :` de `D-131` (`docs/DECISIONS.md:2872`) écrit explicitement : *« justifie `#![no_std]` + `alloc` (D-129), l'indexation disque `redb` (T7a) et l'ajout d'une cible contrainte dans les futurs benchmarks (`docs/RESULTATS.md`). »* De plus, `D-131` (`l. 2862-2865`) définit la Classe 0 comme **MCU ESP32 / STM32 de 128–512 Ko RAM** (~60–90 Ko RAM moteur), pas Cortex-M0 sans heap.
- **Confirmé (vrai)** :
  1. Les 6 crates du cœur (`mx-core`, `mx-ports`, `mx-crypto`, `mx-registry`, `mx-dag`, `mx-engine`) ainsi que `mx-crdt` (`D-149`) compilent en `#![no_std]` + `extern crate alloc` (PR `#227`, `205b3ed`, 2026-12-15).
  2. **Aucun document d'intégration (`docs/INTEGRATION.md`, `docs/ARCHITECTURE.md`, `docs/LIMITES.md`) n'énonce explicitement qu'un allocateur global (`alloc` / heap) est obligatoire** et que le *bare metal* sans heap (Cortex-M0, RTOS statiques sans allocation dynamique) est hors périmètre.
  3. `#241` (*« Mesure du profil de classe 0 sur l'hôte et compilation croisée `no_std` »*) est **ouverte** (2 commentaires, non assignée), et toutes les mesures de `docs/RESULTATS.md` sont à ce jour réalisées uniquement sur PC x86_64 Windows (`i7-14700HX`), avec un facteur ×100 supposé vers MCU.

#### (b) Proposition de décision (Phase 2)
Trois options à trancher (complétant `D-131` sans le contredire) :
- **Option A (Recommandée)** : confirmer explicitement **Classe 0 = `no_std + alloc` uniquement** (MCU ≥ 128 Ko RAM avec allocateur : ESP32, STM32 Cortex-M4/M7, nRF52) et déclarer le *bare metal* sans heap hors périmètre v1 dans `D-131` (ou nouvelle `D-NNN`), `docs/INTEGRATION.md` et `docs/LIMITES.md`.
- **Option B** : mode `no-alloc` sur tout le cœur (refonte lourde incompatible avec le calendrier MVP `D-133`).
- **Option C** : deux modes (Classe 0 `no_std + alloc` + profil futur minimal `no-alloc` encodeur/signataire d'`obs` uniquement, sans DAG ni CRDT).

#### (c) Modifications appliquées (Phase 3)
- **Intégré après arbitrage utilisateur (2026-12-18)** : `D-158` dans `docs/DECISIONS.md` (statut `D-131` mis à jour selon `D-112`), prérequis `alloc` ajouté dans `docs/INTEGRATION.md` §4 et limite `L-18` dans `docs/LIMITES.md`.

#### (d) Issue créée
- **Créée** : [**`#274`**](https://github.com/Alex59270/mx-mesh/issues/274) — *« Cadrage Classe 0 : expliciter le prérequis alloc (heap) et le statut du bare metal sans allocateur »* (labels `needs-triage`, `question`, `area:mesh` ; jalon `Tranche 4`).

---

## 3. Points restant à trancher aux prochains cadrages

À la suite des arbitrages de l'utilisateur du 2026-12-18 (`D-157` pour P3, `D-158` pour P5, `D-159` pour P1), seuls deux points de cadrage restent ouverts pour leurs tranches respectives :

1. **Cadrage T5 (`D-159`, `note-k-gardiens-budget.md`)** : confirmer le format binaire exact de l'accusé de garde (préfixes 16 o vs `OpId` 32 o, nombre maximal d'entrées, clés autorisées et contexte `mx/v1/sig-custody` de `D-039`) avant tout code `mx-custody`.
2. **Cadrage T7a (`D-153`, `note-borne-crdt-t7a.md`)** : choisir le mécanisme concret de purge (combinaison Option 2 + Option 3 recommandée vs Option 3 pure) après les mesures T6 « nœud perdu ».

---

## 4. Ce que je n'ai pas fait et pourquoi

- **Aucune clôture anticipée des issues `#273` et `#274`** : elles restent ouvertes tant que `D-157` et `D-158` ne sont pas fusionnées sur `main` (la PR portera `Closes #273` et `Closes #274`).
- **Aucun protocole de mesure proposé pour `#240`** : `#240` a déjà été fermée par la PR `#270` (`1722324`, 2026-12-18) avec ses mesures publiées dans `docs/RESULTATS.md` ; seul le protocole complémentaire « nœud perdu / partition longue » (T6) a été documenté dans `note-borne-crdt-t7a.md`.
- **Aucune diffusion, aucun push, aucune PR ouverte** : les modifications restent en local sur la branche `docs/verification-5-points-2026-12-18` jusqu'à feu vert final de l'utilisateur.
- **Aucun code Rust modifié** (strictement hors périmètre de la mission).
