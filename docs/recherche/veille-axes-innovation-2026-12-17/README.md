# Rapport de veille stratégique et technique — Axes d'innovation (2026-12-17)

> **Date** : 2026-12-17 · **Commit audité** : `3c51011` (`main`, post-cadrage T4 `D-137` à `D-148`)  
> **Document source archivé** : [`source-veille-deepseek-2026-12-17.md`](source-veille-deepseek-2026-12-17.md)  
> **Méthode** : 2 vagues d'analyse orchestrées par 8 agents légers (faible coût en tokens, lecture seule) + vérification Web des références externes : (1) scoring critique des **16 propositions** face aux décisions `D-NNN` ; (2) audit profond du **code Rust réel** (`mx-core`, `mx-crypto`, `mx-registry`, `mx-dag`, `mx-engine`, `mx-store-mem`, `mx-ports`, `mx-sim`, `xtask`) formalisé dans 5 notes techniques (`N0` à `N4`).  
> **Portée** : dossier d'aide à la décision managériale. **Il ne décide rien seul** — les
> arbitrages `A1` à `A7` issus de cette veille ont été tranchés par l'utilisateur le 2026-12-17
> (et ajustés après relecture indépendante) dans [`docs/DECISIONS.md`](../../DECISIONS.md)
> (**D-151 à D-154**).

## Contenu du dossier

| Fichier | Contenu |
|---|---|
| `README.md` *(ce fichier)* | Synthèse exécutive, classement et scoring des 16 propositions, alignement valeur/concurrence, feuille de route et arbitrages `A1`–`A7` |
| [`source-veille-deepseek-2026-12-17.md`](source-veille-deepseek-2026-12-17.md) | Document de veille source archivé tel quel (non décisionnel) |
| [`notes/N0-audit-references-externes.md`](notes/N0-audit-references-externes.md) | **N0** — Vérification Web des 15+ références externes (IETF, IEEE, ACM, PyPI, crates.io) et erreurs chiffrées détectées |
| [`notes/N1-levier-benchmark-ddil-revocation.md`](notes/N1-levier-benchmark-ddil-revocation.md) | **N1** — Audit `mx-sim`/`mx-engine`/`xtask`, spécification `mx-bench-ddil` (coût révocation `D-028`, `t_converge`, 4 TOML), matrice concurrentielle et Go/No-Go `turmoil` T8 |
| [`notes/N2-levier-energie-ordonnancement.md`](notes/N2-levier-energie-ordonnancement.md) | **N2** — Audit `mx-ports`/`mx-sched`/`mx-custody`, physique LoRa EU868 1 % (SF7 vs SF10), CPU Classe 0, proxy énergie `mx-sim`, `DutyCycleBucket` et `PowerClass` anti-`R-14` |
| [`notes/N3-levier-conflict-inbox-purge.md`](notes/N3-levier-conflict-inbox-purge.md) | **N3** — Audit `mx-dag`/`mx-store-mem`/`mx-crdt`, spécification **Conflict Inbox / MVR** (`< 2 Ko` RAM, `0 o` fil), triptyque Purge T7a (`purged_ops`, `SnapshotTainted`), bloc `INTEGRATION.md` et double compteur HLC (`2099`/`1970`) |
| [`notes/N4-securite-zero-trust-pqc-interop.md`](notes/N4-securite-zero-trust-pqc-interop.md) | **N4** — Audit `mx-registry` (`expires_at` = `+10 o` CBOR → 172–178 o Forme 3), table PQC vs Paliers 1/2/3, gap découverte BLE/Wi-Fi Direct, scorecard concurrentiel `/30` et modèle Open-Core |

---

## 1. Synthèse exécutive (vue Manager)

### Le verdict en 5 faits chiffrés

1. **La veille externe valide la thèse `mx` mais arrive après la bataille sur 6 des 16 sujets (moyenne 16,7/20)** : modèle temporel par classe (`4.4`, `D-137`), Zero Trust hors ligne (`2.2`), croissance CRDT hybride (`4.2`), simulation déterministe sans-IO (`7.1`), révocation à horizon/seuils/équivoque (`2.3`) et représentation compacte `v1-rc` (`5.2`) sont **déjà livrés ou cadrés** dans le dépôt (`D-026..D-029`, `D-065`, `D-135`, `D-137..D-142`, `D-147`).
2. **Cinq leviers nets à fort ROI ont été spécifiés sur le code réel** — tous compatibles avec le gel `v1-rc` (`D-130`) et le chemin critique MVP `T4 → T9a` (`D-133`) :
   - **Benchmark DDIL ouvert `mx-bench-ddil` + Coût de révocation `D-028` (`7.2`, 19/20, CT T4–T6, voir `N1`)** : 2 nouvelles métriques phares ($T_{\text{recalc}}$, $\rho_{\text{leak}}=0\%$, `t_converge`, $\eta_{\text{wire}}$) + 4 scénarios TOML reproductibles `S1`–`S4` — arme commerciale asymétrique face à Ditto (0 benchmark public à 1 kbit/s) et Meshtastic (stateless).
   - **Efficacité énergétique locale & `DutyCycleBucket` (`5.1`, 16/20, CT T5/T6 → T11, voir `N2`)** : en LoRa EU868 1 % (`36 s/h`), le débit chute à **~13,6–16,6 `state`/h en SF10** (et **~5,6–6,8/h** si 1 parent manque), tandis que la radio TX domine le CPU Ed25519 d'un facteur **17× à 615×** (hors rafale `MAX_RESOLUTION_TRIES = 16` → 240 ms). Réponse : proxy déterministe 4 compteurs dans `mx-sim` (`bytes_tx`, `frames_tx`, `ed25519_verifs` réelles, `ed25519_signs`), coalescence + crédits `L-13` + seau *duty-cycle* avec **réserve 15–20 % `Flash`/`_mx`** dans `mx-sched`, et `PowerClass` authentifié anti-`R-14` en T11.
   - **« Conflict Inbox » / Multi-Value Register (`4.1`, 13/20, MT T7a–T9a, voir `N3`)** : exploite `heads.len() > 1` (indexé par `D-140`) avec **`0` octet sur le fil** et **`< 2 Ko` RAM en Classe 0** (borné par `#89`) via `Adapter::publish_conflict` par défaut — évite qu'un LWW silencieux n'écrase une alerte secours terrain dans `mx-adapter-cot`.
   - **Durcissements ciblés `T4`/`T5`/`T8` (`2.2`, `4.4`, `7.1`, voir `N1`/`N3`/`N4`)** : (a) **double compteur HLC `ahead` + `behind`** dès T4 pour détecter une RTC locale bloquée en `2099` ou `1970` ; (b) champ optionnel **`expires_at: Option<Hlc>`** (TTL long, `+10 o` CBOR → **172–178 o** en Forme 3, 0 o si absent) dans `_mx` en T5 avant gel `format-v1.0` ; (c) **`turmoil` en `dev-dependency` de `matrix` (GO ciblé T8, 3–5 j)** pour tester `Noise_XX` + révocation `D-147` en async, sans toucher au sans-`tokio` de `mx-transport-udp`.
   - **Verrouillage T7a du triptyque Purge / Révocation `D-028` / Nœud mort (`4.2`, 18/20, voir `N3`)** : table `purged_ops` + `Refusal::BeforePurgeHorizon` (supprime l'`AwaitingParents` infini), compaction locale sous 4 préconditions strictes (`k` gardiens `D-054`, fenêtre rétention, stabilité causale/mort `L-5`), alerte d'audit `SnapshotTainted`, et règle d'atomicité **« 1 entité `OR-map` = 1 unité atomique »** dans `INTEGRATION.md`.
3. **Six sujets sont écartés pour préserver la vélocité MVP (`T4 → T9a`)** : RL/fédéré (`3.2`, 5/20), communication sémantique neuronale (`3.3`, 4/20), routage DTN cœur (`3.1`, 8/20), accusations locales MANET (`2.3`, DoS), LoRe/escrow & transactions multi-entités (`4.1`/`4.3`, 7/20), IETF OMP `-00` (`6.1`) et Matter (`6.2`).
4. **Seul vrai angle mort concurrentiel assumé : la découverte mobile proximité (BLE / Wi-Fi Direct) (`1/5` vs Ditto `5/5`, voir `N4`)** — mais son coût plateforme (Android/iOS + UniFFI) impose d'utiliser les entretiens opérateurs **`D-143`** (avant T6) comme porte de déclenchement post-T9a.
5. **Audit factuel des sources (`N0`)** : 100 % des références principales citées existent réellement, mais la veille source contient **2 erreurs chiffrées majeures sur le PQC (`2.1`)** : **ML-KEM-768 = 1 184 o** (non 1 568 o = ML-KEM-1024) et **ML-DSA-44 = 2 420 o** (non 666 o = FN-DSA-512). Les chiffres du dépôt (`FORMAT.md §8`, `LIMITES.md §L-6`) sont déjà exacts.

---

## 2. Classement et scoring global des 16 propositions

Chaque proposition est notée sur **4 critères (/5 chacun, total /20 et /100)** : **Alignement Vision MX** (`D-124`/`D-144`/`no_std`/`200 o`), **Impact Valeur** (moat concurrentiel), **Faisabilité & Maturité** (Classe 0, partitions multi-jours, maturité standards) et **ROI Coût/Effort** (gain net vs coût/risque MVP).

| Rang | ID | Axe | Proposition / Technologie | Align. | Valeur | Faisab. | ROI | /20 | /100 | Statut vs MX | Horizon | Note |
|---:|---|---|---|---:|---:|---:|---:|---:|---:|---|---|---|
| 1 | **4.4** | Données & Temps | Modèle temporel sous dérive d'horloge | 5 | 4 | 5 | 5 | **19** | **95** | Couvert (`D-137`) + **compteur `behind`** | CT (T4–T6) | `N3` |
| 2 | **7.2** | Validation | Métriques standardisées & `mx-bench-ddil` | 5 | 5 | 4 | 5 | **19** | **95** | **Levier prioritaire à activer** | CT (T4–T6) | `N1` |
| 3 | **2.2** | Sécurité | Zero Trust hors ligne (`AccessPolicy`, `expires_at`) | 5 | 5 | 4 | 4 | **18** | **90** | En cours (T5/T8) + **micro-levier `expires_at`** | CT–MT (T5–T8) | `N4` |
| 4 | **4.2** | Données & Temps | Croissance métadonnées CRDT & Purge T7a | 5 | 5 | 4 | 4 | **18** | **90** | En cours (T4→T7a) + **`purged_ops`** | MT (T7a) | `N3` |
| 5 | **7.1** | Validation | Simulation déterministe (`mx-sim` + `turmoil` T8) | 5 | 4 | 5 | 4 | **18** | **90** | Couvert + **GO ciblé `turmoil` `matrix` T8** | CT–MT (T6/T8) | `N1` |
| 6 | **2.3** | Sécurité | Révocation hors ligne (horizon, seuils, équivoque) | 5 | 4 | 4 | 4 | **17** | **85** | En cours (T4–T5) ; **rejet MANET** | CT (T4–T5) | `N4` |
| 7 | **5.1** | Énergie | Efficacité énergétique locale & *duty-cycle* | 4 | 4 | 4 | 4 | **16** | **80** | **Levier prioritaire à activer** | CT→LT (T5–T11) | `N2` |
| 8 | **4.1** | Données & Temps | CRDT & invariants (**Conflict Inbox / MVR** vs LoRe) | 3 | 4 | 3 | 3 | **13** | **65** | **Levier MVR à activer** / Rejet LoRe | MT (T7a–T9a) | `N3` |
| 9 | **6.1** | Interopérabilité | Maillage multi-radio (OMP vs `mx-link`/MeshCore) | 3 | 4 | 2 | 2 | **11** | **55** | Partiel (T11, MeshCore `D-148`) / **Rejet OMP** | LT (T11+) | `N4` |
| 10 | **5.2** | Énergie | Compression & représentation adaptative | 3 | 2 | 3 | 2 | **10** | **50** | Couvert (`v1-rc`) / **Rejet compression dyn.** | CT (clos T6) | `N2` |
| 11 | **6.2** | Interopérabilité | Interopérabilité écosystèmes (Matter / fédération) | 2 | 3 | 3 | 2 | **10** | **50** | **Rejet Matter** / Fédération v2 | LT / Rejet | `N4` |
| 12 | **3.1** | Réseau & Routage | Routage DTN sous incertitude (SCG, MISSION) | 2 | 2 | 2 | 2 | **8** | **40** | **Rejet routage** / Exp. locale `D-148` | LT (T11 / v2) | `N2` |
| 13 | **4.3** | Données & Temps | Atomicité en réplication partielle | 2 | 2 | 2 | 1 | **7** | **35** | **Rejet v1** (règle `OR-map` `INTEGRATION.md`) | Rejet / v2 | `N3` |
| 14 | **2.1** | Sécurité | Transition post-quantique sous contrainte 200 o | 2 | 2 | 1 | 1 | **6** | **30** | Différé v2 (Palier 3 / lots T15) ; **rejet LMS** | LT (T15 / v2) | `N4` |
| 15 | **3.2** | Réseau & Routage | Apprentissage par renforcement (RL) contraint | 1 | 1 | 2 | 1 | **5** | **25** | **Hors périmètre / À écarter** | Rejet | `N2` |
| 16 | **3.3** | Réseau & Routage | Communication sémantique (auto-encodeurs) | 1 | 1 | 1 | 1 | **4** | **20** | **Hors périmètre / À écarter** | Rejet | `N2` |

### Visualisation des scores

```mermaid
xychart-beta
    title "Score global sur 20 des 16 propositions de la veille"
    x-axis ["4.4", "7.2", "2.2", "4.2", "7.1", "2.3", "5.1", "4.1", "6.1", "5.2", "6.2", "3.1", "4.3", "2.1", "3.2", "3.3"]
    y-axis "Score (/20)" 0 --> 20
    bar [19, 19, 18, 18, 18, 17, 16, 13, 11, 10, 10, 8, 7, 6, 5, 4]
```

### Cartographie par horizon d'exécution

```mermaid
flowchart LR
    CT["Court terme (T4-T6)<br/>MVP Cœur & Mesures"] --> MT["Moyen terme (T7a-T9a)<br/>MVP Déployable & Vitrine"]
    MT --> LT["Long terme (T11-T15 / v2)<br/>Palier 2 & Recherche"]

    CT1["7.2 mx-bench-ddil (S1-S4)<br/>+ Coût révocation D-028 (N1)"] --- CT
    CT2["5.1 Proxy énergie 4 compteurs<br/>+ DutyCycleBucket Flash (N2)"] --- CT
    CT3["2.2/2.3 AccessPolicy, #89/#90<br/>+ Option expires_at +10o (N4)"] --- CT
    CT4["4.4 D-137 + Compteur behind<br/>7.1 Console #144 (N1/N3)"] --- CT

    MT1["4.2 Purge redb + purged_ops<br/>+ SnapshotTainted (N3)"] --- MT
    MT2["4.1 Conflict Inbox / MVR<br/>0 o fil · < 2 Ko RAM (N3)"] --- MT
    MT3["7.1 turmoil dev-dep matrix T8<br/>2.2 Coupure Noise / PSK (N1/N4)"] --- MT
    MT4["4.3 Règle OR-map INTEGRATION<br/>6.2 CoT 51 fixtures + Docker (N1/N3)"] --- MT

    LT1["5.1 PowerClass anti-R-14 (T11)<br/>3.1 Exp. locale post-T6 (N2)"] --- LT
    LT2["6.1 mx-link T11 + MeshCore MIT<br/>+ BLE externe si D-143 (N4)"] --- LT
    LT3["2.1 X25519+ML-KEM-768 Palier 3<br/>+ ML-DSA-44 lots Merkle v2 (N4)"] --- LT
```

---

## 3. Proposition de valeur et positionnement concurrentiel (`N1`, `N4`)

> **Règle d'honnêteté (`D-146`)** : cette grille interne auto-évaluée compare une **cible non
> livrée (`T9a`)** à des produits existants ; elle sert uniquement à structurer les entretiens
> `D-143` et **ne doit pas être publiée sur la page *Why mx*** (où seuls les faits livrés et
> mesurés ont place). À la date de cet audit (fin T3), les briques CRDT, ordonnanceur, garde,
> réconciliation et chiffrement de lien restent à livrer (`T4–T8`).

| Axe (`/5`) | `mx` *(cible T9a)* | `Ditto` | `Zenoh seul` | `Meshtastic + TAKPacket` | `Reticulum` |
|---|---:|---:|---:|---:|---:|
| **Convergence CRDT** | **4** | **5** | 1 | 1 | 1 |
| **Révocation hors ligne** | **5** | 3 | 2 | 1 | 2 |
| **Budget ≤ 200 o** | **4** | 1 | 3 | **4** | **4** |
| **Auditabilité / Déterminisme** | **5** | 1 | 3 | 2 | 3 |
| **Découverte Mobile** | **1** *(angle mort assumé)* | **5** | 2 | **4** | 2 |
| **Licence / Souveraineté** | **5** *(Apache 2.0)* | 1 | **5** | 3 *(GPL-3.0)* | 2 *(non-OSI)* |
| **Total (/30)** | **24 / 30** | **16 / 30** | **16 / 30** | **15 / 30** | **14 / 30** |

**Implication Open-Core (`pack-business-model-mx.md`, `N4`)** : cœur + `matrix` + transports de base + `FORMAT.md` en **Apache 2.0** (zéro friction, souveraineté) ; monétisation hors cœur sur (1) console pro de supervision/rejeu (`#144`), (2) plan de contrôle PKI/HSM & gouvernance `AccessPolicy`, (3) SDK OEM / UniFFI mobile + adaptateur proximité BLE/Wi-Fi Direct (si déclenché par `D-143`), (4) qualification FIPS/ANSSI & SLA.

---

## 4. Repères chiffrés clés issus de l'audit code (`N1`–`N4`)

| Domaine | Fait mesuré ou calculé sur le code réel | Source |
|---|---|---|
| **LoRa EU868 1 % (`36 s/h`)** | Trame `162–200 o` : **261–318 ms** en SF7 (max 113–138 trames/h) ; **1 518–1 845 ms** en SF10 brut (max **19,5–23,7 trames/h**, soit **5,6–6,8 `state`/h** sous 30 % perte + 1 parent manquant) | `N2 §2.1` |
| **Radio vs CPU Classe 0** | TX LoRa domine `verify_strict` Classe 0 (`3–15 ms`) de **17× à 615×**, sauf rafale `MAX_RESOLUTION_TRIES = 16` (**48–240 ms** de gel CPU) | `N2 §2.2` |
| **PQC vs Palier 1 (`196 o`)** | Ed25519 = **161 o** (**1 trame**) · FN-DSA-512 = **764 o** (4 trames, FPU critique) · ML-DSA-44 = **2 518 o** (13 trames) · SLH-DSA-128s = **7 954 o** (41 trames, ~64 s à 1 kbit/s) · ML-KEM-768 = **1 184 + 1 088 o** (Palier 3 uniquement) | `N4 §2.2` |
| **`expires_at` dans `_mx`** | `0 o` si `None` (byte-for-byte identique) ; **`+10 o`** si `Some(Hlc)` → **172–178 o** en Forme 3 (marge 18–24 o sous 196 o) | `N4 §1.2` |
| **Conflict Inbox / MVR** | **`0 o` sur le fil `v1-rc`** ; **`0 o` RAM au repos** ; **`1,15 à 2,2 Ko` RAM** par entité en conflit actif ($H_{\max} = 16$, `#89`) | `N3 §2.3` |
| **`turmoil` en T8** | **GO** en `dev-dependency` de `matrix` (3–5 j, compatible `xtask/src/rules.rs`) ; **NO-GO** dans `mx-sim` et **NO-GO** conversion `mx-transport-udp` vers `tokio` (utiliser un double synchrone `LoopbackDatagram`, 1–1,5 j) | `N1 §4.3` |

---

## 5. Arbitrages managériaux tranchés (`A1`–`A7` → `D-151` à `D-154`)

*(Tableau d'origine de la veille ; les décisions définitives retenues après relecture font foi dans
[`docs/DECISIONS.md`](../../DECISIONS.md), **D-151 à D-154** : report T6 de `T_recalc` et du
garde-fou RTC à seuil long multi-auteurs, passage de `DutyCycleBucket` et de la purge T7a en
questions de cadrage, `PowerClass` hors `_mx`, et bloc `INTEGRATION.md` limité au livré actuel.)*

| # | Arbitrage proposé | Horizon | Effort estimé | Note | Recommandation |
|---:|---|---|---|---|---|
| **A1** | Activer **`mx-bench-ddil`** : ajouter coût de révocation `D-028` ($T_{\text{recalc}}$, $\rho_{\text{leak}}=0\%$) dès T4, puis `t_converge` + 4 scénarios TOML `S1`–`S4` dès T6 (`7.2`) | T4–T6 | 2–3 j (T4) + 6–8 j (T6) | `N1` | **Valider immédiatement** |
| **A2** | Ajouter le **double compteur HLC (`ahead` + `behind`)** dans le codage `D-137` de T4 pour détecter les pannes RTC `2099` / `1970` (`4.4`) | T4 | < 0,5 j | `N3` | **Valider pour T4** |
| **A3** | Activer le **proxy énergétique 4 compteurs** dans `mx-sim`/`mx-metrics` (T6), le **`DutyCycleBucket` à réserve `Flash`** dans `mx-sched` (T5) et **`PowerClass` anti-`R-14`** dans `ScoredPolicy` (T11) (`5.1`) | T5 / T6 / T11 | Intégré à T5/T6/T11 | `N2` | **Valider au cadrage T5** |
| **A4** | Évaluer au cadrage T5 le champ optionnel **`expires_at: Option<Hlc>`** (TTL long, `+10 o` CBOR) dans `_mx` avant gel `format-v1.0` (`2.2`) | T5 | 1 j | `N4` | **Arbitrer au cadrage T5** |
| **A5** | Planifier **Conflict Inbox / MVR** (`ReadConflict`, `Adapter::publish_conflict`, `0 o` fil) et le triptyque **Purge T7a** (`purged_ops`, `BeforePurgeHorizon`, `SnapshotTainted`) (`4.1`, `4.2`) | T7a–T9a | 3–5 j (MVR) + cadrage T7a | `N3` | **Planifier post-T4** |
| **A6** | Retenir **`turmoil` en `dev-dependency` de `matrix`** + double synchrone dans `mx-transport-udp` (gardé sans `tokio`) pour éprouver `Noise_XX` + révocation `D-147` (`7.1`) | T8 | 4–6 j | `N1` | **Planifier au cadrage T8** |
| **A7** | Mettre à jour `docs/LIMITES.md` (rejets explicites RL, sémantique IA, MANET accusations, LoRe, OMP `-00`, Matter ; correction tailles ML-KEM-768 / ML-DSA-44) et `docs/INTEGRATION.md` (règle `OR-map` atomique `4.3`) | Maintenant / T9a | < 0,5 j | `N0`, `N3` | **Valider pour hygiène doc** |
