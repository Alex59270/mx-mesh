# Plan

## 1. Découpage par tranches

Chaque tranche se termine par : tests verts, `sh scripts/ci.sh` propre (formatage,
clippy `-D warnings`, tests, documentation, `xtask check-deps`), un commit, un résumé en 5
lignes (fait / reste / chiffres mesurés / risques / décision à valider, D-070), puis un arrêt pour
validation. « Reste » = ce que la tranche n'a pas fait de son PRD, et ce qui en découle.

Revue d'architecture toutes les 3 tranches **réalisées**, pas en numéros (D-052, D-133) :
1ʳᵉ revue faite après la tranche 3 (D-129 à D-136), puis après la tranche 6, puis après le
palier MVP (`T7a`/`T8`/`T9a`), puis après la tranche 13 (une tranche plus tard si la tranche 10
a lieu). Chaque revue rend la liste des menaces à jour (D-064).

**Les quatre chiffres qui comptent** (D-060, D-132), repris en tête de `docs/RESULTATS.md` :

1. surcoût en octets par opération (tranches 1 et 2) ;
2. octets et allers-retours de rattrapage, par plages contre `NaiveHeads` (tranche 6,
   D-056) ;
3. délai `Flash` p50/p99 sous charge sur liens hétérogènes (tranche 11, D-053) ;
4. pertes et reconvergence après 10 min de coupure, fédération HYDRIS seule contre HYDRIS
   avec mx (tranche 14 optionnelle, D-061, D-132).

À partir de la tranche 3, le moteur `mx-engine` existe et chaque tranche l'enrichit : une
tranche se teste donc de bout en bout, de l'écriture locale à la publication, dans un seul
processus (P-1).

| # | Tranche | Livrable | Mesures |
|---|---|---|---|
| 0 | Fondations | ce plan, `ARCHITECTURE.md`, `INTEGRATION.md`, `DECISIONS.md` ; workspace de 18 crates vides ; ports documentés (`mx-ports`) ; types déclarés ; CI locale | aucune |
| 1 | Modèle, codec, crypto et registre (D-034) | `mx-core` (types, validation des noms, HLC avec `UnixMillis`, forme canonique de l'opération, de l'enveloppe et des valeurs génériques) ; `mx-ports` figé, sans `Codec` ; `mx-crypto` (`OpId`, signature unitaire, vérification stricte et groupée, arbre de Merkle RFC 9162, lot entier et lot avec preuve, rejet des clés faibles) ; `mx-registry` (enrôlement, révocation, horizon, requête d'autorisation) ; vecteurs de référence ; proptest (aller-retour, rejet du non-canonique, indépendance à l'ordre d'insertion, monotonie HLC, preuves, convergence du registre) ; test de règle de dépendance | surcoût par opération selon D-033 (deux opérations de référence ; contenus de 32, 64 et 256 o ; trois formes de signature ; N = 1, 10, 50 ; tient ou non : enveloppe ≤ 196 o, D-047) ; µs/op en signature et vérification (unitaire, groupée, lot) |
| 2 | Leviers de surcoût (D-034) | à partir des chiffres de la tranche 1 : passage à SHA-256 (D-087) ; forme compressée sur le fil (D-081) avec empreinte d'auteur de 4 o (D-085), préfixe de parent de 16 o (D-084), identifiant court de nom de 8 o et `NameDictionary` (D-086, D-092, D-093, D-103), `MAX_PARENTS = 3` (D-091), sans auteur mis en facteur dans un lot (D-094) ; empreinte de clé `KeyFingerprint` sur 64 bits dans le registre (D-098) ; borne de 16 essais de résolution et parents internes en lot compressé (D-102, D-104) ; spécification normative `docs/FORMAT.md` (D-095) ; essai jetable de mesure de l'en-tête Zenoh (D-048) ; étude HLC sur les faux rejets (D-090) ; puis **gel du format v1** | surcoût par opération avant et après les leviers contre la cible D-080 (`obs` 64 o et `state` à 2 parents de 32 o ≤ 196 o) ; octets d'en-tête Zenoh par message et trame de lien nécessaire (D-048) ; faux rejets HLC (D-090) |
| 3 | Journal | `mx-dag`, `mx-store-mem`, `mx-engine` minimal : écriture locale → signature → insertion → têtes ; réception → vérification → contrôle du registre → insertion ou attente des parents ; événements du moteur et action `Send` avec identifiant de lien (D-051) ; couche trame (enveloppe, demande de parents, D-115) ; `mx-sim` et `mx-transport-sim` minimaux (D-120) | ops/s d'insertion vérification comprise, unitaire et groupée (D-060) |
| 4 | CRDT | `mx-crdt` (architecture hybride : *Pure Op-Based* sur DAG + état matérialisé borné en RAM ; LWW pour `obs` ; OR-map à valeurs LWW/OR-set, OR-set, registre LWW à valeur opaque, D-061 ; compteurs reportés, D-060), branché dans le moteur ; ajout gagnant (D-139) ; recalcul immédiat en excluant un auteur révoqué au-delà de son horizon, `obs` retirée sans repli, aucun relais d'écriture révoquée (D-028, D-138) ; règle HLC : aucun plafond de dérive sur `state`/`_mx`, fenêtre `obs` de 10 min, plafond de tirage de 5 s et compteur d'anomalie (L-4, D-137) ; index incrémental des têtes dans `mx-store-mem` (D-140) ; `#211` : 8 relances par défaut, attente exponentielle avec aléa, par classe (D-141) ; classe 0 : cache d'état borné à éviction, `max_verifs_per_tick`, `MAX_RESOLUTION_TRIES` et `unverified` configurables (D-142) ; proptest : commutativité, associativité, idempotence, convergence par permutation causale, révocation filtrée a priori (D-140) | taille d'un delta comparée à l'état complet, 1 000 entités (D-060) ; courbe de croissance de l'état et du journal, 30 graines, livraison complète par injection dans `mx-sim` (D-140) ; profil classe 0 mesuré sur l'hôte (D-131, D-142) |
| 5 | Classe 0 tenable, priorités et garde (D-161) | étalement du recalcul de révocation sur plusieurs `Tick`, en premier : budget en entités par `Tick`, priorité à la demande (`#275`, D-160, D-162) ; mesure sur microcontrôleur réel (`#283`, D-158) ; `mx-sched` (priorité stricte, réserve `Routine`, D-013 ; trames composites sans lot ; demandes de parents : budget par pair L-13, héritage de priorité, bascule de voisin ; `_mx` d'abord au `LinkUp` et trame `NameHint` ; pas de *duty-cycle*, D-152, D-163), `mx-custody` (`StaticPolicy`, gardiens déclarés hors auteur ; accusé de garde à préfixes de 16 o et HLC signé ; état « sécurisé » et actions `Secured`/`Unsecured` ; réémission par l'auteur, D-054, D-159, D-164), branchés dans le moteur ; mode feuille `leaf` + `max_verifs_per_tick` (D-131) | délai `Flash` sous saturation `Routine`, à la couture `Scheduler` ; octets économisés par la fusion des `obs` ; pire `Tick` de recalcul et pic de tas indépendants du nombre d'entités ; octets d'accusé par opération sécurisée, `k = 2` ; grandeurs de #241 sur carte Cortex-M4F ; durée maximale d'attente d'une entité après révocation (D-161, D-162) |
| 5b | Accès et administration (D-161, D-174 à D-177) | port `AccessPolicy` écriture seule (`can_write`, `AllowAll`, `StaticAccessPolicy`) + règles par préfixe relatif dans `_mx` *fail-closed* avec retrait à horizon et recalcul étalé (Q-1, D-174) ; seuil admin asymétrique `#90` (`k_admin`, règle sans circularité, verrous `Δ = 24 h` et `R_max = 3/h` par tranches fixes sur clés et ACL, trame `05` étendue, D-135, D-175) ; `expires_at` optionnel dans les enrôlements `_mx` (D-153, D-176) ; preuve auto-portante `EquivocationProof` via `entity_ops`, `Action::Equivocation` dédoublonnée et plafond de têtes `max_heads_per_author` (8/16, `#89`, L-21, D-177) | tailles filaires forme 3 des ops `_mx` (`expires_at`, octroi/retrait ACL vs 196 o) et taille CBOR d'`EquivocationProof` ; latence p50/p99 `is_authorized`/`can_write` (100 et 1 000 règles) + `M_recalc` classe 0 après retrait ACL et révocation d'admin au seuil `k_admin` ; scénario `mx-sim` 30 graines avec pertes (D-177) |
| 6a | Réconciliation, budget par lien et simulateur socle (D-179 à D-182) | porte D-166 franchie (3/3 entretiens civils) ; correctifs perf préalables (`stored_registry_operations`, cache `fingerprint()`, chemin rapide `within_solo_quota`) ; extension `mx-ports` D-051 (`sync_keys_by_priority`, `sync_digest`, `max_local_hlc`, `Outgoing::Sync`, surchargés dans `MemStore`) ; `mx-sync` (réconciliation par plages applicatives trame `06`, `Flash` puis `Immediate`/`Routine`, `_mx` reste sur trame `05`, ligne de base `NaiveHeads`, D-056, D-066, D-181) ; budget par lien (`LinkId → FrameBudget`), encodage asymétrique (nom complet par défaut sur gros liens) et émission `NameHint` (`#312`, D-180) ; garde-fou d'horloge locale diagnostic + holdover (`Action::ClockFault`, `max_local_hlc`, D-151, D-182) ; `mx-transport-sim` / `mx-sim` socle (sérialisation/débit, file bornée `Dropped` vs `Lost`, Gilbert-Elliott piloté par le temps, fenêtres, horloges par nœud, `S1`/`S2`, test 3 nœuds, D-055, D-182) ; `mx-metrics` + proxy énergétique 4 compteurs (D-057, D-152) | chiffre clé n° 2 : octets et RTT total, par plages contre `NaiveHeads` (10k / 100k / 1M × 0,1 / 1 / 10 % sur `Reconciler` pur synthétique, et 10k sous perte dans `mx-sim`, D-056, D-181) ; proxy énergétique 4 compteurs (D-152) |
| 6b | Tranche resserrée : débit borné, réglages de réconciliation et mesures (D-179, D-180, D-201 à D-205) | **correctifs d'abord** : travail borné par unité de temps et fin des réveils à vide (L-27, D-202) ; découpage, listes et étendue de `mx-sync` (`#404`, D-203) ; accusés de garde regroupés, attente et échéances de garde plus robustes (D-204) ; `mx-sim` : sondes de convergence (`#461`), canal radio partagé à l'alternat, profils Meshtastic ShortFast et LongFast (D-205) ; **puis campagnes** : scénarios `S3`/`S4` (30 graines, D-151), perte définitive d'un nœud terrain (D-054), scénarios de la revue externe, un contre deux initiateurs (D-203), vague 1 taille/cargaison à partir de 200 o (D-201) ; verdict du critère FEC (D-067) ; décision `D-NNN` finale sur les paliers avant T9a ; note sur le coût de l'attaque L-26 ; **reportés hors du chemin critique** : lots forme `4`, Rateless IBLT, vague 2 ; console `#144` Phase 1 menée à part (D-136) ; après la tranche, prototype Meshtastic USB hors dépôt (D-205) ; mesure du MTU LoRa réel avant tout essai sur ce lien (D-180) ; [fiche audit T6b](recherche/audit-bottlenecks-2026-12-26/t6b-sync-garde-sim.md) | vague 1 + Pareto par profil (`budget_mx_utile`, D-180) ; coût de révocation D-028 (`T_recalc` hôte et classe 0 simulée, taille `_mx`) ; `t_converge` (p50/p99), `eta_wire`, débit utile et convergence à 5, 10, 20, 30 et 50 % de perte (D-151) ; part des réémissions et coût de la garde selon `k = 1, 2, 3` ; temps d'antenne et quota sur profils Meshtastic |
| 7a | Stockage persistant sous Linux et reprise après un redémarrage (Palier 1 MVP) | `mx-store-redb` (D-071) : journal sur disque, index en mémoire rechargé au démarrage (D-214), signatures `_mx` revérifiées (D-217) ; état republié à l'hôte (D-215) ; registre rebâti ou refus de démarrer (D-218, D-219) ; `state` et `_mx` durables avant tout envoi, `obs` au plus tard à 30 s (D-225) ; journal abîmé et remise à zéro sur ordre (D-216, D-222) ; arrêt si l'écriture échoue (D-220) ; taille du journal dans les métriques (D-221) ; journal non borné en attendant la purge (L-35). **Reportés après le MVP** : quotas, purge et horizon de purge (D-221, L-5), persistance de la garde et `#437` (D-223), Flash classe 0 `#342` avant `#283` (D-224) ; Conflict Inbox (D-153, D-242) ; (`ScoredPolicy` reportée en T11, D-133) ; [dossier de cadrage](recherche/cadrage-t7a/README.md), [fiche audit T7a](recherche/audit-bottlenecks-2026-12-26/t7a-store-redb-purge.md), [veille plateformes](recherche/veille-plateformes-ia-2026-12-28.md) | débit d'écriture, octets écrits par opération, durée de réouverture, reprise après coupure |
| 8 | Transports réels & chiffrement de lien (Palier 1 MVP) | `mx-transport-udp` synchrone sans `tokio`, une socket par lien, `LinkReady` au débit déclaré, exemple de deux vrais nœuds (D-196) ; puis, en parallèle, décorateur `mx-crypto-link` 3 modes opt-out (`Noise_XX` / `AEAD-PSK` 0-RTT / `External`, D-134 ; livrés par étapes, aucun mode par défaut avant les essais de `noise` sur radio et sur petite carte (D-240, D-256) ; sessions, révocation, nonces et rotation PSK, D-197) et `mx-transport-zenoh` (UDP par défaut, TCP et QUIC testés, une session par lien, congestion `drop`, priorité unique, trames déjà chiffrées, D-058, D-199) ; budget mx utile calculé à l'ouverture, refus sous 200 o (D-198) ; job CI Zenoh séparé (D-199) ; `turmoil` écarté (D-196) ; [fiche audit T8](recherche/audit-bottlenecks-2026-12-26/t8-transports-crypto-link.md), [veille plateformes](recherche/veille-plateformes-ia-2026-12-28.md) | latence et surcoût réels sur boucle locale, en-tête mesuré par protocole, Flash de `mx-crypto-link` sur Cortex-M4F |
| 9a | Façade, vitrine CoT et démo Docker (Palier 1 MVP) | bloquée par `#521` (D-246) ; `matrix` (`NodeConfig` TOML, `NodeBuilder`, `Node`, D-068 ; export JSON des métriques, D-057), `mx-adapter-cot` (XML seulement, D-063, D-125, D-242 ; [PRD #179](https://github.com/Alex59270/mx-mesh/issues/179) ; jeu comparatif CoT sous licence compatible Apache 2.0, D-151), **démo Docker réduite** : 5 nœuds sous Linux, coupures par script, comparaison de CoT sans état et de CoT avec mx après une coupure (D-144, D-242) ; gel immuable `format-v1.0` (D-130) posé en dernier, après les mesures de `#494` et `#478` et la décision sur L-26, puis contrôle des vecteurs contre ce tag en CI (D-147, D-242) ; le tag ne fige pas les trames, et l'annonce des versions de trames comprises est à concevoir avant le code (D-275, #611) ; **ajouts au MVP** (D-273) : liste à la fin de ce §1 ; **reportés après le MVP** (D-242) : liste à la fin de ce §1 ; `mx-adapter-hydris` en `T9b` optionnelle (D-132) ; [fiche audit T9a / gel v1.0](recherche/audit-bottlenecks-2026-12-26/t9a-gel-format-v1-et-t11.md), [veille plateformes](recherche/veille-plateformes-ia-2026-12-28.md) | scénario de démonstration civil (secours ATAK/CoT) |
| 11 | Liens et garde dynamique (Palier 2) | `mx-link` (supervision des liens : signes de vie adaptatifs, phi accrual, pertes, RTT, débit estimé, ETX, sondes indirectes, classification), choix du lien par classe dans `mx-sched`, contre-pression sur débit estimé (la contre-pression minimale par crédit d'octets en vol `Event::LinkReady` étant déjà en place depuis D-193, pré-T6b) ; état des liens publié en `obs` (D-053) ; `ScoredPolicy` intégrant `PowerClass` via config locale et `obs` signée anti-R-14 (D-054, D-133, D-152) ; [fiche audit T11](recherche/audit-bottlenecks-2026-12-26/t9a-gel-format-v1-et-t11.md) | temps de détection d'une coupure ; chiffre clé n° 3 : délai `Flash` p50/p99 sous charge sur 5 nœuds à liens hétérogènes |
| 10 | FEC, conditionnelle (Palier 2) | `mx-fec`, décorateur RaptorQ ou RLNC glissant de `Transport` ; redondance selon la perte mesurée par `mx-link` (D-067) ; [veille plateformes](recherche/veille-plateformes-ia-2026-12-28.md) | débit utile, délai et octets pour converger avec et sans FEC, à 5, 10, 20, 30 et 50 % de perte |
| 13 | Banc réel complet (Palier 2) | `bench/` (Docker Compose de 5 nœuds, profils `tc netem`, scripts), nœud de banc qui rejoue les scénarios de `mx-sim` (D-059) | écarts entre `mx-sim` et le banc, expliqués |
| 14 | Mesure HYDRIS, optionnelle (Palier 2) | `mx-adapter-hydris` (`T9b`) + 2 puis 3 instances HYDRIS sur le banc réel, coupure de 10 min, fédération seule contre mx (D-061, D-132) | chiffre clé n° 4 |
| 15 | Finition et E2E v2 (Palier 2) | synthèse de `docs/RESULTATS.md`, revue de sécurité (`docs/SECURITE.md`), chiffrement E2E de groupe v2 (DCGKA / BeeKEM, D-108), `INTEGRATION.md` validé par un essai, exemples dans `crates/matrix/examples/`, rustdoc complète (D-064) | aucune |

Les numéros de tranche ne changent pas (D-034) : la tranche 1 absorbe l'ancienne tranche
« Crypto » et le cœur du registre ; la tranche 2 devient celle des leviers de surcoût. Les
tranches 11, 13, 14 et 15 viennent du brief v2 (D-052) ; le numéro 12 reste inutilisé, son
contenu (garde par réplication) est entré dans la tranche 7. Les numéros ne disent donc
pas l'ordre d'exécution.

Dépendances et ordre d'exécution (D-052, amendé par D-133) :
- **Palier 1 — MVP déployable** :
  `1 → 2 → 3 → (refactors pré-T4, D-129) → 4 → 5 → 5b → 6a → (6b ∥ 7a ∥ 8 ∥ 9a)` (5b, D-161 ;
  6a/6b, D-179 ; tranches en parallèle, D-243) ;
- **Palier 2 — Avancé & recherche** :
  `11 → [10 conditionnelle, D-067] → 13 → [9b / 14 HYDRIS optionnelle, D-132] → 15`.

Ajoutés au MVP, palier 1 (D-273) :
- entrée et sortie en texte JSON dans `mx-node` (#714) ;
- une clé par machine, créée sur elle, lien coupé à l'exclusion, deux clés d'administration dès le
  départ (#473, #672, #676) ;
- relais immédiat de la dernière position sur IP (#573) ;
- réception sûre du registre en classe 0 (#704), moteur sans les tris de `core` (#715), recherche de
  défauts au hasard (#716), position binaire de l'exemple (#670), avis avant qu'un nœud soit plein
  (#583) ;
- `mx-node` prêt à télécharger, sans compiler (#718) ;
- en dernier, et sortis d'abord si le délai devient trop long : `MemStore` allégé (#583),
  rattrapage en petites trames (#489), trames de contrôle doublées sur un lien très mauvais (#492).

Sortis de la tranche 9a et reportés après le MVP (D-242), sans tranche fixée :
- TAK Protobuf dans `mx-adapter-cot` (D-063, D-125) ; d'ici là, l'adaptateur ne parle que le XML ;
- Conflict Inbox, ou registre multi-valué (D-153) ;
- suite de la console `#144`, phase 2 et pilotage de la démo compris (D-136) ;
- proxy chaos UDP pour Windows/WSL2 (D-136, R-15) ;
- export Prometheus des métriques (D-057).

Passent aussi après le MVP (D-273) : l'effacement signé (#583) et la reprise des révocations d'un
journal abîmé (#595).

## 2. Propositions de la tranche 0, toutes acceptées

| # | Proposition | Pourquoi | Touche |
|---|---|---|---|
| P-1 | **Nouveau crate `mx-engine`** : la machine à états du nœud, sans entrées-sorties, générique sur les ports. `matrix` et `mx-sim` le pilotent tous deux. **Acceptée (D-065).** | Sans lui, l'assemblage d'un nœud est écrit deux fois (`mx-sim` puis `matrix`) : c'est le risque de doublon noté par D-016. Il rend aussi chaque tranche testable de bout en bout dès la tranche 3. | ARCHITECTURE §4, D-016 (`mx-sim` dépend de `mx-engine`) |
| P-2 | **Réconciliation par plages écrite par nous**, pas la crate `negentropy`. `negentropy` reste en dépendance de test, comme oracle. **Acceptée (D-066).** | `negentropy` 0.5.3 refuse toute limite de trame inférieure à 4096 octets (`FrameSizeLimitTooSmall`). Nos trames font 200 octets (budget de trame, D-046) : un message serait découpé en 20 morceaux et la perte d'un seul le ferait perdre en entier. | `mx-sync`, tranche 6 |
| P-3 | **FEC en décorateur de `Transport`** (`mx-fec`), sans nouveau port, et **conditionnelle** : tranche 10 seulement si, dans `mx-sim` à 30 % de perte, les réémissions dépassent 50 % des octets utiles, ou si la convergence à 50 % n'est pas atteinte. **Acceptée (D-067)**, seuils compris, avec deux ajouts : critère évalué sur la grille 5 à 50 % ; redondance selon la perte mesurée par `mx-link`, donc tranche 10 après 11. | La FEC ajoute du CPU et des octets à chaque trame ; elle ne se justifie que par une mesure. Un décorateur s'applique à n'importe quel transport. | `mx-fec`, tranche 10 |
| P-4 | **Arbre de Merkle écrit par nous** dans `mx-crypto`, pas `rs_merkle`. **Acceptée (D-020)**, étendue aux preuves d'inclusion (environ 100 lignes). | On garde la main sur la séparation de domaine (feuille/nœud, BLAKE3 `derive_key` — remplacé par SHA-256, D-087 <!-- historique: D-087 -->) et sur la règle du nœud impair, qui font partie du format. | `mx-crypto`, tranche 1 |
| P-5 | **`ed25519-dalek` 3.x** au lieu de 2.x. **Acceptée (D-030).** | La 3.0.0 est publiée ; partir sur la 2.x imposerait une migration. | D-012, tranche 1 |
| P-6 | **Ports affinés** par rapport à l'esquisse de l'ARCHITECTURE (détail au §4.2 de celle-ci), sans le port `Codec`. **Acceptée (D-031).** | Cohérence sans entrées-sorties (temps passé en paramètre), budgets d'octets explicites, invariant « rien n'est stocké sans vérification » porté par le type `VerifiedOp`. | `mx-ports`, figé à la tranche 1 |
| P-7 | **Configuration TOML et `NodeBuilder` dans `matrix`** ; `serde` et `toml` y sont admis pour la configuration seulement. **Acceptée (D-068).** | Point d'entrée unique pour un intégrateur (voir `INTEGRATION.md`). Étend la règle de D-016 : `serde` sert à lire la configuration et les scénarios, jamais au format sur le fil. | `matrix`, tranche 9 |
| P-8 | **`rust-version` = 1.90** dans le workspace ; édition 2021 conservée. **Acceptée (D-032).** | `redb` 5 exige 1.90 et `ed25519-dalek` 3 exige 1.85. Passer à l'édition 2024 est possible (stable depuis 1.85) : à décider. | `Cargo.toml` |

## 3. Choix de crates

Versions vérifiées le 2026-11-25 sur crates.io et dans leurs sources.

| Besoin | Choix | Écarté | Crate qui l'utilise | Tranche |
|---|---|---|---|---|
| Encodage canonique | encodeur maison sur `minicbor` 2.3 (D-004, D-021) | `ciborium` 0.2.2 | `mx-core` | 1 |
| Hachage | `sha2` 0.11 (`default-features = false`, SHA-256, D-087) | `blake3` 1.8 (utilisé en tranche 1, écarté pour la voie FIPS <!-- historique: D-087 -->), SHA3-256 | `mx-crypto` | 1, 2 |
| Signature | `ed25519-dalek` 3.0, fonctionnalités `fast` et `zeroize` (D-035, D-079, D-083) | `ring`, `ed25519-zebra` 5.0 (écarté pour v1, D-083) | `mx-crypto` | 1 |
| Arbre de Merkle | maison, avec preuves (D-020) | `rs_merkle` 1.5 | `mx-crypto` | 1 |
| Stockage persistant | `redb` 5.0 | `sled`, `fjall`, `rocksdb`, SQLite | `mx-store-redb` | 7 |
| Transport | UDP minimal (`mx-transport-udp`, D-133) + `zenoh` 1.10 (`tokio`, D-058) + décorateur `mx-crypto-link` (D-134) | `libp2p` | `mx-transport-udp`, `mx-crypto-link`, `mx-transport-zenoh` | 8 |
| Réconciliation | maison, par plages (P-2) | `negentropy` 0.5.3 (gardée comme oracle de test) | `mx-sync` | 6 |
| FEC | `raptorq` 2.0, conditionnelle (P-3) | Reed-Solomon (`reed-solomon-simd`), à comparer | `mx-fec` | 10 |
| Propriétés, mesures | `proptest` 1.12, `criterion` 0.8 | — | dev-dependencies | 1 |
| Configuration, scénarios | `serde` 1, `toml` 1.2 | — | `matrix`, `mx-sim` | 6, 9 |
| Aléa à graine | `rand_chacha` 0.10 | — | `mx-sim` | 6 |
| Erreurs | `thiserror` 2 | — | toutes | 1 |

### Encodage : encodeur canonique maison plutôt que `ciborium`

`ciborium` passe par `serde` : rien ne garantit l'ordre des clés d'une map ni la forme la
plus courte des entiers, et le décodeur accepte des entrées non canoniques (entiers trop
longs, longueurs indéfinies). Or deux nœuds doivent produire exactement les mêmes octets
pour une même opération, puisque `OpId` en est le haché (D-005). Nous écrivons donc
l'opération comme un tableau CBOR positionnel avec les primitives de `minicbor`, et nous
rejetons au décodage toute entrée qui ne se ré-encode pas à l'identique (D-004). Le format
est petit (8 champs), ce qui rend l'écriture à la main sûre et testable par vecteurs.

### Hachage : `sha2` (SHA-256)

Retenu en tranche 2 avant le gel du format (`sha2` 0.11, `default-features = false`, D-087) :
SHA-256 (FIPS 180-4) ouvre la voie FIPS/certification avec Ed25519 (FIPS 186-5) sans
nécessiter de changement de version ultérieur (R-9). La séparation de domaine repose sur la
construction `SHA-256(contexte ‖ données)` avec 8 contextes ASCII sans préfixe commun
(D-039, [FORMAT.md](FORMAT.md)). `blake3` (utilisé en tranche 1) est écarté faute de <!-- historique: D-087 -->
présence dans les référentiels FIPS.

### Signature : `ed25519-dalek` 3.x, vérification stricte

`verify_strict` rejette les clés et les points `R` d'ordre faible (anti-malléabilité).
`verify_batch` est plus rapide sur un lot mais **ne fait pas ces contrôles** (vérifié dans
le source de la 3.0.0) : un lot peut donc accepter une signature que `verify_strict`
refuserait (R-4) ; le contrôle des clés et des `R` d'ordre faible ne suffit pas, car un `R`
à composante de torsion passe aussi (D-079). La tranche 1 vérifie donc chaque signature avec
`verify_strict`, une à une ; les clés faibles restent refusées à l'enrôlement
(`VerifyingKey::is_weak`, D-024). `ed25519-zebra` (règles ZIP-215) est écarté pour v1 par
D-083 : `verify_strict` est confirmé, spécifié dans [FORMAT.md](FORMAT.md) et éprouvé par
les vecteurs 100 à 111 de l'errata RFC 8032. `ring` est écarté : du C et de l'assembleur à
compiler.

### Arbre de Merkle : écrit par nous

Structure de la RFC 9162 (§2.1) : un sous-arbre de n feuilles se coupe à la plus grande
puissance de 2 strictement inférieure à n, sans nœud dupliqué. Les preuves d'inclusion
(§2.1.3) sont écrites par nous, comme l'arbre : le lot avec preuve (D-018) en a besoin, et
`rs_merkle` ne fixerait pas nos contextes de domaine (sur SHA-256, D-087) ni la règle du
nœud impair, qui font partie du format (D-020, D-039). Environ 100 lignes dans `mx-crypto`,
testées par vecteurs de référence et proptest.

### Stockage : `redb`

Base clé-valeur embarquée en Rust pur, transactions ACID, un seul fichier, sans C à
compiler sous MSVC. `sled` est en bêta prolongée ; `rocksdb` et SQLite demandent une
chaîne C ; `fjall` (LSM en Rust pur) est l'alternative crédible si les écritures dominent.
`redb` est passé de 1.x à 5.x : la compatibilité du format de fichier entre versions
majeures est à vérifier à la tranche 7, avec la reprise après crash.

### Transport : `zenoh`

Imposé par le brief, et pertinent : publication et souscription sans nœud central (mode
pair), plusieurs liens (UDP, TCP, série), `zenoh-pico` pour les petites cibles. En
revanche, l'arbre de dépendances est lourd (dont `tokio`) : c'est pourquoi il reste dans un
adaptateur. La fiabilité est assurée par notre garde, pas par celle de Zenoh : on utilise
son mode « au mieux » pour ne pas empiler deux mécanismes de réémission (R-6). Le contrôle
de congestion est `drop` pour toutes les trames, une session Zenoh par lien, UDP par défaut
(D-058).

### Réconciliation : par plages, écrite par nous

La réconciliation d'ensembles par plages (Meyer, 2023) convient bien : l'ensemble est
trié, on compare les empreintes de plages et on subdivise celles qui diffèrent. Le coût en
octets est proportionnel à la différence, pas à la taille des ensembles. `negentropy` en
est l'implémentation de référence, avec des éléments `(u64, [u8; 32])` qui correspondent
exactement à notre `SyncKey` `(Hlc, OpId)`. Mais sa limite de trame minimale de 4096
octets ne convient pas à des trames de 200 octets (P-2). Nous écrivons donc notre version :
messages bornés par le budget d'une trame, taille d'empreinte réglable selon le lien, et
plages `Flash` réconciliées en premier. `negentropy` sert d'oracle dans les tests : sur les
mêmes ensembles, les deux implémentations doivent trouver la même différence.

### FEC : `raptorq`, si la mesure le demande

RaptorQ (RFC 6330) reconstruit un bloc de K symboles à partir de K + h symboles reçus,
avec une probabilité d'échec de 1/256^(h+1). Le surcoût fixe est de 4 octets par trame
(identifiant de symbole), plus 12 octets de paramètres par objet, qu'on peut fixer par
configuration. Le code est systématique : sans perte, les symboles source sont utilisables
dès leur arrivée, et un `Flash` n'attend pas la fin du bloc. Sur les petits blocs typiques
de nos liens (K de 10 à 50), un code Reed-Solomon (MDS : exactement K symboles suffisent)
est un concurrent sérieux : la tranche 10 mesure les deux.

## 4. Risques

| # | Risque | Effet | Parade | Tranche |
|---|---|---|---|---|
| R-1 | Surcoût fixe par opération en forme canonique : 142 o mesurés pour une `obs`, 179 o pour un `state` à 1 parent (tranche 1, `docs/RESULTATS.md`) | En forme canonique, une `obs` de 64 o (206 o) ou un `state` de 32 o (211 o) dépassent 196 o (D-047) | **Traité en tranche 2 (D-080 à D-104)** : forme compressée sur le fil (empreinte d'auteur 4 o, préfixe de parent 16 o, identifiant court de nom 8 o, `MAX_PARENTS = 3`) ; cible D-080 atteinte en régime établi (`docs/RESULTATS.md`, tranche 2), format v1 gelé (D-097). La forme canonique, signée et hachée, ne tient toujours pas | 1, 2 |
| R-2 | Une opération reçue dans un lot Merkle ne peut pas être relayée seule sans preuve d'inclusion | Le relais d'opérations isolées casse le gain du mode lot | **Résolu par D-018** : le récepteur d'un lot entier calcule et conserve la preuve de chaque opération, puis la relaie en forme lot avec preuve | 1 |
| R-3 | Nom du projet (D-001) | Conflit de marque si « Lattice » est repris | Préfixe neutre `mx-` ; renommage limité aux noms de paquets | — |
| R-4 | `verify_batch` n'applique pas les contrôles de `verify_strict` | Un groupe accepte une signature malléable | **Clos par D-079 et D-083** : vérification stricte une à une (`verify_strict`), `ed25519-zebra` écarté pour v1, règle normative dans `docs/FORMAT.md` et vecteurs 100 à 111 de l'errata RFC 8032 | 1, 2 |
| R-5 | Réconciliation maison (P-2) | Bugs de protocole subtils | Tests différentiels contre `negentropy`, proptest, scénarios `mx-sim` | 6 |
| R-6 | Surcoût et fiabilité propres à Zenoh | Octets d'en-tête en plus ; deux couches de réémission | Mode « au mieux », congestion `drop`, une session par lien (D-058) ; essai D-048 réalisé (`docs/RESULTATS.md`) : 10 à 65 o ajoutés par Zenoh, trame de lien nécessaire de 242 o dans le cas de référence (238 à 293 o selon le cas) ; mesure sur l'adaptateur réel en tranche 8 et refus de démarrer si une trame de `frame_bytes` est fragmentée (D-046) | 2, 8 |
| R-7 | Horloge d'un nœud très en avance (et faux rejets après partition longue, L-4) | Ses écritures gagnent tous les LWW, ou des nœuds honnêtes se rejettent après dérive | Plafond de dérive des seules `obs` (10 min) et plafond de tirage de l'horloge locale (5 s) avec compteur d'anomalie ; aucun plafond sur `state`/`_mx`, ordonnés par le DAG (D-137, d'après l'étude HLC de la tranche 2, D-090) | 1, 2, 4 |
| R-8 | Politique d'accès absente (Q-1) | Toute clé enrôlée écrit partout ; impossible d'exclure un nœud capturé | Exclusion : registre avec révocation et horizon (D-026 à D-029) en tranche 1, branché aux tranches 3 à 5 ; droits par préfixe : port `AccessPolicy` et ACL `_mx` *fail-closed* en tranche 5b (D-161, D-174) ; bloquant avant tout déploiement | 1, 5b |
| R-9 | Référentiel cryptographique imposé par l'intégrateur (FIPS, ANSSI) | BLAKE3 n'y figurait pas <!-- historique: D-087 --> | **Traité par D-087** : SHA-256 (FIPS 180-4) retenu avant le gel avec Ed25519 (FIPS 186-5) ; une autre primitive ultérieure passerait par le champ `version` | 1, 2 |
| R-10 | Croissance des CRDT `state` (OR-Set : marqueurs de suppression) | Le stockage grossit sans fin sur des partitions longues | Compaction seulement sous stabilité causale, qui peut ne jamais arriver si un nœud est perdu : croissance mesurée en tranche 4 (D-140), règle de nœud mort et horizon de purge après le MVP (D-221) | 4, après MVP |
| R-11 | `Store` synchrone sur un disque lent (D-002) | Le pas du moteur bloque | Mesure en tranche 7 ; sinon tampon côté adaptateur | 7 |
| R-12 | Hypothèses HYDRIS non confirmées (Q-2b) | `mx-adapter-hydris` repose sur du code non documenté | **Clos par D-132** (audit `projectqai/hydris@cf304aa`) : verrou `engine/world.go:728-731` confirmé, `mx-adapter-cot` prioritaire en T9a, HYDRIS passe en adaptateur optionnel `T9b`/`T14` | 9b, 14 |
| R-13 | Dépendances lourdes (Zenoh, `tokio`) | Temps de compilation, surface d'attaque | Confinées aux adaptateurs, derrière des fonctionnalités Cargo de `matrix` | 8, 9 |
| R-14 | Signes de vie et sondes indirectes non authentifiés (D-053) | Un nœud hostile masque la perte d'un voisin ou fausse le choix du lien | Accepté en v1 ; inscrit dans la liste des menaces (D-064) ; signer coûterait 64 o par signe de vie | 11, 15 |
| R-15 | `tc netem` indisponible sous Docker Desktop / WSL2 (D-059) | Le banc réel ne tourne pas sur le poste de développement | **Parade actée (D-136), reportée (D-242)** : la démo de T9a tourne sous Linux seulement, coupures par script ; le proxy chaos UDP *userspace* de repli pour Windows/WSL2 vient après le MVP ; `tc netem` sur Linux/CI en T13 | 9a, 13, après MVP |

## 5. CI locale

`sh scripts/ci.sh` (ou `powershell -File scripts/ci.ps1` sous Windows) enchaîne :

1. `cargo fmt --all --check`, et de même pour `fuzz/`
2. `cargo clippy --workspace --exclude mx-transport-zenoh --all-targets --all-features`,
   avec `-- -D warnings`
3. `cargo check --no-default-features` des crates `no_std` du cœur
4. `tools/mesure-alloc` : `check` et `test`
5. `tools/mx-console` : `fmt`, `clippy` et `test` (les tests de la page demandent un Chrome ou un
   Edge sans fenêtre)
6. `cargo check` des cibles de `fuzz/`
7. les tests du workspace, sans `mx-transport-zenoh` (`cargo nextest run` puis les tests de
   documentation si nextest est installé, sinon `cargo test`)
8. `cargo run -p xtask --` : `check-deps`, `check-core-lints`, `check-hygiene`, `check-docs`
9. `cargo doc --workspace --exclude mx-transport-zenoh --no-deps --all-features`,
   avec `RUSTDOCFLAGS="-D warnings"`
10. `cargo run -p xtask -- stamp-ci`

`.github/workflows/ci.yml` appelle le même script : une seule définition de la CI. Le
workspace refuse les dépendances déclarées et inutilisées (`cargo::unused_dependencies =
"deny"`) : un crate ne déclare une dépendance que lorsqu'il s'en sert. La version de `rustc` est
fixée dans `rust-toolchain.toml`. Le job `mesure-taille-classe0` mesure la Flash du moteur en
classe 0 (`sh scripts/mesure-taille-classe0.sh`) ; un dépassement du plafond avertit sans faire
échouer la CI.

Sur une pull request, `check` tourne sous Linux. Il tourne aussi sous Windows, comme sur `main`,
quand elle touche le stockage, les fichiers ou le réseau, ou ce qui les compile et les vérifie ;
sur une pull request seulement, `zenoh-check` a la même jambe. La liste est dans
`scripts/ci-scope.sh`.

`mx-transport-zenoh` n'est pas compilé par ces étapes (D-199, R-13). Pour le vérifier
en local : `sh scripts/ci-zenoh.sh` (clippy, tests et documentation de ce seul crate). En CI, le
job `zenoh-check`, avec son propre cache, lance ce script sur `main` et sur les pull requests qui
touchent ce crate, `mx-transport-udp`, `mx-ports`, `mx-core`, le `Cargo.toml` racine, `Cargo.lock`,
`clippy.toml` ou la CI (`scripts/ci-scope.sh`). Sur `main` seulement, `zenoh-check-windows` compile
et teste en plus le crate sous Windows.
