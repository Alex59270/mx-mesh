# Fiche T6b : réconciliation, garde, débit L-27 et simulateur

> **Date** : 2026-12-26. **À lire** : au cadrage `/grill-with-docs` de la **Tranche 6b** et
> **impérativement avant de lancer la campagne Pareto / Vague 1 (`128, 160, 184 o`)**.
> **Portée** : constats et points d'arbitrage ; **ne décide rien** (`docs/DECISIONS.md` fait foi).

## 1. Piège critique avant la Vague 1 du benchmark T6b (`128, 160, 184 o`)

- **Constat vérifié** :
  - `crates/mx-sync/src/config.rs` (`MIN_BUDGET_BYTES = 160`) relève silencieusement tout budget
    inférieur à `160 o` ;
  - `crates/mx-engine/src/custody.rs` (`MAX_CUSTODY_PREFIXES = 5`, soit `168 o` sur le fil) et
    `enqueue_ack` ne consultent jamais `budget_of(link)` ;
  - `crates/mx-sched/src/lib.rs` (`fits_budget`) écarte silencieusement (`oversized_dropped`) toute
    trame dépassant `budget_of(link)`.
- **Conséquence** : à `128 o` (et à `160 o` dès que `k > 0`), les paquets `mx-sync` pleins et les
  `CustodyAck` de 5 préfixes sont perdus en boucle → **les points `128 o` et `160 o` de la Vague 1
  de D-180 seraient faussés** (les points `200–1 500 o` ne sont pas touchés par ce seuil).
- **À faire avant Pareto** : adapter dynamiquement le nombre de préfixes d'un `CustodyAck` à
  `(budget_of(link) - 83) / 17` et rendre `mx-sync` cohérent avec les budgets `< 200 o` mesurés par
  D-180 (le refus d'un budget `< 200 o` en déploiement relève de `matrix` selon D-046, pas d'un
  drop silencieux dans le moteur).

## 2. Pack `mx-sync` à traiter ensemble avec `#404` avant Pareto

Modifier ces trois points **ensemble** sur la même grille évite de rejouer deux fois Pareto :

1. **`#404` (taille des listes `Body::Ids` sur gros budgets)** : plafonner les listes sur `1 200 o`
   (essai jetable `#404` : `8,30 Mo → 4,30 Mo` sur `100k / 1 % éparpillés`).
2. **`FANOUT = 16` fixe sur 200 o** (`crates/mx-sync/src/pos.rs:9`, `core.rs:367-391`) : avec
   `short_fingerprint_up_to = 0` par défaut, seules 5 entrées sur 16 tiennent dans 200 o et les
   11/16 restants retombent dans le reste non découpé. Adapter `fanout` au budget restant (bornes
   explicites sur le fil → format inchangé).
3. **`extent()` = 64 à 128 appels `sync_digest`** (`crates/mx-sync/src/core.rs:396-425`) :
   dichotomie 64 bits sur `u64::MAX` (×2 en `Pass::Rest`), consommant 130 unités `Work` par
   découpage ouvert et sensible aux sauts HLC (D-137). Borner la précision utile en T6b (et préparer
   `max_sync_key` / quantiles dans `mx-ports` pour T7a).
4. **Double session simultanée** (`engine.rs:1849-1851`) : recevoir un `Sync` déclenche aussitôt
   `start_sync(from, now)`, créant 2 sessions symétriques (2× octets/CPU). L-25 a montré qu'un
   retrait naïf dégradait S2 sous perte (la 2e session servait de redondance accidentelle).
   **Arbitrage T6b** : mesurer 1 vs 2 initiateurs à 30 % de perte *après* renvoi de la 1re requête
   / pacing L-27 avant de trancher.
5. **Micro-coûts internes `mx-sync`** : `push_list` `O(K² log K)` (`core.rs:444-458`), `compare`
   allouant 2 `BTreeSet` sur des tranches déjà triées (`core.rs:307-319`), `fingerprint::varint`
   allouant un `Vec<u8>` par empreinte (`fingerprint.rs:21-35`), `TYPE_SYNC` décodé 5× en RX + 4×
   en TX (un lecteur d'en-tête 0-alloc `sync_header(&[u8])` supprime les décodages redondants).

## 3. Regroupement des `CustodyAck` et garde sous dégradation

- **`CustodyAck` émis à 0 ms** (`engine.rs:2299-2314`) : `has_immediate_work()` arme
  `emit_due = Some(now)` dès le 1er accusé → émission unitaire (`100 o` + 1 sig + 1 vérif) au lieu
  d'un lot de 5 (`33,6 o/op`, −66 %). Mesuré sur S2 garde (`#429`) : `13,2 à 15,7 %` de `bytes_tx`.
  - **Compromis à arbitrer** : une fenêtre de regroupement courte (`50–150 ms`, hors `Flash` ou lot
    plein) réduit de 50 à 65 % les octets et la crypto `CustodyAck`, au prix d'un `Action::Secured`
    légèrement plus tardif (négligeable devant `retransmit_after = 5 000 ms`).
- **Autres points garde (hors `#443` livré et `#437` L-30)** :
  - `due_for_retransmit` réarme indéfiniment des réémissions à vide quand `is_k_unreachable()` ou
    que `pending_guardians` est vide (`mx-custody/src/lib.rs:477-498`) ;
  - `on_link_up` (`lib.rs:514-541`) repousse toute échéance à `now + 5 s` (famine de réémission si
    le lien bat < 5 s) et copie tout `deadlines` ;
  - `sync_guardian_expiries` (`engine.rs:1337-1366`) enregistre toutes les clés à cutoff (pas
    seulement les gardiens) et tourne 2× par paquet.

## 4. L-27, échéances 0 ms, `Pending.unverified` et `mx-sched`

- **Spin-loops 0 ms & L-27** : sur lien saturé en crédit (`link_credits < budget`) avec
  `answer_queues` non vide, `emit_due = Some(now)` tourne en boucle à 0 ms (contournant L-13 et
  tous les plafonds par `Tick`). Remplacer les plafonds « par `Tick` » par un seau à jetons en
  temps monotone (L-27) et ne pas armer `emit_due` tant que le crédit ne permet pas d'émettre.
  Ajouter `reopen_blocked` à `has_immediate_work()` et corriger `LinkBootstrap::next_deadline()` qui
  renvoie `UnixMillis(0)` au `LinkUp`.
- **Plafonds D-131 sur passerelles** : hors classe 0, `max_verifs_per_tick` vaut `None` alors que
  D-131 fixe déjà 32–64 (classe 1) et 256–512 (classe 2) — à câbler avec L-27.
- **`Pending.unverified` (cap 16, éviction FIFO anti-causale)** (`pending.rs:299-354`) : en forme 3,
  un trou dans une chaîne > 16 ops évince le 1er descendant immédiat de l'ancêtre manquant, cassant
  la chaîne (aggrave L-25). Piste : éviction LIFO / HLC max + dédoublonnage des `ParentsRequest`
  identiques + éviter le `O(U²)` de `settle()`.
- **`NameHint` non authentifié** (`engine.rs:1899-1902`) : 8 `Composite` de faux `NameHint` vident
  `NameTable` (64 entrées classe 0) et déclenchent `settle()`. N'admettre un `NameHint` que s'il
  correspond à un `ShortNameId` attendu (ou hors éviction des noms vérifiés).
- **`mx-sched` (à ne toucher que sur mesure T6b)** :
  - Sous crédit D-193, 4 chemins (`enqueue_all`, `retransmit`, `enqueue_sync_operations`,
    `AnswerQueue`) peuvent ré-enfiler le même `OpId` sans déduplication ni borne de file ;
  - Un flux `Routine` sporadique capte jusqu'à 33 % du lien car `!routine_pending` efface la dette
    négative (comportement figé par un test dans `mx-sched/tests/scheduler.rs`) ;
  - HoL blocking strict dans `plan_queue` (les 43 o libres après une op de 150 o à 200 o ne sont
    pas remplis par un petit message de contrôle), `drop_oversized` `O(Q)` par `next_frame`,
    `promote(Routine)` en `O(Q)`, `VecDeque` qui ne rétrécissent jamais.

## 5. Fidélité `mx-sim` et trous d'observabilité `mx-metrics`

- **Angles morts de `mx-transport-sim` / `mx-sim`** :
  - 0 o d'en-tête L2/PHY/UDP/AEAD/Zenoh et 0 ms de préambule radio (sous-estime ×1,5–4 les petites
    trames de contrôle) ;
  - 0 ms de temps CPU (`verify_strict` coûte ~35–55 ms sur Cortex-M4F 64 MHz) ;
  - Liens full-duplex indépendants (76,8 kbit/s dans S2 garde contre 9,6 kbit/s half-duplex partagé
    → masque 4–8× la contention radio ; canal à l'alternat déjà au plan T6b) ;
  - Pas de réordonnancement/gigue, perte indépendante de la taille, pas d'événement `Reboot`.
- **Métriques absentes de `mx-metrics`** : `bytes_rx` / `frames_rx` (amplification L-27 invisible),
  doublons (`AlreadyPresent`), profondeur de file / blocages crédit, taille active de
  `StaticPolicy::ops` (L-30), `ClockFault` / `Equivocation` / cache misses `Merged`, et octets de
  réémission de garde (actuellement fondus dans `Category::State`). De plus, `split_frame`
  re-décode en CBOR chaque trame émise (`metrics.rs:102`) et `Energy::verify_strict` ne compte que
  `1` même sur multi-essais compressés.
