# Brief v2 — Brique de synchronisation et de confiance

> Texte d'origine de l'utilisateur, daté du 25 nov. 2026, consigné tel quel le 26 nov. 2026.
> Il remplace un brief v1 (`claude/prompt-claude-code-noyau-matrice.md`) qui n'est pas dans
> le dépôt. Le plan de la tranche 0 a été écrit sans reprendre plusieurs éléments de ce
> brief : l'écart est instruit par `docs/questions/04.md`. Ce document est une référence,
> pas une décision : en cas de conflit, `docs/DECISIONS.md` fait foi.

---

## Architecture cible (référence pour tous les prompts)

### Principes
1. **Hexagonale (ports et adaptateurs)** : le cœur ne dépend d'aucun réseau, stockage ou plateforme. Tout ce qui est remplaçable passe par un trait.
2. **Une crate par responsabilité**, compilable et testable seule. Fonctions optionnelles derrière des *features* Cargo.
3. **Simulation déterministe d'abord** : un transport en mémoire avec horloge simulée, pertes et partitions rejouables par graine. Le réseau réel (Zenoh, netem) vient ensuite.
4. **Mesurer tôt** : chaque étape produit ses chiffres (octets, temps), comparés à une ligne de base naïve.
5. **Format de fil versionné** : chaque enveloppe commence par un octet de version.
6. **Intégration facile** : une crate façade `matrix` avec une API stable et un `NodeBuilder` piloté par configuration TOML. Les intégrations (HYDRIS, CoT) sont des crates séparées.

### Crates
```
crates/
  matrix-core/       types (Name, OpId, Hlc, Class, Priority), CBOR canonique, BLAKE3, erreurs
  matrix-crypto/     traits Signer/Verifier, Ed25519, signature par lots (arbre de Merkle),
                     vérification groupée, registre de clés, révocations
  matrix-log/        DAG d'opérations, trait Store (impl. mémoire + redb), parents en attente, têtes
  matrix-crdt/       CRDT par deltas : LWW-register (obs), OR-map + OR-set (etat)
  matrix-reconcile/  trait Reconciler ; impl. naïve (ligne de base) + réconciliation par plages
  matrix-link/       supervision des liens : phi accrual, métriques (pertes, RTT, débit, ETX),
                     détection lien coupé / nœud perdu / partition
  matrix-sched/      files par lien et par priorité (DRR + vieillissement), fusion des obs,
                     contre-pression, choix du lien par classe
  matrix-fec/        (feature) trait Codec + impl. RaptorQ
  matrix-custody/    politique de garde : réplication k par classe, accusés, quotas, purge
  matrix-transport/  trait Transport ; impl. sim (mémoire, déterministe) + impl. Zenoh
  matrix-metrics/    compteurs et export (JSON + Prometheus en option)
  matrix-node/       assemblage : NodeBuilder, config TOML, boucle d'exécution, API locale
  matrix/            façade publique : réexporte l'API stable
integrations/
  matrix-hydris/     plugin natif HYDRIS (Rust, liaisons proto/rust)
  matrix-cot/        adaptateur Cursor-on-Target
sim/                 scénarios de simulation déterministe (topologies, coupures, charges)
bench/               Docker Compose + profils tc netem + scripts de mesure
docs/                PLAN.md, ARCHITECTURE.md, DECISIONS.md, RESULTATS.md, INTEGRATION.md
```

### Traits clés (ports)
| Trait | Rôle | Implémentations |
|---|---|---|
| `Store` | persistance du journal | `MemStore`, `RedbStore` |
| `Signer` / `Verifier` | signature, vérification, lots | Ed25519 (+ Merkle) |
| `Transport` | envoi / réception par lien, état des liens | `SimTransport`, `ZenohTransport` |
| `Reconciler` | calcul de la différence entre deux nœuds | `NaiveHeads`, `RangeReconciler` |
| `Scheduler` | ordre et lien d'envoi | `DrrScheduler` |
| `Codec` | correction d'erreurs | `Identity`, `RaptorQ` |
| `CustodyPolicy` | qui garde quoi | `StaticPolicy`, `ScoredPolicy` |
| `Adapter` | format externe ↔ opérations | HYDRIS, CoT |

### Flux d'une opération
`Adapter` → `matrix-node` (crée l'opération, HLC, signe) → `matrix-log` (vérifie, stocke) → `matrix-crdt` (applique) → `matrix-sched` (file par priorité et par lien) → `matrix-fec` (option) → `Transport`.
En réception : chemin inverse, avec vérification de signature avant toute application. Après reconnexion : `matrix-reconcile` calcule ce qui manque, qui repasse par l'ordonnanceur.

---

## Prompt 0 — Contexte

```
Tu construis un prototype open source (Apache 2.0) d'une brique de synchronisation et de
confiance pour réseaux maillés dégradés (coupés, intermittents, à faible débit), destinée à
s'intégrer sous HYDRIS (Project Q) comme plugin natif. C'est un projet de recherche sur
l'infrastructure de données : aucune logique de contrôle d'armes ou de décision d'engagement.
La classe `ordre` reste une interface vide.

Fondations :
- Nom unique par donnée : /theatre/cellule/classe/type/id (clé Zenoh = identifiant d'entité).
- Journal d'opérations en DAG : {version, id, parents[hash], hlc, auteur, classe, priorité,
  payload}, CBOR déterministe (RFC 8949 §4.2), BLAKE3, Ed25519 ; signature par lots possible
  (racine de Merkle signée).
- Identité Ed25519 par nœud.
- Trois classes : obs (dernière valeur, perte acceptable, fusionnable), etat (CRDT par deltas,
  jamais perdu), ordre (vide).
- Priorités : Flash > Immediate > Routine.

Architecture : voir docs/ARCHITECTURE.md (hexagonale, une crate par responsabilité, traits
Store/Signer/Transport/Reconciler/Scheduler/Codec/CustodyPolicy/Adapter, façade `matrix`).

Règles :
- Rust édition 2021, workspace Cargo, `cargo clippy -D warnings` et `cargo fmt` propres,
  `#![forbid(unsafe_code)]` sauf justification dans DECISIONS.md.
- Code et identifiants en anglais, documentation en français.
- Aucune crypto maison : uniquement l'assemblage de primitives éprouvées.
- Le cœur ne dépend jamais de Zenoh, d'HYDRIS ni d'un stockage précis.
- Chaque étape : tests verts (unitaires + proptest quand pertinent), un commit, un résumé
  en 5 lignes (fait / reste / chiffres mesurés / risques / décision à valider).
- Toute décision structurante va dans docs/DECISIONS.md avec l'alternative écartée.
- Si un choix imposé est mauvais (perf, maturité d'une crate), dis-le et propose mieux au
  lieu de contourner en silence.
- Arrête-toi à la fin de chaque étape et attends ma validation.
```

## Prompt 1 — Plan et squelette

```
Étape 1. Crée le workspace avec toutes les crates de l'architecture (vides mais compilables),
les traits clés avec leur documentation, et :
- docs/PLAN.md : découpage, risques, choix de crates justifiés (ciborium ou encodeur canonique
  maison, blake3, ed25519-dalek avec vérification groupée, rs_merkle ou équivalent, redb,
  zenoh, raptorq, negentropy ou implémentation propre de la réconciliation par plages).
- docs/ARCHITECTURE.md : schéma des crates, flux d'une opération, traits.
- docs/INTEGRATION.md : comment un tiers intègre la brique (NodeBuilder, config TOML, Adapter).
- CI locale : script qui lance fmt, clippy, tests.
Critère : `cargo build --workspace` et `cargo test --workspace` passent. N'écris pas encore
de logique métier. Arrête-toi pour validation.
```

## Prompt 2 — Cœur et cryptographie (+ première mesure)

```
Étape 2. Implémente matrix-core et matrix-crypto.
- Types : Name (validation du chemin), Hlc (horloge logique hybride), Class, Priority, Op,
  Envelope versionnée.
- CBOR canonique : même valeur → mêmes octets quel que soit l'ordre d'insertion (proptest).
- BLAKE3 pour l'identifiant d'opération.
- Ed25519 : signature unitaire, vérification groupée, signature par lots (racine de Merkle
  signée + preuve d'inclusion par opération).
- Registre de clés : nœuds autorisés, révocation (une révocation est elle-même une opération).
Mesure (écris dans docs/RESULTATS.md) : surcoût en octets par opération (en-tête + hachages
+ signature) pour des payloads de 32, 64, 256 octets, avec signature unitaire et par lots
N = 1, 10, 50. C'est le premier chiffre clé : s'il est mauvais, dis-le.
```

## Prompt 3 — Journal (DAG) et stockage

```
Étape 3. Implémente matrix-log.
- Trait Store + MemStore + RedbStore.
- Insertion : rejet si signature invalide ou auteur révoqué, ignoré si doublon, mise en
  attente si parents inconnus (libérée à l'arrivée des parents).
- Calcul des têtes, parcours par plage HLC, export des opérations manquantes.
- Tests : DAG construit dans des ordres aléatoires → même ensemble et mêmes têtes (proptest).
Mesure : débit d'insertion et de vérification (ops/s) sur une machine de référence,
avec et sans vérification groupée.
```

## Prompt 4 — CRDT par deltas

```
Étape 4. Implémente matrix-crdt.
- LWW-register sur HLC pour obs.
- OR-map + OR-set en mode deltas pour etat (on n'émet que le delta).
- Interface vide pour ordre.
- Tests de convergence : mêmes opérations dans des ordres aléatoires, avec doublons →
  même état (proptest).
Mesure : taille d'un delta par rapport à l'état complet sur un jeu de 1 000 entités.
```

## Prompt 5 — Transport simulé et simulateur déterministe

```
Étape 5. Implémente SimTransport et le dossier sim/.
- Réseau en mémoire : nœuds, plusieurs liens par paire, chacun avec débit, latence, taux de
  perte et fenêtres de disponibilité ; horloge simulée ; tout est rejouable par graine.
- Scénarios en fichiers : topologie (station sol, relais, nœuds terrain), charge par classe,
  coupures programmées (lien, nœud, partition).
- matrix-node minimal : un nœud = identité + journal + CRDT + transport, assemblé par
  NodeBuilder.
- Synchronisation naïve (ligne de base) : diffusion de chaque opération + échange des têtes à
  la reconnexion.
Test : 3 nœuds, partition 10 min simulées, écritures des deux côtés, réunion → états
identiques. Mesure : octets et temps de reconvergence de la ligne de base.
```

## Prompt 6 — Réconciliation performante

```
Étape 6. Implémente matrix-reconcile.
- Trait Reconciler ; NaiveHeads (ligne de base) ; RangeReconciler (réconciliation par plages
  sur l'ordre (hlc, id), à la manière de Negentropy).
- Rattrapage par priorité : les opérations Flash manquantes passent en premier.
- Option à évaluer : Rateless IBLT ; documente le choix dans DECISIONS.md.
Mesure dans le simulateur, pour des journaux de 10k, 100k, 1M opérations et des différences
de 0,1 %, 1 %, 10 % : octets échangés et nombre d'allers-retours, Naive vs Range.
C'est le deuxième chiffre clé du projet.
```

## Prompt 7 — Supervision des liens et ordonnanceur multi-liens

```
Étape 7. Implémente matrix-link et matrix-sched.
- matrix-link : signaux de vie adaptatifs, détecteur phi accrual, métriques par lien (pertes,
  RTT, débit estimé, ETX), classification lien coupé / nœud perdu / partition (sondes
  indirectes à la SWIM). L'état des liens est publié comme opération etat.
- matrix-sched : une file par lien ; Deficit Round Robin par priorité avec vieillissement ;
  fusion des obs (dernière valeur) dans la file ; contre-pression selon le débit estimé ;
  politique de choix du lien par classe (Flash sur le lien le plus fiable, éventuellement
  doublé ; rattrapage sur le lien le plus rapide).
Mesures (simulateur, topologie à 5 nœuds et liens hétérogènes) : temps de détection d'une
coupure, délai de livraison p50/p99 des Flash sous charge, octets économisés par la fusion.
```

## Prompt 8 — Transport Zenoh et banc réseau réel

```
Étape 8. Implémente ZenohTransport et bench/.
- Correspondance classes/priorités → priorités et contrôle de congestion Zenoh (drop pour
  obs, block pour etat) ; test des liens TCP, UDP et QUIC ; option multilink.
- bench/ : 5 nœuds en conteneurs, plusieurs interfaces par nœud, profils tc netem (nominal ;
  dégradé 20 kbit/s, 300 ms, 5 % ; coupure 10 min ; liens qui battent), scripts qui
  reproduisent les scénarios du simulateur.
Mesures : comparer simulateur et banc réel sur les mêmes scénarios ; écarts expliqués dans
RESULTATS.md.
```

## Prompt 9 — Correction d'erreurs (feature `fec`)

```
Étape 9. Implémente matrix-fec derrière la feature `fec`.
- Trait Codec ; Identity ; RaptorQ (crate raptorq) appliqué par lot de trames sur les liens
  à pertes, avec taux de redondance adaptatif selon la perte mesurée par matrix-link.
- Évalue (sans l'implémenter si trop immature) le codage réseau linéaire aléatoire (RLNC)
  pour la diffusion ; conclusion dans DECISIONS.md.
Mesure : débit utile et délai à 5 %, 10 %, 20 % de pertes, avec et sans FEC.
```

## Prompt 10 — Nœuds de garde

```
Étape 10. Implémente matrix-custody.
- Politique : facteur de réplication k par classe ; score des nœuds de garde (centralité,
  stabilité des liens, stockage, rôle déclaré) ; accusés de garde ; une opération est
  « sécurisée » quand k gardiens l'ont confirmée.
- Quotas et purge : obs périmées d'abord, puis Routine ancienne ; jamais un etat non
  sécurisé.
Test : perte définitive d'un nœud terrain après écriture → aucune donnée etat perdue.
Mesure : coût en octets de la réplication selon k.
```

## Prompt 11 — Intégration HYDRIS

```
Étape 11. Implémente integrations/matrix-hydris (plugin natif Rust).
- Connexion via HYDRIS_SERVER / HYDRIS_TOKEN, liaisons proto/rust, modèle plugins/ros2.
- Lecture : WatchEntities en mode diff → opérations signées. On signe les octets protobuf tels
  qu'émis, dans une enveloppe CBOR (protobuf n'est pas canonique).
- Écriture : entités reçues des autres nœuds → Push. Attention : seul le builtin federation
  peut écrire un Controller.Node étranger (engine/world.go). Utilise Controller.origin et
  documente précisément le point d'extension à demander à Project Q.
- Désactiver ou encadrer la fédération intégrée pour éviter les doubles synchronisations.
Mesure : 2 puis 3 instances HYDRIS, coupure de 10 min ; pertes et reconvergence avec la
fédération HYDRIS seule vs avec la brique. C'est le chiffre à montrer à Project Q.
```

## Prompt 12 — Adaptateur CoT, façade et finition

```
Étape 12.
- integrations/matrix-cot : XML Cursor-on-Target → opérations obs, avec jeux de test.
- Crate façade `matrix` : API publique stable et documentée (NodeBuilder, config TOML,
  Adapter), exemples dans examples/, rustdoc complète.
- docs/INTEGRATION.md finalisé : intégrer la brique en moins d'une heure.
- docs/RESULTATS.md : tableau de synthèse de toutes les mesures, lignes de base comprises.
- Revue de sécurité : liste des menaces traitées et non traitées (gestion des clés en
  conditions réelles, métadonnées, nœud capturé).
```

---

## Hors périmètre (phases suivantes, laisser des points d'extension propres)
Chiffrement de bout en bout (HPKE, MLS via openmls), Bundle Protocol et mules de données, valeur de l'information, cryptographie post-quantique hybride, classe `ordre`, WebAssembly, homologation.

## Les quatre chiffres qui comptent
1. Surcoût en octets par opération (étape 2).
2. Octets de rattrapage, réconciliation par plages vs naïve (étape 6).
3. Délai des Flash sous charge sur liens hétérogènes (étape 7).
4. Pertes et reconvergence HYDRIS seul vs avec la brique (étape 11).
