# Dossier complet de réflexion post-T3 — Cap, contraintes, sécurité, marché et technologies émergentes (`mx`)

> **Date** : 2026-12-14 (fin de tranche 3, avant la 1ʳᵉ revue d'architecture).
> **Portée** : **document de cadrage et de challenge — ne décide rien seul** (seules les décisions `D-NNN` dans [`docs/DECISIONS.md`](../DECISIONS.md) font foi).
> **Consigne pour les agents (`/improve-codebase-architecture`, `/grill-with-docs` tranches 4, 5, 6+)** : lire ce document en complément de [`docs/LIMITES.md`](../LIMITES.md). **Re-challenger chaque point pertinent avec l'utilisateur** en questions cliquables (`AskUserQuestion`, réponse recommandée en premier), ne jamais trancher seul, puis reporter les décisions validées en `D-NNN` dans `docs/DECISIONS.md` (et mettre à jour `docs/PLAN.md`, `docs/LIMITES.md`, `docs/SECURITE.md` et la checklist §8 ci-dessous).

---

## 1. Vision, Proposition de valeur, Sécurité et Marché *(Étape 1 — validée en session préparatoire)*

### 1.1 Ambition retenue : « Qui peut le plus peut le moins »
- **Cap directeur** : pousser les contraintes des **réseaux extrêmement dégradés** (coupés, intermittents, très bas débit, sans serveur, sans GPS/NTP fiable, appareils potentiellement volés) pour identifier les leviers techniques qui profitent ensuite à de nombreux secteurs et rendent les cas simples très confortables.
- **Nature du projet** : **prototype de recherche ouvert au déploiement**, conçu comme une **brique universelle autour du mesh dégradé**, sans s'enfermer dans un seul cas d'usage ni dans un seul hôte (HYDRIS est un adaptateur parmi d'autres, pas l'unique raison d'être).
- **Reformulation de la proposition de valeur** :
  > **`mx` est une brique Rust open-source (Apache 2.0), sans entrées-sorties et testable par simulation déterministe, qui synchronise de façon authentifiée, priorisée et convergente des données entre nœuds mobiles sur réseaux maillés intermittents et très bas débit (sécurité civile/secours hors couverture, robotique d'inspection longue endurance, maritime/expédition, systèmes terrain, IoT isolé). Elle combine dans une même brique légère : authenticité par opération + révocation hors-ligne à horizon, chiffrement de lien activé par défaut (désactivable si le lien chiffre déjà), convergence CRDT sans conflit, priorité stricte `Flash` avec héritage, garde *k*-gardiens et rattrapage par plages — indépendamment du transport (radio brute, série, UDP, Zenoh, DTN) et de l'application hôte (CoT/TAK, MAVLink, JSON/MQTT, HYDRIS).**
- **Action documentaire identifiée** : remplacer l'exemple peu cohérent « flottes de drones de spectacle » (D-124, dans `docs/ARCHITECTURE.md` §1 et `UNDERSTANDING.md`) par des cas civils qui justifient réellement coupures multi-jours, 1 kbit/s et capture de nœud (secours/sécurité civile, inspection longue endurance, maritime, zones sinistrées).

### 1.2 Les 5 propriétés fondamentales (explication, levier et statut proposé)

| # | Propriété | Explication claire & levier technique | Angle de challenge | Orientation retenue |
|---|---|---|---|---|
| **①** | **Cœur sans-IO + simulation déterministe** (`mx-engine`, `mx-sim`) | Le cerveau est isolé sans carte réseau, disque ni horloge : il reçoit des événements et renvoie des actions. Permet de rejouer exactement 50 nœuds, des coupures et des attaques par graine, et d'embarquer le même cœur partout (serveur, mobile, drone, WASM, embarqué). | Exige des ports (`mx-ports`) bien indexés pour ne pas créer de bottlenecks (cf. §2C). | **Strict — Non-négociable** |
| **②** | **Authenticité par opération + révocation hors-ligne à horizon** (`mx-crypto`, `mx-registry`) | Chaque donnée est signée individuellement en **Ed25519 (`verify_strict`, FIPS 186-5) + SHA-256 (FIPS 180-4)** : confiance zéro sur les relais/mules. En cas de vol d'appareil, une révocation datée (« horizon ») invalide tout ce qui est postérieur, même rétroactivement. | Coût incompressible de **64 o** par signature (+2 o CBOR) ; dépendance à l'HLC pour l'horizon (traitée en §2B). | **Strict — Non-négociable** *(renforcé par chiffrement de lien par défaut)* |
| **③** | **Séparation `obs`/`state` + DAG causal + CRDT** (`mx-dag`, `mx-crdt`) | `obs` (GPS, capteurs) = seule la dernière valeur compte (écrasable/fusionnable, perte tolérée) ; `state` (alertes, cartes, inventaire) = jamais perdu, historique causal par entité (DAG) + fusion sans conflit (CRDT) après coupure. | Croissance locale des métadonnées/tombstones (L-5) et recalcul après révocation (D-028). | **Strict — Non-négociable** |
| **④** | **Priorités strictes (`Flash > Immediate > Routine`) + héritage + garde *k*-gardiens** (`mx-sched`, `mx-custody`) | Une alerte `Flash` passe toujours devant la routine (et promeut ses parents manquants). *k* gardiens confirment par accusé signé qu'ils conservent un `state` pour qu'il survive à la destruction/panne de son auteur. | Coût en octets des accusés de garde (à mesurer selon *k*=1,2,3 en T6) ; complexité de `ScoredPolicy` (T7/T11). | **Strict — Non-négociable** *(+ garde-fous anti-DoS)* |
| **⑤** | **Budget 200 o + compression sur le fil** (`FORMAT v1`, `NameDictionary`) | Raccourcir auteur (4 o), nom (8 o) et parents (16 o) sur le fil pour qu'une opération courante passe d'un seul bloc dans 200 o (≤ 196 o d'enveloppe) sur liens bruités. | Coût de complexité élevé (dictionnaire, éviction, demandes de noms) ; ne doit **jamais** bloquer la sécurité (révocations `_mx`, chiffrement) ni les payloads métier. | **Assoupli intelligemment** : 200 o = **cible de compacité**, pas plafond dur bloquant (3 paliers de `frame_bytes`, cf. §3). |

### 1.3 Pourquoi la signature prend-elle 64 octets (66 o CBOR) sur 200 o ?
- **Raison mathématique** : pour 128 bits de sécurité en cryptographie asymétrique, une signature **Ed25519** (RFC 8032 / FIPS 186-5) se compose de deux éléments de 32 octets (`R` point de courbe + `s` scalaire) = **64 o incompressibles**.
- **Comparatif des alternatives** :
  - *MAC symétrique (HMAC / Poly1305)* : **16 o**, mais clé secrète partagée → **un seul appareil volé permet d'usurper tout le réseau** (inacceptable pour l'attribution et la révocation).
  - *BLS (agrégable)* : **48 o**, mais vérification 20–50× plus lente, non-FIPS, clé publique de 96 o.
  - *Post-quantique* : ML-DSA-44 = **2 420 o**, FN-DSA-512 = **666 o** (hors budget 200 o, L-6).
- **Conclusion** : **64 o est déjà proche du minimum mondial possible** en asymétrique standard/rapide. La seule façon d'amortir ce coût en asymétrique est le lot de *N* opérations (`64 / N` o, arbre de Merkle), exploitable aux paliers ≥ `1 000–1 200 o`.

### 1.4 Posture sécurité maximale & Chiffrement
La sécurité vise les 4 piliers ensemble : **authenticité/intégrité**, **confidentialité**, **résilience à la capture** et **disponibilité (anti-DoS)**.

#### Stratégie de chiffrement à deux niveaux
1. **Niveau 1 (v1) — Chiffrement par lien en décorateur de `Transport`** *(ex. Noise / AES-256-GCM ou XChaCha20-Poly1305)* :
   - **Orientation retenue : activé par défaut, désactivable explicitement (*secure by default, opt-out*)** dans `mx.toml` (ex. `link_encryption = "external"` / `none` tracé au démarrage) pour éviter tout **double chiffrement** coûteux quand la radio/VPN (MANET AES-256, WireGuard, TLS/QUIC) chiffre déjà.
   - **Attention au piège** : si seul le *contenu* (`payload`) est chiffré par l'application hôte mais que le *lien* est nu, les métadonnées `mx` (noms `/theatre/cell`, empreinte auteur, priorité `Flash`, cadence) restent lisibles → le chiffrement de lien `mx` garde toute son utilité anti-analyse de trafic (M-1).
   - *En bien* : zéro impact sur le cœur ni sur `FORMAT v1` ; bloque écoute passive et analyse de trafic externe ; coût CPU négligeable (quelques µs) ; composable sur tous les transports.
   - *En mauvais / compromis* : **+16 à 28 o par trame** (tag 16 o + compteur/nonce) ; un handshake Noise coûte 1–2 RTT à la reconnexion (une PSK évite le RTT mais exige une rotation si un nœud est volé) ; **ne protège pas d'un relais compromis**.
2. **Niveau 2 (v2 / T15) — Chiffrement de bout en bout applicatif (DCGKA / `p2panda-encryption` ou BeeKEM)** :
   - *En bien* : protège la confidentialité même face à un relais compromis ou une mule non fiable ; révocation cryptographique de lecture sans serveur central.
   - *En mauvais / compromis* : **un relais ne peut plus fusionner le CRDT** ni compacter le contenu (il stocke/relaie seulement) ; tag + époque de clé réduisent encore la marge interne des 196 o ; messages de rotation de groupe de plusieurs centaines d'octets ; arbitrage visibilité métadonnées (`Flash`/`OpId`).
3. **Résilience capture & disponibilité** : moindre privilège par préfixe (`AccessPolicy`, T5), seuil *k*-sur-*n* pour révoquer une clé admin (M-3 / #90), port `Signer` prêt pour HSM/TPM/Secure Element, interdiction absolue de `order` (D-011), plafonnement strict anti-DoS (L-13, L-15, équivoque #89).

### 1.5 Leviers d'universalité des connexions (au-delà d'HYDRIS)
- **Universalité « par le bas » (port `Transport`)** :
  1. Conserver l'interface trame binaire pure (`Vec<u8>`) **sans supposition IP**.
  2. Ajouter un **`mx-transport-udp` minimal + décorateur AEAD** (couvre Wi-Fi, Ethernet, 4G/5G, Starlink, MANET IP sans le poids de Zenoh/Tokio et avec < 50 o d'en-tête).
  3. Prévoir un **transport hors-IP démonstrateur** (série / KISS / LoRa ou BLE) pour prouver le « qui peut le plus peut le moins ».
  4. Garder **`mx-transport-zenoh`** (pont ROS 2 / robotique / IoT industriel) et noter **`hardy-bpv7`** (Rust `no_std`, RFC 9171) comme futur adaptateur DTN/spatial/maritime.
- **Universalité « par le haut » (port `Adapter` + façade `matrix`)** :
  1. Garder la surface sans-IO propre pour exposer une **ABI C / UniFFI** (C/C++ embarqué, Go/HYDRIS, Kotlin/Android-ATAK, Swift, Python).
  2. Cibler des **standards ouverts transverses** : **CoT / TAK (XML + TAK Protobuf v2)**, **MAVLink** (drones civils PX4/ArduPilot), **passerelle générique JSON / MQTT / KV** (capteurs, énergie, maritime, industrie), avec **HYDRIS** comme un adaptateur parmi d'autres.

### 1.6 Dérives relevées fin T3 (audit proposition de valeur)
- **Sur-investissement format avant preuve métier** : 3 tranches réalisées sur 14, 127 décisions (`D-101` réservée), 1 seul chiffre clé mesuré (#1 surcoût) ; 4 formes Merkle gelées mais inutilisables à 200 o.
- **Friction d'outillage** : 11 PR sur 23 (#102–#132) sur le process/outillage → **reconduire l'esprit du moratoire outillage `D-110` (échu au gel v1 `#88`) via une nouvelle `D-NNN`** pendant T4–T6.
- **Effet tunnel & risque HYDRIS (Q-2b / R-12)** : Project Q n'a exprimé aucun besoin (D-097) et les hypothèses HYDRIS (lues le 9 nov. 2026) ne sont revérifiées qu'en T9 ; `mx-link` (T11) bloque T7, T8 et T9 dans l'ordre actuel.

### 1.7 Cartographie concurrentielle (2025–2026) et zoom Ditto / TAK

> **Écart à `D-124` signalé** : les mentions défense / armées / USSOCOM dans ce tableau décrivent uniquement des déploiements observés chez des acteurs tiers (veille marché). Le périmètre d'usage de `mx` reste civil (source unique : [`docs/ARCHITECTURE.md`](../ARCHITECTURE.md) §1, `D-124`) ; toute ouverture hors périmètre civil exigerait de rouvrir explicitement `D-124`.

| Famille / Acteur | Forces majeures | Ce qui leur manque face à `mx` | Relation avec `mx` |
|---|---|---|---|
| **Ditto (Edge Sync)** *(propriétaire US)* | Base locale-first JSON + CRDT deltas, multiplexeur auto **BLE / Wi-Fi Direct / AWDL / LAN / MANET / SATCOM**, serveur cloud optionnel, révocation P2P, chiffrement natif, plugin ATAK déployé (USSOCOM). | **Boîte noire propriétaire chère** (P2P Mesh réservé à *Enterprise* sur devis) ; non conçu pour trames ≤ 200 o / 1 kbit/s ; pas de cœur sans-IO auditable ni *k*-custody par classe ni révocation à horizon recalculable sur DAG. | **Vrai rival fonctionnel** (`mx` = alternative open-source souveraine, auditable, sans-IO et ultra-bas débit). |
| **TAK / ATAK / WinTAK / CoT** | Standard massif terrain (secours, pompiers, sécurité civile, armées) ; évolution vers **TAK Protocol v2 (Protobuf + Zstd, −60 à −80 %)** ; centaines de plugins. | Pensé autour de TAK Server ; CoT = *fire-and-forget* sans CRDT → **perte silencieuse, tempêtes multicast, *split-brain*** sur mesh coupé ; pas de contrôle de flux ni de garde distribuée (d'où le recours au plugin Ditto !). | **Système hôte cible naturel** (`mx-adapter-cot` en XML + TAK Protobuf v2 = moteur de sync résilient pour TAK). |
| **Anduril Lattice Mesh** *(propriétaire)* | Standard C2/autonomie US-alliés, DDIL, Protobuf, CDN pair-à-pair. | Fermé, orienté passerelles IP/MANET, pas ultra-bas débit 200 o. | Concurrent d'écosystème. |
| **Persistent Systems / Silvus** | Radios MANET L1–L3 très résilientes, AES-256 / COMSEC. | **Aucune couche données** : le multicast CoT sature le canal, pertes de sync lors des reconvergences. | **Couche basse complémentaire.** |
| **Eclipse Zenoh (`zenoh` / `zenoh-pico`)** | Écosystème industriel massif (ROS 2, MCU), en-tête 10–65 o, priorités & `drop`, alignement de stockages HLC. | Pas de CRDT natif, pas de signature par op ni révocation décentralisée à horizon, pas de garde *k*-gardiens. | **Transport complémentaire** (`mx-transport-zenoh`). |
| **NATS (Leaf Nodes / JetStream)** | Apache 2.0, NKeys Ed25519 + JWT hors-ligne, très mature. | Modèle hub-and-spoke, pas de CRDT, inadapté au P2P maillé 200 o. | Hors créneau P2P pur contraint. |
| **Iroh (`n0`) / Willow / p2panda** | Piles Rust P2P : `iroh-docs` (RBSR), **`p2panda-encryption` (DCGKA ; audit non confirmé, étude du 2026-12-15, étude du 2026-12-15)**, **Willow (RBSR 3D + Meadowcap + LCMUX)**. | Couplés QUIC/IP (Iroh) ou sans budget 200 o, sans priorité stricte `Flash` + héritage, sans *k*-custody ni révocation à horizon. | **Sources d'inspiration directes.** |
| **Reticulum / Meshtastic / BPv7 (`µD3TN`, `hardy`)** | Excellents très bas débit / spatial ; Reticulum a E2EE obligatoire + anti-analyse trafic ; BPv7 a custody & BPSec. | Pas de CRDT ni fusion d'état structurée. **Attention** : licence **Reticulum non-OSI** (incompatible Apache 2.0). | **Transports / inspirations** (`hardy-bpv7`). |
| **Automerge / Loro** | CRDTs riches ultra-rapides en Rust. | Bibliothèques pures (pas d'identité, transport, priorités, garde ; formats incompatibles 196 o). | Hors périmètre direct (idée *Shallow Snapshots* à reprendre). |

---

## 2. Les 3 urgences techniques du code T3 — Validées et challengées *(Étape 2)*

Toutes trois sont corrigeables **sans casser le format v1 gelé**.

### 2A — `_mx` sans chaînage DAG (`parents = []`) + clés d'ancre dans `author_candidates`
- **Bottlenecks détectés dans le code T3** :
  1. `mx-engine/src/emission.rs` force `_mx` en forme canonique `0` (les clés d'administration ne sont pas dans `Registry::author_candidates`) → une révocation pèse **~203 o (0 parent) à ~237 o (1 parent)** et **échoue (`FrameError::TooLarge`) au budget par défaut de 200 o**.
  2. `Engine::plan_write` chaîne `_mx` dans le DAG (`parents = heads`) alors que `Registry::admit` ignore déjà les parents → dès > 3 écritures admin concurrentes (ex. vote à seuil T5), `fold_heads` émet une op vide rejetée par le registre (**L-14**, blocage définitif).
- **Solution proposée** : émettre `_mx` avec **`parents = []`** (autorisé par `FORMAT §2.3`) + inclure les clés d'ancre dans `author_candidates` (en gardant `is_authorized` strictement bloqué hors `_mx`). Une révocation tombe à **~174 o** (tient en forme 3 même avec nom complet), devient 100 % autonome (zéro attente de parent), et élimine L-14.
- **Alternatives challengées & écartées** :
  - *A1 (garder le DAG sur `_mx` + autoriser `fold_heads` valide)* : dangereux en sécurité (*head-of-line blocking* — une révocation urgente ne doit jamais attendre un parent manquant).
  - *A2 (ne pas compresser les clés d'ancre, fragmenter/relever le budget)* : sur lien à 200 o et 30 % perte, une révocation en 2 fragments tombe à 49 % de succès contre 70 % en 1 trame.
- **Compromis accepté** : plus de découverte opportuniste d'enrôlement via `missing_parents` sur `_mx` (compensé par priorité `Flash`, garde *k*=2 en T5, réconciliation `_mx` en premier en T6 ; une révocation n'a pas besoin de l'enrôlement pour bloquer la clé).

### 2B — Lever le rejet dur HLC `+5 s` sur `state` et `_mx` (L-4)
- **Bottleneck détecté & chiffré** : `mx-engine/src/engine.rs:922` rejette toute op (`obs`, `state`, `_mx`) au-delà de `now + 5 000 ms`. Sans GPS/NTP, un quartz ordinaire (±20 ppm = ~1,7 s/jour) crée ~3,4 s/jour d'écart entre deux nœuds : la borne de 5 s est franchie dès **1,45 jour** → **43,75 % des émetteurs rejetés à 3 jours**, **> 80 % à 10 jours** (`docs/RESULTATS.md`).
  - *Effet domino DAG* : rejeter 1 seul parent `state` bloque à vie tous ses descendants honnêtes en `AwaitingParents`.
  - *Faille sécurité* : rejeter une révocation `_mx` d'un admin en avance de 5,1 s laisse une clé volée active.
- **Solution proposée** :
  1. **0 rejet `DriftExceeded` pour `state` et `_mx`**.
  2. **Plafond d'entraînement de l'horloge locale (`max_clock_pull`)** pour empêcher toute contagion HLC + compteur/signal d'anomalie par auteur.
  3. **Ordre causal du DAG prioritaire sur l'HLC** dans `mx-crdt` (T4) : un descendant écrase toujours son ancêtre ; l'HLC ne brise l'égalité que sur les branches strictement concurrentes.
  4. **Pour `obs` (hors DAG)** : fenêtre future large configurable (ex. minutes/heures) plutôt que 5 s fixes.
- **Alternatives challengées & 2 enrichissements retenus** :
  - *B1 (quarantaine temporaire)* : écartée (sature la mémoire sur heures/jours de dérive + vecteur DoS).
  - *B2 (compteur Lamport pur)* : incompatible avec le gel v1, la réconciliation par plages T6 (`SyncKey = (Hlc, OpId)`) et D-028 — **mais révèle un angle mort précieux** : si un appareil volé avait une horloge en retard, l'admin ne doit pas choisir l'horizon à sa propre montre → **Enrichissement 1 : l'outil d'admin propose l'horizon à partir du dernier HLC réellement observé de la clé dans le journal.**
  - *B3 (estimation relative d'horloge par médiane des voisins)* : ne résout pas la reconnexion de deux îlots coupés 5 jours, mais **Enrichissement 2 : piste optionnelle intéressante en T11 (`mx-link`) pour améliorer la justesse des `obs` au sein d'un îlot connecté sans GPS/NTP.**
- **Risque résiduel accepté** : un nœud compromis (tant qu'il n'est pas révoqué) peut avancer son HLC pour gagner un arbitrage LWW *strictement concurrent* sur `state` (ou dans la fenêtre large sur `obs`), avant d'être écrasé causalement ou révoqué.

### 2C — Indexation de `mx-ports::Store` via D-051 (L-15) — *améliorée par le challenge*
- **Bottleneck détecté & chiffré** : faute d'index dans `Store`, `parents_by_prefix` (appelé à **chaque** trame compressée reçue !) et `entity_ops` (L-15 : jusqu'à 8 scans sur 1 seule trame `ParentsRequest` de 140 o !) scannent tout le journal ; en T4, le recalcul après révocation devient quadratique ($O(\text{entités} \times |Store|)$). Invisible à 50 ops en RAM (T3), **gèle le nœud synchrone plusieurs secondes par paquet** à 100k–1M ops (T6) ou sur disque `redb` (T7) → **faille DoS triviale**.
- **Alternative challengée & écartée** : *C1 (garder `Store` figé et reconstruire 3 index en RAM dans `mx-engine`)* → coûte ~80–150 Mo de RAM à 1M ops et impose un scan disque complet à chaque redémarrage (contredit la reprise après crash T7, alors que `redb` indexe nativement sur disque).
- **Solution retenue (Alternative C2)** :
  - Ajouter **`ops_by_prefix`**, **`entity_ops`** et **`entities_by_author`** (pour le recalcul de révocation T4) au trait `mx-ports::Store` (via décision D-051) **AVEC une implémentation par défaut** (repli sur `sync_keys` + `get`, pour ne casser aucun petit `Store` custom d'intégrateur).
  - **Surcharger obligatoirement** ces 3 méthodes avec de vrais index $O(1)/O(\log N)$ dans `mx-store-mem` et `mx-store-redb` (vérifié par la suite de contrat + léger coût ~30–50 o/op de métadonnées).
  - Rejouer la **mesure T3** (post-#156 + forme compressée 3 sur store pré-rempli de 10k ops) après l'ajout des index.

---

## 3. Paliers de trames, débits réels, reprise après coupure et trames multifonctions *(Étape 3)*

### 3.1 Les 3 paliers de `frame_bytes` (sans casser le format v1)
On garde **200 o** comme **objectif de compacité** des opérations courantes et comme minimum configuré, en assumant **3 paliers par lien** (`mx.toml`) :

| Palier (`frame_bytes`) | Type de lien | Ce qui passe dans 1 trame | Intérêt |
|---|---|---|---|
| **Palier 1 : `200 o`** | Radio ultra-serrée / hors-IP (VHF, LoRa rapide, série, acoustique) | 1 op compressée (`obs` ≤ 95 o utile, `state` 2 parents ≤ 65 o utile), révocation `_mx` (~174 o) | Probabilité maximale de passer entier sous forte perte |
| **Palier 2 : `256–400 o`** | Radio moyenne / lien IP dégradé | 1 grosse op (delta CRDT riche, CoT/TAK Protobuf v2, payload HYDRIS 150–250 o), accusé de garde groupé (~10–15 `OpId`) | Zéro contorsion pour les payloads métier réalistes |
| **Palier 3 : `1 200 o`** | IP standard sans fragmentation IPv4/IPv6 (Wi-Fi, 4G/5G, Starlink, MANET IP, Zenoh) | **Lot compressé de 10–12 ops** (~950–1 150 o) ou gros bloc de réconciliation | Divise par **10** le coût signature & CPU en rattrapage |

### 3.2 Comptabilité complète octet par octet et débits réels
Base : mesures Tranche 2 (`docs/RESULTATS.md`), forme compressée 3 (`obs` 64 o = **161 o**, `state` 32 o 2 parents = **163 o**, max palier 1 = **196 o**).

| Pile réseau | Enveloppe `mx` (courante / max palier 1) | Étiquette trame | Chiffrement lien AEAD *(si lien nu)* | En-tête transport | **Total réel sur le fil** |
|---|---|---|---|---|---|
| **Radio série / hors-IP (déjà chiffrée)** | 161 / 196 o | +4 o | 0 o | +8 o | **173 / 208 o** |
| **Radio série / hors-IP (+ AEAD `mx`)** | 161 / 196 o | +4 o | +20 o | +8 o | **193 / 228 o** |
| **UDP / IPv4 nu (+ AEAD `mx`)** | 161 / 196 o | +4 o | +20 o | +28 o | **213 / 248 o** |
| **Zenoh sur UDP/IPv4 (+ AEAD `mx`)** | 161 / 196 o | +4 o | +20 o | +38 à 93 o *(réf. 42 o)* | **223 à 278 o** *(max 313 o)* |

#### Débit concret (base réaliste **~230 o/paquet** = 1 840 bits en UDP + AEAD)

| Débit du lien | Temps d'1 paquet (230 o) | Débit max sans perte | Débit utile à **30 % de perte** | Usage terrain réaliste |
|---|---|---|---|---|
| **1 kbit/s** *(HF / ultra-dégradé)* | **1,84 s** | **0,54 op/s** (~32/min) | **~0,38 op/s** (~22/min) | 5 nœuds : alertes `Flash` en 2 s + positions toutes les 15–30 s + deltas `state` |
| **9,6 kbit/s** *(VHF/UHF / sat bas débit)* | **0,19 s** | **5,2 ops/s** (~310/min) | **~3,6 ops/s** (~215/min) | Flotte/escouade de 10–20 nœuds à l'aise |
| **50 kbit/s** *(MANET dégradé / 2G)* | **37 ms** | **27 ops/s** | **~19 ops/s** | Flux riche + rattrapage rapide |
| **1 Mbit/s** *(MANET / Wi-Fi faible)* | **1,8 ms** | **~540 ops/s** *(~1 190/s en lots de 10)* | **~380 ops/s** | Passerelle ou flotte dense |

*(Au palier **350 o** = 2 800 bits : 1 paquet = 2,8 s à 1 kbit/s et 0,29 s à 9,6 kbit/s.)*

### 3.3 Coupure puis reprise : besoins chiffrés et comparatif concurrence
Scénario : **20 entités `obs`** (MAJ toutes les 5 s = `4 obs/s`) + **10 changements `state`/min** (`0,17 state/s`), sur un journal de **100 000 opérations**.

#### Après **10 minutes de coupure** (2 500 ops générées : 2 400 `obs` + 100 `state`)

| Méthode | Ops envoyées | Coût découverte écarts | Volume total | Reprise à **1 kbit/s** (0 % / 30 % perte) | Reprise à **9,6 kbit/s** |
|---|---|---|---|---|---|
| **Naïf (tout rejouer)** | 2 500 ops | — | **~575 Ko** | **1 h 16 min** / 1 h 50 min | **8 min** |
| **Naïf (`NaiveHeads` sans coalescence)** | 2 500 ops | ~3,2 Mo *(liste IDs)* | > 3,7 Mo | Impraticable | > 50 min |
| **`mx` (coalescence `obs` + RBSR)** | **120 ops** *(20 `obs` + 100 `state`)* | **~0,5 Ko** *(2–4 RTT)* | **~28 Ko** *(~13 Ko en lots IP)* | **3 min 45 s** / **5 min 20 s** *(`Flash` en **2 s** !)* | **23 s** / **33 s** |
| **`mx` (coalescence `obs` + Rateless IBLT)** | **120 ops** | **~4,8 Ko** *(**1 RTT**, résilient pertes)* | **~32 Ko** | **4 min 15 s** *(gagne si RTT > 2–5 s)* | **27 s** |

#### Après **24 heures de coupure** (360 000 ops générées : 345 600 `obs` + 14 400 `state`)
- **Naïf** : **~83 Mo** (impossible en bas débit).
- **`mx`** : toujours seulement **20 `obs`** + 14 400 `state` (**~3,3 Mo**, encore moins avec compaction CRDT/snapshot) → ~46 min à 9,6 kbit/s ou ~9 min à 50 kbit/s, **avec `_mx`, `Flash` et les 20 dernières positions livrés dans les 10 à 30 premières secondes**.
- *À retenir* : **80 à 95 % du gain vient de la séparation `obs`/`state`** ; le reste vient de la réconciliation par plages (RBSR/RIBLT).

#### Ce que font les concurrents à la reprise
- **Ditto** : vecteurs de version + delta sync par champ JSON + priorité de souscription (SDK 5.3+) ; pas de benchmarks publiés à 1 kbit/s / 200 o.
- **TAK / ATAK (natif)** : pas de réconciliation P2P (perte des expirés `stale`) ; rafale XML ou TAK Protobuf v2 + Zstd (−60 à −80 %) depuis TAK Server, risque de *split-brain*.
- **Zenoh (Storage Alignment)** : alignement par intervalles de temps + HLC (proche RBSR), mais sans CRDT ni priorité `Flash`.
- **Nostr (`Negentropy` / RBSR) & Willow** : référence pour écarts contigus dans le temps (quelques centaines d'octets sur 100k entrées), mais plusieurs RTT interactifs.
- **Rateless IBLT (MIT, SIGCOMM 2024)** : **4,4× moins d'octets** et **5,6× plus rapide** sur Ethereum, **3–4× moins d'octets** que les IBLT fixes, en ~1 RTT même sans connaître la taille de la coupure.

### 3.4 Lots Merkle et triage sans filtre des 6 techniques de combinaison / multifonction

#### Sort des 4 formes de lots Merkle (1, 2, 4, 5)
- **Faille multi-sauts identifiée** : un lot de 10 ops (~950 o) envoyé sur Wi-Fi (palier 1 200 o) ne peut **pas** être relayé en unitaire vers une radio 200 o sans preuve Merkle (forme 5 ≈ 240–300 o > 200 o).
- **Orientation retenue** : conserver les 4 formes dans `mx-crypto` / `FORMAT.md`, **ne pas complexifier `mx-sched` en T5** pour les émettre sur le flux temps réel, et les **réserver au rattrapage en bloc / pair-à-pair sur paliers ≥ `1 000–1 200 o`** (gain 10× en signature et ~7–13× en débit CPU mesuré en T3).

#### Triage des 6 techniques de combinaison / multifonction (gains & risques)

| Catégorie | Technique | Gain | Risques & garde-fous | Orientation |
|---|---|---|---|---|
| **Très bonnes idées (v1)** | **Trames composites / *Piggybacking*** (`FORMAT §11`, dès T5) | Embarque données + ACK + demandes dans 1 seul paquet (divise par 2–3 le nombre de paquets aux paliers ≥ 300 o). Zéro casse v1. | *(1)* Perte couplée → prévoir un délai max après lequel un ACK part seul. *(2)* DoS de parsing → plafonner strictement le nb de blocs par trame (ex. max 8). | **Adopter dès T5** |
| **Très bonnes idées (v1)** | **Signaux implicites multifonctions** (signe de vie + parent cité = ACK voisin + garde groupée) | Zéro heartbeat inutile (D-053) ; citation de parent = preuve cryptographique de réception ; garde groupée amortit les 64 o de signature. | *(1)* **Ne jamais confondre** parent cité (= ACK voisin) avec accusé de garde (le voisin peut purger). *(2)* Garde par racine Merkle exige que l'émetteur connaisse la liste exacte des `OpId` → préférer une liste de préfixes 8–16 o (~10–15 ops dans 300 o) ou la racine d'un lot connu. | **Adopter dès T5** |
| **Piégeuses (avec garde-fous)** | **Fragmentation bornée `ACK-on-Error` (style SCHC, RFC 8724)** | Filet de sécurité si un payload > 200 o doit passer sur radio bloquée à 200 o ; réémission sélective par bitmap 1–2 o. | *(1)* **Surface DoS mémoire** : impossible de vérifier la signature Ed25519 avant d'avoir tous les fragments ! *(2)* **Double pile de réémission** avec `mx-custody` (risque R-6). *(3)* Complexité de réassemblage. | **NON en T4/T5.** Seulement plus tard en décorateur `Transport` **sous** l'AEAD (fragments authentifiés par le lien) si besoin réel. |
| **Piégeuses (avec garde-fous)** | **RLNC glissant + AEAD (T10)** | Répare les pertes sans aller-retour d'ACK, zéro latence de bloc pour `Flash`, recodage multi-sauts. | Gaspille la bande passante si pertes < 5 % ; recodage impose déchiffrement/rechiffrement saut-par-saut au relais. | **Strictement conditionnel** aux mesures T6 (D-067). |
| **À écarter pour v1** | **Sur-écoute radio (*overhearing*)** | ACK gratuit sur canal broadcast partagé. | **Incompatible** avec le chiffrement de lien point-à-point (Noise/AEAD) et les transports unicast (UDP/Zenoh). | **Écarter** |
| **À écarter pour v1** | **Demi-agrégation Ed25519** (multi-auteurs, −50 % sig) | Divise presque par 2 les signatures sur lots multi-auteurs. | **Hors FIPS**, peu de crates Rust auditées, risques crypto subtils (*rogue-key* / malléabilité) → contraire à l'objectif « max sécurité ». | **Veille R&D v2 uniquement** |
| **À écarter pour v1** | **Index courts de session pour parents & SCHC sur UDP/IP** | Réduit les parents de 16 o à 2–4 o ; compresse UDP/IP en 1 o. | État synchronisé fragile à la coupure/redémarrage ; casse le gel v1 ; SCHC inutile sur un `Transport` radio nu sans IP. | **Veille R&D v2 uniquement** |

---

## 4. Architecture T4 (CRDT), T5 (Gouvernance, Accès, Garde) et Contraintes Matérielles *(Étape 4)*

### 4.1 (T4) CRDT `state` & Compaction (L-5 / D-028)
- **Existant dans le projet** (`PLAN.md`, D-060, D-061) : `mx-crdt` (LWW pour `obs` ; OR-Map à valeurs LWW/OR-Set, OR-Set, registre LWW opaque pour `state`, par deltas), recalcul en excluant un auteur révoqué au-delà de son horizon (D-028) ; compaction des tombstones (L-5 / R-10) ouverte.
- **Comparaison concurrence & pourquoi** :
  - **Ditto** : Delta-State CRDT avec vecteurs de version/tombstones et GC local, mais **aucun recalcul CRDT rétroactif par révocation à horizon** (révoquer coupe les connexions futures, sans défaire mathématiquement les écritures déjà fusionnées — quasi impossible sans garder le DAG).
  - **`dson` (Helsing)** : `CausalDotStore` sans tombstones explicites (très proche de notre modèle).
  - **Automerge / Loro** : DAG d'opérations interne + *Shallow Snapshots*, mais sans signature par op ni révocation d'identité ni contrainte 200 o.
  - **Willow / p2panda** : élagage (`PruneFlag`), sans recalcul à horizon HLC.
  - **TAK / Zenoh / NATS** : aucun CRDT (conçus pour serveur/pub-sub → *split-brain* en mesh coupé).
- **Meilleur choix proposé pour `mx` — Architecture Hybride** :
  1. **Sur le fil (*Pure Op-Based* adossé au DAG)** : chaque op `state` porte une mutation minimale (`Set`, `Add`, `Remove`, ou `NoOp` CBOR neutre `null`/`[]` de 1 o pour corriger `fold_heads` qui émet aujourd'hui `Vec::new()`). Le DAG (`mx-dag`) **est** le contexte causal → zéro *dot* / zéro tombstone sur le fil (~15–25 o CBOR, tient à l'aise dans 200 o).
  2. **En mémoire** : état matérialisé mis à jour incrémentalement en $O(1)$ à chaque admission (cache borné selon la classe de nœud).
  3. **Recalcul après révocation (D-028)** : rejeu topologique filtré du DAG (`!registry.is_authorized(author, hlc)`) ciblé sur `entities_by_author` (§2C) — **différenciateur rare sur le marché**.
- **Compromis exacts assumés** :
  - Suppose l'application en ordre causal (déjà garanti par `mx-dag` + `AwaitingParents`).
  - L'état matérialisé consomme un peu de RAM (reconstruit au démarrage depuis snapshot/journal).
  - **Compaction L-5 vs D-028 (règle honnête)** : l'horizon de purge / *Shallow Snapshot* signé (T7) **borne la rétroactivité d'une révocation** (tout ce qui suit le point de contrôle est recalculable ; avant, l'état est figé).

### 4.2 (T5) Seuil d'administration *k*-sur-*n* (#90 / L-3)
- **Existant dans le projet** : D-027 (1 seule clé admin suffit pour tout → DoS total si volée à horizon 0) ; D-107 (*k* révocations ordinaires) rouvert face à FROST par D-113.
- **Comparaison concurrence & pourquoi** :
  - **Ditto / TAK / NATS** : n'abordent pas la compromission d'un admin en réseau partitionné (PKI/Operator central supposé sûr).
  - **Keyhive / `p2panda-auth`** : multi-admins CRDT (*strong removal*), sans seuil *k*-sur-*n* byzantin.
  - **FROST (RFC 9591)** : vient de la blockchain/custody financière (signataires connectés en ligne) ; impose **2 tours synchrones interactifs** entre *k* admins → bloqué en réseau partitionné + nouvelle crate crypto complexe dans le cœur.
- **Meilleur choix proposé pour `mx` — Modèle asymétrique à 2 vitesses (sans FROST dans le cœur)** :
  1. **Révoquer un nœud terrain** : **1 seule clé admin suffit** (urgence maximale : 1 clic, 1 trame ~174 o, zéro coordination).
  2. **Révoquer une clé d'administration OU déclencher une révocation massive / horizon 0 sur le théâtre** : ***k* révocations ordinaires asynchrones** comptées par `mx-registry` (100 % compatible partitions grâce à 2A `_mx` sans DAG ; horizon effectif = le *k*-ième plus petit pour rester monotone et convergent ; zéro changement v1). *(FROST reste utilisable hors-bande pour une cérémonie planifiée d'ancre quand les admins sont réunis.)*
- **Compromis exacts assumés** :
  - *k* trames au lieu d'une pour révoquer un admin (négligeable : événement rarissime) et nécessité d'avoir au moins *k* admins sains (ex. 2/3 ou 3/5).
  - Tant que *k* admins sains n'ont pas révoqué un admin compromis, celui-ci peut encore tenter de révoquer des nœuds individuels un par un (sauf quota/seuil sur révocations en rafale — à préciser au cadrage T5).

### 4.3 (T5) Contrôle d'accès par préfixe (`AccessPolicy`, Q-1 / R-8)
- **Existant dans le projet** : autorisation binaire par théâtre dans `mx-registry` ; port `AccessPolicy` prévu en T5 (`PLAN.md`).
- **Comparaison concurrence & pourquoi** :
  - **Willow / Meadowcap** : référence sur les droits par préfixe, mais embarque des chaînes de jetons signés (trop gros pour 200 o) et révoque par expiration courte (cassée par L-4).
  - **Keyhive (Ink & Switch)** : capacités convergentes en CRDT causal (*concap*) — exactement adapté à un réseau partitionné.
  - **Ditto / NATS** : droits dans certificats/JWT émis par serveur/Operator ; **TAK** : côté TAK Server uniquement.
- **Meilleur choix proposé pour `mx`** : **port `AccessPolicy` + règles de préfixes propagées dans le registre causal `_mx`** (style préfixes Meadowcap + convergence Keyhive *concap*, ex. `/theatre/_mx/state/acl/<key_fp>`), avec une implémentation statique légère gardée pour tests/petits déploiements.
- **Compromis exacts assumés** :
  - **Convergence garantie** (évite les divergences silencieuses d'une config fichier hétérogène) et changement de rôle possible en mission, **sans 1 octet ajouté** aux opérations normales de 200 o.
  - Ajoute un nouveau type d'entité réservée sous `_mx` (additif à `FORMAT §9`, sans casser `enroll`/`revoke`) et une op `_mx` de plus à synchroniser en priorité à l'amorçage (`LinkUp`).

### 4.4 (T5) Garde (*k*-gardiens, D-054), Équivoque (#89 / D-118) & Anti-DoS (L-13)
- **Comparaison concurrence & pourquoi** :
  - **Garde *k*-gardiens** : seul **BPv7 (DTN)** a un *Custody Transfer* (1 gardien, sans CRDT). **Ditto, TAK, Zenoh, Iroh et p2panda n'ont PAS de garde *k*-gardiens vérifiable** (ils supposent un cloud ou la réplication opportuniste, pas la destruction physique d'un nœud 10 s après écriture). **Avantage concurrentiel majeur de `mx`.**
  - **Équivoque** : détectée chez **p2panda** et en recherche **BFT-CRDT** ; ignorée par **Ditto, TAK, Zenoh, Willow** (modèle non-byzantin).
- **Meilleurs choix proposés pour `mx`** :
  1. **Garde** : garder le découpage `StaticPolicy` (T5) → `ScoredPolicy` (T7/T11), transporter les accusés groupés en trames composites (*piggybacking*, préfixes 8–16 o), et prévoir un **gardien opportuniste de repli** si les gardiens statiques sont coupés longtemps.
  2. **Équivoque (#89)** : approche à **2 niveaux** : *(a)* **preuve cryptographique transmissible + alerte métrique** (décision humaine/admin, **pas de ban automatique** qui créerait des faux positifs après une perte de disque/RAM) ; *(b)* **plafond souple anti-bombe de branches** dans `mx-dag` (ex. max 8–16 têtes concurrentes non fusionnées par auteur et par entité).
  3. **Anti-DoS L-13** : faire passer **toutes** les réponses `ParentsRequest` par `mx-sched` avec un budget/crédits par lien et par fenêtre (façon `LCMUX` de Willow).
- **Compromis exacts assumés** : un nœud honnête perdant sans cesse sa RAM sans sauvegarder ses têtes finira bloqué au-delà de 8–16 forks (incite à persister via `redb`) ; plafonner `ParentsRequest` ralentit légèrement un rattrapage opportuniste sous congestion pour protéger les `Flash`.

### 4.5 Contraintes matérielles : 4 classes de nœuds, CPU, RAM et `no_std`

**Constat** : toutes les mesures actuelles (`docs/RESULTATS.md`) tournent sur un seul PC Intel 28 threads (~54 µs/op), le cœur utilise encore `std`, et `MAX_RESOLUTION_TRIES = 16` (0,8 ms sur PC) représente **50 à 240 ms de blocage CPU** sur microcontrôleur ! Pour tourner réellement sur **tout type de nœud**, on pose **4 classes matérielles** :

| Classe de nœud | Exemples concrets | CPU / RAM / Stockage | Coût 1 vérif Ed25519 *(ordre de grandeur)* | Rôle naturel dans `mx` | Contraintes à imposer dans `mx` |
|---|---|---|---|---|---|
| **Classe 0 — Microcontrôleur (MCU)** | ESP32, STM32 Cortex-M4, nRF52 (capteur, balise LoRa) | 64–240 MHz · **128–512 Ko RAM** · Flash Ko–Mo · Batterie | **~3 à 15 ms** (~65–300 ops/s max) | **Mode feuille (*leaf*)** : émet ses `obs`/`state`, relaie peu ou pas, **jamais gardien**. | Cœur **`no_std + alloc`** ; petit `NameDictionary` (32–128 noms) ; `MAX_RESOLUTION_TRIES` réduit (2–4) ; store flash circulaire (pas `redb`). |
| **Classe 1 — Embarqué / Drone / Mobile** | Raspberry Pi Zero/4, Android (ATAK), compagnon drone | 1–2 GHz ARM · **512 Mo–8 Go RAM** · SD/eMMC · Batterie | **~150 à 400 µs** (~2 500–6 000 ops/s) | **Nœud complet** : CRDT, réconciliation, garde opportuniste ou statique, `mx-store-redb`. | Index `Store` sur disque (jamais tout en RAM → confirme 2C !) ; cache CRDT borné ; économie batterie. |
| **Classe 2 — Passerelle / Véhicule / Serveur** | PC terrain, NUC, hôte HYDRIS / TAK | x86_64 / ARM fort · **8–32 Go RAM** · SSD · Alimenté | **~50 µs** (~18k/s unitaire, ~240k/s lots) | **Gardien principal (`k`-gardiens)**, passerelle multi-liens (`200 o` ↔ `1 200 o`), lots Merkle, 1M+ ops. | Exploite `frame_bytes = 1 200 o`, lots Merkle, `ScoredPolicy` (T7/T11). |
| **Classe 3 — Web / Sandbox (WASM)** | Client web de supervision / tableau de bord | `wasm32` mono-thread | **~200 à 500 µs** | Client léger / lecteur-écrivain ponctuel. | Sans-IO + zéro `getrandom` dans le cœur (déjà acquis D-035/D-044). |

#### Quatre actions concrètes issues de ces contraintes matérielles
1. **Passer le cœur (`mx-core`, `mx-crypto`, `mx-registry`, `mx-crdt`…) en `#![no_std]` + `alloc`** dès la revue post-T3 / T4 (toutes les dépendances du cœur — `minicbor`, `sha2`, `ed25519-dalek`, `thiserror` 2 — le supportent déjà) + garde-fou CI `cargo check --no-default-features`.
2. **Ajouter un « mode feuille » (*leaf / non-custodian*) dans `mx.toml` (T5)** : `custodian = false`, `relay = false` (ou filtré par préfixe) pour préserver batterie et RAM des nœuds Classe 0/1.
3. **Poser un budget CPU par `Tick` + caches bornés dans `mx-engine` (T4–T5)** : plafonner le nombre de vérifications Ed25519 par `Tick` (anti-freeze / anti-DoS CPU), borner le cache CRDT matérialisé, rendre `MAX_RESOLUTION_TRIES` configurable par classe de nœud.
4. **Élargir les benchmarks (`docs/RESULTATS.md`)** : ajouter une cible contrainte (ARM embarqué type Raspberry Pi / profil CPU bridé + estimation MCU) dès T4/T6.

---

## 5. Matrice récapitulative des contraintes à re-challenger en cadrage

| Contrainte | Orientation préparatoire | Synthèse |
|---|---|---|
| Format v1 gelé (CBOR canonique, SHA-256, `verify_strict`, formes 0 & 3) | **Gel de travail (`v1-rc`) jusqu'à T9a** | On ne touche pas §2–§6 par défaut, mais on s'autorise par `D-NNN` des ajustements chirurgicaux avant le 1ᵉʳ déploiement (§9 additif `AccessPolicy`, §7 plafond abaissable sur MCU, vérification `MAX_NAME_LEN = 40`). Vrai gel `v1.0` après T9a. |
| Chiffrement de lien (décorateur `Transport` AEAD/Noise) | **3 modes (`Noise IK` / `AEAD-PSK` 0-RTT / `External`)** *(amenderait `D-089`)* | `Noise IK` (WireGuard) par défaut sur IP ; `AEAD-PSK` rotatif 0-RTT sur radio courte/broadcast/MCU ; `External` opt-out explicite si radio/VPN déjà chiffré (§B5). |
| `_mx` chaîné dans le DAG (`fold_heads`, L-14) et non compressé | **Lever (2A)** | `parents = []` + clés d'ancre dans `author_candidates` (~174 o, zéro L-14). |
| Rejet dur HLC `+5 s` sur `state` et `_mx` (D-022, L-4) | **Lever (2B)** | 0 rejet sur `state`/`_mx`, `max_clock_pull`, priorité DAG, fenêtre large sur `obs`, horizon admin sur dernier HLC observé. |
| Gel strict de `mx-ports::Store` sans index (D-031, L-15) | **Assouplir (2C, D-051)** | `ops_by_prefix`, `entity_ops`, `entities_by_author` avec implémentation par défaut + vrais index dans `mem` & `redb`. |
| Budget 200 o comme plafond dur sans palier (D-046, D-047) | **Relaxer par paliers (§3, §B4)** | 200 o = repère ultra-serré ; **3 paliers** (`200` / `256–400` terrain / `1 200 o` IP) ; trames composites d'ops unitaires forme 3 pour le trafic mixte ; fragmentation uniquement en décorateur `Transport` sous AEAD si un lien réel 200 o l'exige. |
| Lots Merkle (formes 1, 2, 4, 5) dans `mx-sched` | **Backbone ≥ `1 000 o` (§B4)** | Gardés en `mx-crypto`, pas dans `mx-sched` en T5 ; réservés aux échanges entre pairs ≥ `1 000–1 200 o` (non redécoupés vers une radio 200 o). |
| Amorçage à froid & `RetryLimit` (`#211`, D-123, D-126) | **Corriger (§B1, §B2)** | `LinkUp` sync `_mx` en `Flash` + `unverified` par classe (éviction anti-DoS par pair/aléatoire) + `NameHint` auto-certifiant (~52 o, §11) ; `RetryLimit = 8` + backoff/jitter (3 sur MCU) + bascule de voisin T5. |
| Perf chemin chaud `mx-engine` (recul PR `#202`) | **Corriger (§B3)** | Supprimer `verified.clone()` (`engine.rs:866`), `batch.clone()` (`engine.rs:811`) et le SHA-256/Vec de `hold_for_unknown_author` (`engine.rs:833`) ; mesurer forme 3 sur store de 10k ops. |
| CRDT `state` & compaction L-5 vs D-028 | **Hybride (§4.1)** | *Pure Op-Based* sur le fil + état matérialisé RAM + horizon purge/snapshot T7 bornant la rétroactivité D-028 ; `fold_heads` CBOR neutre. |
| Seuil admin *k/n* (#90 / L-3) | **Asymétrique (§4.2)** | 1 admin pour nœud terrain, *k* votes asynchrones pour admin / horizon 0 massif ; zéro FROST dans le cœur. |
| `AccessPolicy` (Q-1 / R-8) | **Dynamique `_mx` (§4.3)** | Port + règles par préfixe propagées dans `_mx` (style Meadowcap + Keyhive *concap*) + mode statique léger pour tests. |
| Garde, Équivoque (#89) & L-13 | **Renforcé (§4.4)** | `StaticPolicy` (+ gardien opportuniste repli, piggybacking) + preuve transmissible & plafond souple 8–16 têtes (pas de ban auto) + `ParentsRequest` via `mx-sched`. |
| Puissance de calcul, RAM & `no_std` | **Ajouter (§4.5)** | 4 classes de nœuds (MCU / Embarqué / Passerelle / WASM), cœur `no_std + alloc`, mode feuille, budget vérifs Ed25519/Tick, bench ARM/contraint. |
| Séquencement T7a/T8/T9a avant T11 (`mx-link`) & T6+ | **Réordonner (§7)** *(amenderait `D-052`, `D-125`)* | Palier MVP réel (`T4 → T5 → T6 → (T7a ∥ T8) → T9a`) avant `T11` ; `mx-transport-udp` + AEAD en T8 ; spike Q-2b HYDRIS avant T4 ; vitrine CoT + démo universelle ; RLNC sorti du chemin critique T6 ; reconduction de l'esprit du moratoire `D-110` (échu au gel `#88`) par une nouvelle `D-NNN`. |
| UX de simulation (`#144`) & banc Docker (`R-15`) | **Unifier (§7.3, §B6)** | `tools/mx-console/` (trace NDJSON unique, export TOML) en Phase 1 dès **T6** et Phase 2 Docker avancée de T13 → **T9a** avec proxy chaos UDP *userspace* de repli sous Windows/WSL2. |

---

## 5bis. Six petits points bloquants disséqués (B1–B6) & statut du gel v1

### Requalification du gel v1 → « Gel de travail (`v1-rc`) » jusqu'au Palier MVP (T9a)
- **Constat** : aucun client externe n'a encore déployé v1. 90 % de nos améliorations sont déjà 100 % compatibles avec `FORMAT.md` §2–§9, mais un gel absolu prématuré crée 3 frictions artificielles : **§9** (ajout d'ACL `_mx` en T5), **§2.2** (`MAX_NAME_LEN = 40` à vérifier face à CoT/MAVLink/HYDRIS) et **§7** (`MAX_RESOLUTION_TRIES = 16` à rendre abaissable localement sur MCU Classe 0).
- **Orientation** : conserver §2–§6 intacts par défaut, autoriser des ajustements chirurgicaux par `D-NNN` jusqu'à T9a, puis poser le vrai gel immuable `format-v1.0` une fois qu'un vrai nœud complet tourne sur le banc Docker.

### B1 — Amorçage à froid (`unverified = 16`, auteur inconnu & `name_reply` impossible)
- **Problème** : `D-123` interdit de demander un enrôlement par empreinte (tampon `unverified = 16` vite saturé à l'arrivée d'un nœud) ; au palier 200 o ou après purge T7, `name_reply` reste muet si aucune op de l'entité ne tient en nom complet.
- **Solution validée (éprouvée par BGP/NATS/Ditto, Reticulum/IPFS et Bitcoin Core)** :
  1. Dès **`LinkUp`**, synchroniser la cellule **`_mx` en priorité `Flash`** (*Control Plane First*) via échange d'empreinte du registre.
  2. Rendre **`unverified` configurable par classe de nœud** (`16` sur MCU, `128–256` sur Classe 1/2) avec **éviction aléatoire ou par pair** (évite qu'un seul voisin vide le tampon des autres).
  3. Ajouter une micro-trame **`NameHint` (`ShortNameId` 8 o + `EntityName` ≤ 40 o ≈ 52 o)** dans `FORMAT §11` (hors gel v1), **auto-certifiante par SHA-256** (zéro risque d'empoisonnement, utilisable en piggybacking).

### B2 — `RetryLimit` à 30 % de perte (issue `#211`) & dernière opération perdue (`D-126`)
- **Constat mathématique** : à 30 % de perte, 1 aller-retour demande + réponse échoue **51 % du temps** ($1 - 0{,}7^2$). Avec `RetryLimit = 3` par défaut, l'échec est de **13,3 % par parent** (> 50 % sur une chaîne de 10 parents), contre **0,46 %** avec `RetryLimit = 8`.
- **Combinaison validée** :
  - **T4 (`#211`)** : **`RetryLimit = 8` par défaut + backoff exponentiel avec *jitter*** (configurable par classe : `3` sur MCU Classe 0 pour la batterie).
  - **T5** : **bascule vers un autre voisin** (*peer failover*) après 2–3 échecs + **héritage de priorité `Flash`** sur `ParentsRequest` + option d'**inclusion proactive du parent récent non acquitté** dans la même trame composite au palier `1 200 o`. La garde (`mx-custody`) résout l'angle mort `D-126` (dernière op perdue sans descendant).
  - **T6 / T11** : réconciliation `mx-sync` en filet ultime à 50 % de perte + doublement proactif `Flash` quand `mx-link` mesure > 20 % de perte.

### B3 — Recul `state` lot de 50 (PR `#202` : 229k → 173k ops/s) & vrai coût chemin chaud
- **Cause identifiée dans `crates/mx-engine/src/engine.rs`** :
  1. `let kept = verified.clone();` (`engine.rs:866`) clone toute l'opération + la `BatchProof` à chaque insertion, même sans parent manquant (`#156`).
  2. `hold_for_unknown_author` (`engine.rs:833-842`) recalcule un **SHA-256 (`author_fingerprint`)** et alloue un **`Vec` (`author_candidates`)** sur chaque op d'un lot de 50 (`#172`).
  3. `open_batch(batch.clone())` (`engine.rs:811`) duplique le lot complet en RAM (critique sur MCU Classe 0).
- **Correctifs prévus en revue post-T3** : vérifier les parents avant de consommer `verified` (0 clone nominal), lookup `registry.is_known(&author)` en $O(1)$, passer `FrameBody` par valeur dans `open_body`, et étendre le banc T3 à la **forme compressée 3 sur un store de 10 000 ops**.

### B4 — Passerelle multi-sauts entre paliers hétérogènes (`1 200 o` / `256–400 o` ↔ `200 o`)
- **Arbitrage validé** (en assumant de **relaxer un peu la limite de 200 o** vers le palier terrain `~256–400 o` quand nécessaire) :
  1. **Flux mixtes relayables vers le terrain (`200 o`)** : utiliser des **trames composites d'ops unitaires forme 3** sur IP (`7 × 161 o ≈ 1 127 o`), 100 % relayables sans preuve Merkle.
  2. **Lots Merkle (forme 4)** : réservés aux échanges entre pairs/passerelles **`≥ 1 000–1 200 o`** qui ne seront pas redécoupés vers une radio 200 o.
  3. **Grosses ops `state` (> 200 o)** : garder nos deltas CRDT/`_mx` ≤ 200 o par conception ; isoler les gros objets sous des préfixes filtrés par mode feuille ; si un lien radio 200 o exige vraiment de passer > 200 o, utiliser un **décorateur de fragmentation sur ce `Transport` précis *sous* l'AEAD** (hors cœur).

### B5 — Décorateur de chiffrement de lien à 3 modes (`mx-crypto-link`, compatible `no_std`)
- **`Noise IK` *(défaut sur lien IP unicast)*** : modèle WireGuard — 1ᵉʳ paquet déjà chiffré, *Forward Secrecy* par paire en **1 RTT**, isolation stricte en cas de vol d'un autre nœud (+32–48 o au 1ᵉʳ paquet puis +20–24 o/trame).
- **`AEAD-PSK` rotatif *(mode 0-RTT radio contrainte / broadcast / unidirectionnel / MCU)*** : `key_id` (1–2 o) de rotation douce + `AES-256-GCM`/`XChaCha20-Poly1305` + compteur monotone (+20–24 o, **0 RTT**, fonctionne sur fenêtre de 5 s et en broadcast).
- **`External` *(opt-out explicite)*** : radio/VPN déjà chiffré (0 o, 0 RTT, tracé au démarrage).

### B6 — Unification de la console UX (`#144` fin T6) et du banc Docker Windows/WSL2 (`R-15` fin T9a)
- **Réutiliser l'architecture déjà cadrée dans `#144`** (`tools/mx-console/` hors workspace racine, zéro Node/npm, écoute `127.0.0.1`, **trace NDJSON unique**, export TOML rejouable de chaque clic, 4 vues + bascule Démo/Ingénierie + export Markdown `RESULTATS.md`).
- **3 ajustements validés** :
  1. **Avancer la Phase 2 (Docker) de T13 → T9a** dès que `redb` + `UDP/AEAD` + `matrix` tournent.
  2. **Contourner `R-15` (Windows/WSL2 sans `tc netem`)** par un **petit proxy/routeur chaos UDP en *userspace*** piloté par la même API HTTP/JSON en repli automatique (et `tc netem` sur Linux/CI en T13).
  3. Réattribuer le numéro de décision (ex-`D-106` déjà pris) au cadrage T6 et afficher en **Mode Démo** le palier de trame, le mode chiffrement et la classe matérielle des nœuds.

---

## 6. Technologies émergentes (2024–2026) — Synthèse de référence

| Tranche | Technologie émergente | Ce qu'on peut reprendre concrètement | Ce qu'on écarte |
|---|---|---|---|
| **T4 — CRDT** | **`dson` (Helsing, Rust Apache-2.0)** — $\delta$-CRDT sans tombstones via `CausalDotStore` ; **Loro Shallow Snapshots** ; **ConflictSync (mai 2025)** — pont delta-CRDT ↔ RIBLT. | Utiliser le DAG (`mx-dag`) comme contexte causal implicite (zéro tombstone sur le fil) ; *Shallow Snapshots* signés pour borner L-5 avec horizon de purge ; rejeu filtré type *Eg-walker* pour D-028. | Automerge/Loro en dépendance directe (formats incompatibles 196 o) ; cœur texte d'Eg-walker. |
| **T5 — Confiance & Accès** | **Keyhive *concap* (Ink & Switch)** — capacités convergentes en CRDT causal ; **Meadowcap (Willow'25)** — atténuation par préfixe ; **`frost-ed25519` v3.0.0 (RFC 9591)** audité fin 2026. | `AccessPolicy` par préfixe (style Meadowcap) stockée en registre causal convergent `_mx` (style Keyhive *concap*), jamais inline dans 200 o, avec révocation par horizon ; *k* votes asynchrones pour #90 (FROST hors-bande uniquement). | BeeKEM / DMLS en T5 (reporté T15) ; jetons Meadowcap inline ; expiration courte seule (cassée par L-4). |
| **T6 — Réconciliation** | **Rateless IBLT (MIT, SIGCOMM 2024, `riblt`)** : $\approx 1,35\,d$ symboles, **1 RTT**, résilient pertes (~4–7 symboles/trame 200 o) ; **Willow'25 RBSR 3D + `LCMUX`** (crédits tampon). | Benchmarker RBSR maison vs Rateless IBLT sur scénario **forte latence (RTT 2–5 s) + 30 % perte** ; segmenter RBSR par `(priorité/préfixe, HLC)` ; crédits de trames façon `LCMUX` pour borner L-13/L-15. | MST / Prolly Trees ; `negentropy` en prod (reste oracle de test). |
| **T6 / T8 / T10 — Transport & Codage** | **`rlnc` (Rust SIMD, fenêtre glissante + recodage relais)** ; **Zenoh 1.x** (batching manuel, `zenoh-pico` peer unicast) ; **`hardy-bpv7`** (Rust `no_std`, RFC 9171). | Comparer **RLNC glissant** ($K \le 16$) contre RaptorQ en T6/T10 ; batching manuel Zenoh pour `Routine` uniquement en T8 ; `hardy-bpv7` en futur adaptateur DTN. | Reticulum en dépendance (licence non-OSI) ; BPv7 comme cœur. |

---

## 7. Séquencement du plan, Technologies T6+ et UX de simulation / Docker *(Étape 5)*

### 7.1 Réordonnancement du plan : sortir de l'effet tunnel
Au lieu d'attendre la 10ᵉ tranche (`T11` bloquant `T7`, `T8`, `T9`), on scinde en **deux paliers** :
- **Palier 1 — MVP déployable (vrai nœud persistant + réseau réel dès la 7ᵉ–8ᵉ tranche)** :
  1. **Revue d'architecture post-T3** : correctifs ciblés (2A `_mx` sans DAG + clés d'ancre compressées, 2C index `Store` avec implémentation par défaut, amorce `no_std + alloc`, rejeu mesure T3 forme 3 sur store pré-rempli) + **spike lecture seule Q-2b HYDRIS (1–2 h)**.
  2. **T4 (`mx-crdt` + L-4)** : CRDT hybride (*Pure Op-Based* sur DAG + état matérialisé borné), levée du rejet dur HLC sur `state`/`_mx` (`max_clock_pull`, priorité DAG), `fold_heads` CBOR neutre, recalcul D-028.
  3. **T5 (`mx-sched` + `mx-custody` + `AccessPolicy` + gouvernance)** : priorités strictes + trames composites (*piggybacking*), garde `StaticPolicy` (+ gardien repli, accusés groupés), seuil admin asymétrique *k* votes asynchrones (#90), `AccessPolicy` par préfixe dans `_mx`, preuve transmissible d'équivoque + plafond 8–16 têtes (#89), budget `ParentsRequest` via `mx-sched` (L-13), mode feuille (`leaf`) + budget vérifs Ed25519/Tick.
  4. **T6 (`mx-sync` + `mx-sim` + `mx-metrics`)** : **chiffre clé #2** (RBSR maison vs `NaiveHeads` + benchmark **Rateless IBLT** sur scénario forte latence RTT 2–5 s + 30 % perte), scénarios TOML, perte définitive d'un nœud terrain, critère FEC (D-067), **UX de simulation Palier 1**. **RLNC sorti du chemin critique de T6** (gardé pour T10 si déclenchée).
  5. **T7a (`mx-store-redb` sans `ScoredPolicy`, quotas & horizon de purge) ∥ T8 (`mx-transport-udp` + décorateur AEAD opt-out, et `mx-transport-zenoh`)**.
  6. **T9a (`matrix` + export JSON métriques + `mx-adapter-cot` XML/TAK Protobuf v2 + démo générique + banc Docker interactif UX Palier 2)**.
- **Palier 2 — v1.5 / Avancé & Recherche** :
  - **T11 (`mx-link` : SWIM, phi accrual, ETX, multi-liens, estimation horloge médiane optionnelle, `ScoredPolicy`, Chiffre clé #3)** → **T10 (FEC RaptorQ / RLNC glissant, conditionnelle D-067)** → **T13 (banc `bench/` complet & mesures d'écarts `mx-sim` vs réel)** → **T14 (mesure HYDRIS si Q-2b validé)** → **T15 (Finition, sécurité, chiffrement E2E DCGKA/BeeKEM v2)**.
- **Discipline** : **reconduire l'esprit du moratoire outillage `D-110` (échu au gel v1 `#88`) par une nouvelle `D-NNN`** pendant T4–T6 (seul ajout CI autorisé : `cargo check --no-default-features` pour `no_std`).

### 7.2 Transport réel (T8) et Vitrine v1 (T9a)
- **Transport T8** : **`mx-transport-udp` minimal + décorateur de chiffrement de lien AEAD (opt-out)** en premier transport réel léger (~300–500 lignes, zéro `tokio`/`unstable`, ~48 o d'en-tête, universel sur Wi-Fi/4G/Starlink/MANET IP et Classe 1 ARM), en complément de **`mx-transport-zenoh`** (pont ROS 2 / robotique / HYDRIS).
- **Vitrine v1** : **spike lecture seule Q-2b HYDRIS avant T4** pour éviter toute mauvaise surprise tardive ; dans tous les cas, **`mx-adapter-cot` (XML + TAK Protobuf v2) + démo générique JSON/KV** servent de vitrine v1 universelle non bloquée par Project Q.

### 7.3 Feuille de route UX de simulation & banc Docker (unifiée avec `#144` dès T6 et T9a)
Dans le plan d'origine, les conteneurs Docker (`bench/`) n'arrivaient qu'en **T13** et la console locale `#144` (`tools/mx-console/`) restait à planifier. Avec le nouveau séquencement (et l'unification §5bis B6), on livre **`tools/mx-console/`** en **2 paliers beaucoup plus tôt** :

| Palier UX | Quand ? | Comment ça marche | Ce que vous voyez & manipulez |
|---|---|---|---|
| **UX Palier 1 — Rejeu visuel `mx-sim` (`tools/mx-console/` Phase 1)** | **Fin T6** *(aucun Docker requis, instantané)* | `mx-sim` exporte une **trace NDJSON unique** (`t`, état des liens, trames par priorité, états CRDT, gardiens, métriques) lue par `tools/mx-console/` (serveur Rust local `127.0.0.1`, zéro Node/npm, export TOML rejouable et bascule Démo/Ingénierie, `#144`). | Graphe des nœuds, liens verts/dégradés/coupés, paquets `Flash` vs `Routine` animés, jauge de convergence CRDT, courbes d'octets (RBSR vs `NaiveHeads` vs RIBLT), **curseur de temps rejouable au milliseconde près**. |
| **UX Palier 2 — Banc Docker interactif temps réel (`tools/mx-console/` Phase 2)** | **Fin T9a** *(avance partielle de T13, dès que `redb` + `UDP/AEAD` + `matrix` tournent)* | **5 conteneurs Docker** (chacun exécutant un vrai binaire `mx-node` + petit endpoint HTTP/JSON d'observation et d'injection) + **dégradation réseau** (`tc netem` sur Linux, **ET** proxy/chaos userspace pour contourner le risque **R-15** sous Windows/Docker Desktop/WSL2) + **`tools/mx-console/` en mode temps réel**. | État live de chaque conteneur (journal, CRDT fusionné, files `Flash`/`Routine`, gardiens) ; boutons interactifs pour **écrire une `obs`/`state`/`Flash`**, **couper ou dégrader un lien** (1 kbit/s, 30 % perte, 2 s RTT), **tuer un conteneur** (perte de nœud), **révoquer une clé** et observer la reconvergence en direct. |

---

## 8. Checklist à re-challenger par session (revue post-T3 & `/grill-with-docs` T4, T5, T6+)

### A. Clôture T3 (FAITE : PRD `#152` fermé, PR `#202`/`#203`) & 1ʳᵉ revue d'architecture (`/improve-codebase-architecture`)
- [x] Clôturer T3 (`cargo mutants`, `/retro`, rejeu mesures PR `#202`, vulgarisation PR `#203`, fermeture PRD `#152`).
- [ ] **Spike lecture seule Q-2b HYDRIS** (1–2 h) pour vérifier l'API actuelle, les tailles de payloads réelles et la fédération/CoT native.
- [x] Trier les 7 issues `Outillage` issues de la rétro (`#201`, `#204`–`#210`) dans l'esprit du moratoire `D-110` (échu au gel `#88` ; `#205` et `#201` gardées actives, le reste en backlog).
- [ ] Re-challenger et ouvrir les issues ciblées de revue post-T3 :
  - Requalification en **gel de travail (`v1-rc`) jusqu'à T9a** (§5bis) ;
  - `_mx` sans DAG (`parents = []`) + clés d'ancre dans `author_candidates` (§2A) ;
  - Enrichissement `mx-ports::Store` via D-051 (`ops_by_prefix`, `entity_ops`, `entities_by_author` avec fallback par défaut + vrais index dans `mx-store-mem`) (§2C) ;
  - Correctifs chemin chaud `mx-engine` (`engine.rs:866`, `833`, `811` — recul PR `#202`) + rejeu mesure T3 en forme compressée 3 sur store de 10k ops (§B3) ;
  - Vérification `#![no_std]` + `alloc` sur le cœur + garde-fou CI `--no-default-features` (§4.5) ;
  - Mise à jour `docs/SECURITE.md` (D-064), `docs/PLAN.md` (réordonnancement MVP avant T11 + 3 paliers + UX `#144` T6/T9a) et exemple civil dans `docs/ARCHITECTURE.md` / `UNDERSTANDING.md`.

### B. Questions à re-challenger au `/grill-with-docs` T4
- [ ] Lever `DriftExceeded` sur `state`/`_mx` (`max_clock_pull`, priorité DAG sur LWW, fenêtre large sur `obs`, horizon admin sur dernier HLC observé) (§2B).
- [ ] Valider le **CRDT Hybride** (*Pure Op-Based* sur DAG + état matérialisé borné en RAM + `fold_heads` CBOR neutre `null`/`[]`) et la règle **L-5 vs D-028** (horizon de purge/snapshot T7 borne la rétroactivité) (§4.1).
- [ ] Fermer `#211` : **`RetryLimit = 8` par défaut + backoff/jitter** (`3` sur MCU Classe 0) (§B2).
- [ ] Ajouter un benchmark cible contrainte (ARM/CPU bridé) dans `docs/RESULTATS.md` (§4.5).

### C. Questions à re-challenger au `/grill-with-docs` T5
- [ ] Valider les **trames composites (*piggybacking*)** + **`NameHint` auto-certifiant (~52 o)** dans `FORMAT §11` + `LinkUp` sync `_mx` en `Flash` + `unverified` par classe de nœud (§3.4, §B1).
- [ ] Valider le **seuil admin asymétrique** (1 admin pour nœud terrain ; *k* votes asynchrones pour admin / horizon 0 massif ; règle du *k*-ième plus petit horizon ; zéro FROST dans le cœur) (§4.2).
- [ ] Spécifier l'entité `_mx` pour **`AccessPolicy` par préfixe** (style Meadowcap + Keyhive *concap*) + mode statique pour tests (§4.3).
- [ ] Valider la garde `StaticPolicy` (+ gardien opportuniste de repli, accusés groupés en préfixes 8–16 o), la **bascule de voisin** sur `ParentsRequest`, le **mode feuille (`leaf`)** + **budget vérifs Ed25519/Tick** (§4.5), la **preuve transmissible d'équivoque + plafond 8–16 têtes** (#89) et le **budget `ParentsRequest` via `mx-sched`** (L-13) (§4.4, §B2).
- [ ] Confirmer la règle multi-sauts : trames composites d'ops unitaires forme 3 pour le trafic mixte, lots Merkle réservés au backbone ≥ `1 000–1 200 o`, pas de fragmentation dans le cœur (§B4).

### D. Questions à re-challenger aux `/grill-with-docs` T6, T7a/T8 et T9a
- [ ] **T6** : RBSR maison vs benchmark **Rateless IBLT** sur forte latence (RTT 2–5 s) + 30 % perte ; crédits de tampon `LCMUX` ; **`tools/mx-console/` (`#144`) Phase 1** (trace NDJSON, export TOML, Mode Démo/Ingénierie) ; sortie de RLNC du chemin critique T6 (§6, §7.1, §B6).
- [ ] **T7a / T8** : `mx-store-redb` sans `ScoredPolicy` (reporté en T11) avec index natifs sur disque (`ops_by_prefix`, `entity_ops`, `entities_by_author`) et horizon de purge ; **`mx-transport-udp` + `mx-crypto-link` 3 modes (`Noise IK` / `AEAD-PSK` 0-RTT / `External` opt-out)** en complément de `mx-transport-zenoh` (§1.4, §7.2, §B5).
- [ ] **T9a** : `matrix` + `mx-adapter-cot` (XML **et** TAK Protobuf v2) + démo générique + **`tools/mx-console/` Phase 2 avancée sur 5 conteneurs Docker** avec proxy chaos UDP *userspace* de repli sous Windows/WSL2 (`R-15`) (§1.5, §7.3, §B6).
