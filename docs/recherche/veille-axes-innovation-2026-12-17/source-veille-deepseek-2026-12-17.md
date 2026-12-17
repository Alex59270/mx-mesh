# Axes de recherche et problèmes ouverts — Réseaux dégradés et synchronisation de données

**Statut :** Document de veille technique
**Objet :** Cartographie des problèmes non résolus dans le domaine des réseaux intermittents, de la synchronisation de données et des systèmes distribués contraints.
**Portée :** Brique logicielle uniquement. Aucune application opérationnelle.
**Usage :** Référence interne pour identifier des pistes d'innovation.

---

## 1. Contexte

Les systèmes distribués modernes reposent sur trois hypothèses implicites : une connectivité IP quasi permanente, des paquets de plusieurs kilo-octets, et un serveur central joignable. Dans les environnements où ces hypothèses s'effondrent (débits très faibles, pertes élevées, coupures prolongées, absence de synchronisation temporelle, hétérogénéité matérielle), de nombreux problèmes restent ouverts.

Ce document recense ces problèmes par axe thématique. Il ne propose pas de solution — il identifie les verrous techniques qui pourraient faire l'objet d'une innovation.

---

## 2. Sécurité et confiance en environnement contraint

### 2.1 Transition post-quantique sous contrainte de taille

**Problème :** Les algorithmes post-quantiques (ML-KEM, ML-DSA, FN-DSA) ont des tailles de clés et de chiffrés significativement plus grandes que les algorithmes classiques. Sur des liens à faible MTU, cela provoque fragmentation, surcoût de transport et consommation énergétique accrue.

**Question ouverte :** Comment concevoir des mécanismes d'échange de clés et de signature post-quantiques qui restent compatibles avec des trames de quelques centaines d'octets, sans fragmentation ni surcoût prohibitif ?

**Pistes :** algorithmes à base de codes ou de hachages, signatures agrégées, échanges de clés en plusieurs tours bornés, compression de clés publiques.

**Références :**
- **IETF draft-ietf-pquip-pqc-hsm-constrained** — « Adapting Constrained Devices for Post-Quantum Cryptography » (2025). Fournit les tailles exactes : ML-KEM-768 (clé publique 1568 o), ML-DSA (signature 666 o), FN-DSA, SLH-DSA, comparées à X25519 (32 o) et Ed25519 (64 o). Documente les schémas de signature à base de hachage (HSS-LMS, XMSS) comme candidats pour les dispositifs contraints, avec l'état de l'art sur la gestion d'état et les mises à jour firmware post-quantiques. **Source ouverte, non sensible.** [reference:0][reference:1]

### 2.2 Zero Trust sans connectivité permanente

**Problème :** Les architectures Zero Trust supposent une vérification continue auprès d'une autorité centrale. En cas de coupure, la vérification de confiance devient un point de défaillance unique.

**Question ouverte :** Comment concevoir un modèle de confiance qui reste vérifiable hors ligne, avec des preuves locales, et qui se resynchronise automatiquement au retour de la connectivité ?

**Pistes :** attestations signées localement, chaînes de confiance bornées, jetons de confiance à durée de vie explicite, révocation par horizon temporel.

### 2.3 Révocation hors ligne

**Problème :** Les mécanismes classiques de révocation (CRL, OCSP) supposent une autorité joignable. Dans un réseau partitionné, une clé compromise reste valide jusqu'à la reconnexion.

**Question ouverte :** Comment révoquer une clé compromise dans un réseau où aucun serveur central n'est joignable, tout en préservant les données légitimes écrites avant la compromission ?

**Pistes :** horizon de révocation (les opérations antérieures à une date restent valides, les postérieures sont rejetées), preuves d'équivoque, seuils de révocation distribués.

**Références :**
- **Survey on key management in mobile ad hoc networks** (Semantic Scholar) — Documente explicitement que « les réseaux ad hoc n'ont pas d'accès en ligne aux autorités de confiance » et que la révocation de certificats est « l'un des problèmes de sécurité difficiles » dans ces environnements. Passe en revue les modèles de confiance hiérarchiques (TTP hors ligne, AC partiellement distribuée, AC entièrement distribuée), les modèles web-of-trust, et les schémas de révocation par accusations locales (liste de révocation locale par nœud, seuil d'accusations). **Source académique ouverte, non sensible.** [reference:2][reference:3][reference:4][reference:5]

---

## 3. Intelligence et adaptabilité des réseaux

### 3.1 Routage DTN sous incertitude

**Problème :** La prédiction du prochain nœud de relais reste largement heuristique. La plupart des protocoles utilisent des métriques ad-hoc (fréquence de contact, historique) sans modèle mathématique complet.

**Question ouverte :** Comment modéliser simultanément l'intervalle entre contacts et la durée de contact, sachant qu'une livraison réussie nécessite une rencontre d'une durée suffisante ? Comment généraliser ces modèles à des topologies changeantes ?

**Pistes :** graphes de contact stochastiques, processus de décision markoviens, apprentissage par renforcement léger, modèles de contact à loi conjointe (existence, début, fin, capacité).

**Références :**
- **Stochastic Contact Graphs: Rethinking the Contact Plan for the 6G Space–Air–Ground Continuum** (IEEE, novembre 2026) — Généralise le plan de contact déterministe en un graphe où chaque contact porte une **loi conjointe** sur son existence, son début, sa fin et sa capacité, avec des dépendances intra- et inter-contacts. Formule le routage comme un problème de **livraison sous contrainte de probabilité** (chance-constrained deliver-by-deadline). Résultats : réduction de 28,7 % du taux de violation de deadline sur un relais à deux sauts, passage de 37 % à 8 % sur des routes de 5 à 15 sauts, et garantie de capacité avec 2,5× moins de capacité réservée. **Source académique ouverte, non sensible.** [reference:6]
- **The Evolution of Uncertainty-Aware DTN Routing: MISSION-Driven Advances** (Fraire et al., Inria/INSA Lyon, Saarland, Twente) — Synthèse de l'évolution du routage DTN conscient de l'incertitude, avec une taxonomie multidimensionnelle (hypothèses d'incertitude, stratégies de réplication, techniques de résolution, modèles de défaillance, sémantique de communication). Identifie les lacunes persistantes entre fidélité de modélisation et déployabilité, et les directions ouvertes : optimisation multi-objectifs (probabilité de livraison, délai, énergie, coût de calcul), adaptation en ligne sous contraintes de ressources. **Source académique ouverte, non sensible.** [reference:7][reference:8]
- **Probabilistic DTN routing under exponential and Pareto contact models** (Tuan Le, Ad Hoc Networks, 2026) — Modélise le routage multi-copie sous incertitude des contacts comme un processus de décision markovien distribué. **Source académique ouverte, non sensible.** [reference:9]

### 3.2 Apprentissage par renforcement sous contrainte

**Problème :** Le RL est exploré pour le routage dans les réseaux intermittents, mais les défis ouverts incluent la robustesse face aux interférences, la généralisation des modèles, et le coût de calcul sur nœuds contraints.

**Question ouverte :** Comment concevoir des politiques de routage apprises qui restent stables sous distribution changeante, avec un coût de calcul compatible avec des nœuds à ressources limitées ?

**Pistes :** RL hors ligne, distillation de politiques, modèles légers (arbres de décision, règles), apprentissage fédéré.

**Références :** Voir la synthèse MISSION ci-dessus, qui couvre les méthodes d'apprentissage (RL, Q-learning) dans sa taxonomie. [reference:10]

### 3.3 Communication sémantique

**Problème :** L'idée de transmettre le « sens » plutôt que les bits est séduisante, mais il n'existe pas de KPI sémantiques standardisés ni de métriques de fidélité universellement acceptées. Le surcoût de calcul en périphérie reste un obstacle.

**Question ouverte :** Comment définir des métriques de fidélité sémantique qui soient mesurables, reproductibles, et compatibles avec des nœuds contraints ?

**Pistes :** métriques de tâche (task-oriented), auto-encodeurs légers, quantification sémantique.

---

## 4. Cohérence et fiabilité des données

### 4.1 CRDT et hétérogénéité

**Problème :** Les CRDT garantissent la convergence des données, mais pas la cohérence métier. Ils ne peuvent pas, par exemple, empêcher un solde de stock de devenir négatif ou juger si une modification concurrente est autorisée d'un point de vue applicatif.

**Question ouverte :** Comment concevoir des structures de données répliquées qui, au-delà de la convergence, appliquent des invariants métier ou signalent des conflits sémantiques, même en l'absence de coordination centrale ?

**Pistes :** CRDT avec invariants, vérification de propriétés locales, conflits explicites plutôt que résolution silencieuse.

**Références :**
- **LoRe: A Programming Model for Verifiably Safe Local-first Software** (ACM TOPLAS, 2024) — Traite explicitement le « problème des invariants » : les CRDT standard excellent à la convergence structurelle mais échouent à faire respecter la validité sémantique (par exemple, empêcher un stock négatif lors d'achats hors ligne concurrents). Propose un modèle de programmation réactif qui garantit par construction 9 des 12 conditions de cohérence de TPC-C, et traite les 3 restantes par des invariants en logique du premier ordre. **Source académique ouverte, non sensible.** [reference:11][reference:12]
- **Standard CRDTs et « Invariant Problem »** (Zenodo) — Documente le phénomène : « les CRDT standard excellent à la convergence structurelle mais échouent à faire respecter la validité sémantique ». Discute des scénarios de commerce électronique (pré-allocation de droits de stock, verrouillage hors ligne) et de la nécessité d'une résolution de conflits explicite (« Conflict Inbox ») plutôt qu'une résolution silencieuse (LWW). **Source académique ouverte, non sensible.** [reference:13][reference:14]

### 4.2 Croissance des métadonnées CRDT

**Problème :** Les CRDT basés sur l'état voient leur taille croître avec le nombre de réplicas. Les CRDT basés sur les opérations accumulent des opérations non livrées en cas de partition longue. Le ramasse-miettes (GC) des métadonnées est un défi majeur, car il nécessite une coordination plus forte entre des réplicas qui peuvent disparaître définitivement.

**Question ouverte :** Comment borner la croissance des métadonnées dans un système où les nœuds apparaissent et disparaissent (churn), sans coordination centrale et sans perte de données critiques ?

**Pistes :** CRDT hybrides (op-based sur DAG, état matérialisé borné), instantanés superficiels, horizons de purge, tombstones à durée de vie explicite.

**Références :**
- **Space-optimal CRDTs with garbage collection** (analyses disponibles sur GitHub) — Formule le problème : « la plupart des designs accumulent des métadonnées qui ne rétrécissent jamais : tombstones pour les éléments supprimés, vecteurs de version par élément, ou histoires causales. Sur une charge de travail longue durée, ces métadonnées peuvent dominer l'état vivant. » Identifie la **stabilité causale** comme condition nécessaire au GC sûr : un événement est stable une fois que tous les réplicas ont observé tous les événements concurrents. Fournit les bornes informationnelles : O(N) pour les compteurs et registres (réclamable à O(1)), O(n + N) pour les OR-Sets optimisés (Bieniusa et al.). **Source ouverte, non sensible.** [reference:15]
- **Delta-CRDT et croissance non bornée** (Sigarra, Universidade do Porto) — Documente que dans les environnements où les accusés de réception peuvent être retardés ou perdus, les métadonnées peuvent croître de manière non bornée ou être collectées prématurément. La collecte périodique est nécessaire, mais « une erreur là-bas brise la convergence sans aucun message d'erreur ». **Source académique ouverte, non sensible.** [reference:16][reference:17]

### 4.3 Atomicité en réplication partielle

**Problème :** Dans les systèmes pair-à-pair où chaque nœud ne détient qu'un sous-ensemble des données, raisonner sur la cohérence et l'atomicité des transactions qui touchent plusieurs sous-ensembles est difficile. Il n'existe pas de cadre largement adopté pour garantir ces propriétés.

**Question ouverte :** Comment formaliser des modèles et des protocoles pour garantir des transactions atomiques dans des systèmes où les nœuds ne partagent qu'une partie des données ?

**Pistes :** transactions causales, protocoles de commit distribués légers, sémantique de session.

### 4.4 Modèle temporel sous dérive d'horloge

**Problème :** Les horloges physiques dérivent de plusieurs secondes par jour. Les horloges logiques (HLC, vecteurs de version) offrent un ordre partiel mais posent des problèmes de plafond et de rejet dans les partitions longues.

**Question ouverte :** Comment ordonner des opérations concurrentes dans un réseau où les horloges physiques ne sont pas synchronisées, sans rejeter des opérations valides et sans faire croître indéfiniment les métadonnées de causalité ?

**Pistes :** modèles causaux purs (DAG), horloges vectorielles bornées, dérive explicite, fenêtres temporelles par classe de données.

---

## 5. Énergie et efficacité

### 5.1 Efficacité énergétique des protocoles

**Problème :** L'efficacité énergétique est un défi transversal dans les déploiements à grande échelle. La gestion de l'énergie dans les réseaux intermittents est complexe, avec des défis de prédiction et d'adaptation en ligne.

**Question ouverte :** Comment concevoir des protocoles de synchronisation et de routage dont le coût énergétique est borné et prédictible, sans coordination centrale ?

**Pistes :** ordonnancement conscient de l'énergie, réveil périodique, coalescence des transmissions, budgets énergétiques explicites.

**Références :** La synthèse MISSION identifie l'efficacité énergétique (EE) comme métrique objectif dans les approches de routage DTN conscient de l'incertitude, et note que les compromis multi-objectifs (probabilité de livraison, délai, énergie, coût de calcul) restent des questions ouvertes. [reference:18]

### 5.2 Compression et représentation

**Problème :** La compression sur le fil réduit la taille des trames, mais elle a un coût CPU et mémoire. Sur des nœuds contraints, ce coût peut dépasser le bénéfice.

**Question ouverte :** Comment choisir dynamiquement entre compression et transmission brute en fonction du lien, de la charge et des ressources du nœud ?

**Pistes :** compression adaptative, dictionnaires négociés, formats binaires compacts.

---

## 6. Interopérabilité et standardisation

### 6.1 Maillage multi-radio

**Problème :** Les standards actuels (Wi-Fi Aware, Bluetooth Mesh, Thread) fonctionnent chacun sur une seule technologie radio. Un protocole de routage maillé unifié, ouvert et multi-radio est un besoin non satisfait.

**Question ouverte :** Comment abstraire la diversité des couches radio (BLE, Wi-Fi Direct, LoRa, etc.) derrière une interface unique, favorisant une véritable interopérabilité ?

**Pistes :** couche d'abstraction de transport, découverte de voisins multi-radio, sélection de lien par classe de trafic.

**Références :**
- **Open Mesh Protocol (OMP): A Multi-Radio Proximity Mesh Networking Architecture and Problem Statement** (IETF draft-patel-omp-proximity-mesh-00, avril 2026) — Documente explicitement le vide : « aucun standard ouvert existant ne fournit un protocole de routage maillé multi-radio unifié couvrant BLE, WiFi Direct et LoRa avec une identité cryptographique par appareil indépendante de tout registre central ». Propose OMP comme standard ouvert pour le maillage de proximité multi-radio. **Source IETF ouverte, non sensible.** [reference:19][reference:20]
- **MANET Internetworking: Problem Statement and Gap Analysis** (IETF) — Analyse les lacunes de l'interconnexion MANET, notamment la redistribution de routes entre interfaces Wi-Fi et 5G sur un même appareil. **Source IETF ouverte, non sensible.** [reference:21]

### 6.2 Interopérabilité entre écosystèmes

**Problème :** Même avec des initiatives comme Matter, l'interopérabilité entre différents écosystèmes de maillage reste fragmentée et imparfaite pour l'utilisateur final.

**Question ouverte :** Comment concevoir des ponts entre écosystèmes de maillage qui préservent la sémantique des données et les garanties de sécurité ?

**Pistes :** formats canoniques, modèles d'identité fédérés, passerelles sémantiques.

---

## 7. Simulation et validation

### 7.1 Simulation déterministe reproductible

**Problème :** La validation de protocoles dans des réseaux dégradés nécessite des scénarios reproductibles (mêmes entrées, mêmes sorties). Peu d'outils offrent un déterminisme complet (temps virtuel, aléa à graine, absence de sources non déterministes).

**Question ouverte :** Comment concevoir des bancs de test déterministes qui couvrent à la fois la simulation (nombreux nœuds, scénarios contrôlés) et le banc réel (latence, pertes, coupures physiques) ?

**Pistes :** cœurs sans-IO, simulateurs à graine, modèles de lien paramétrables, comparaison simulation/réel.

**Références :**
- **simloop** (PyPI) — Bibliothèque de simulation déterministe pour Python asyncio : « le temps est virtuel, chaque décision d'ordonnancement est à graine, et le réseau perd, retarde, duplique et partitionne le trafic sur commande ». « Une graine épingle tout l'entrelacement. » « Même graine, même chronologie, même bug, à chaque fois. » **Source ouverte, non sensible.** [reference:22][reference:23]
- **seedloop** (PyPI) — « Le test de simulation déterministe (DST) contrôle chaque source de non-déterminisme — ordonnancement, temps, aléa, réseau — à partir d'une seule graine. » Recommande d'écrire le protocole contre un transport abstrait (sans-I/O). **Source ouverte, non sensible.** [reference:24]
- **simraft-kv** (PyPI) — Fournit un « replay d'une seule graine » avec vérification de linéarisabilité, dans un cadre de simulation déterministe. **Source ouverte, non sensible.** [reference:25]
- **Simulacra** (crates.io) — Moteur de simulation discrète-événementielle déterministe pour Rust : « le même seed, Simulacra garantit que la trace d'événements est identique à travers les exécutions, les machines et les versions d'OS ». **Source ouverte, non sensible.** [reference:26]
- **madsim et turmoil** (Rust) — Cadres de simulation déterministe pour Rust, cités par simloop comme équivalents Rust de la technique. **Sources ouvertes, non sensibles.** [reference:27]

### 7.2 Métriques standardisées

**Problème :** Il n'existe pas de métriques standardisées pour comparer les protocoles de synchronisation sous contrainte (octets par opération, délai de convergence, coût de la révocation, etc.).

**Question ouverte :** Comment définir un ensemble de métriques reproductibles, publiables et comparables entre implémentations ?

**Pistes :** chiffres clés documentés, protocoles de mesure publiés, vecteurs de référence.

---

## 8. Synthèse des axes d'innovation

| Axe | Problème central | Verrou technique | Source principale |
|---|---|---|---|
| **Sécurité** | Révocation hors ligne, post-quantique sous contrainte | Taille des preuves, absence d'autorité joignable | IETF PQC-HSM, survey MANET |
| **Réseau** | Routage sous incertitude, apprentissage stable | Modélisation conjointe intervalle/durée, coût de calcul | Stochastic Contact Graphs, MISSION |
| **Données** | CRDT sémantiques, atomicité en réplication partielle | Absence de cadre formel, croissance des métadonnées | LoRe (ACM TOPLAS), CRDT GC |
| **Temps** | Ordre causal sous dérive d'horloge | Plafonds, rejets, croissance des vecteurs | — |
| **Énergie** | Coût borné et prédictible | Absence de budgets explicites | MISSION (multi-objectifs) |
| **Interopérabilité** | Maillage multi-radio, ponts entre écosystèmes | Absence de standard unifié | IETF OMP, MANET gap analysis |
| **Validation** | Simulation déterministe, métriques comparables | Absence de bancs reproductibles | simloop, seedloop, Simulacra |

---

## 9. Ce qui n'est pas dans ce document

- Aucune application opérationnelle.
- Aucune référence à un domaine d'usage spécifique.
- Aucune mention de fournisseur ou de produit commercial.
- Aucune donnée relative à un déploiement réel.

---

## 10. Sources et références

Les sources ci-dessous sont toutes **ouvertes, académiques ou IETF**. Aucune ne relève d'un domaine sensible.

### Routage DTN et incertitude

| Référence | Type | Lien |
|---|---|---|
| **Stochastic Contact Graphs: Rethinking the Contact Plan for the 6G Space–Air–Ground Continuum** | IEEE (2026) | ieeexplore.ieee.org/document/11795157 |
| **The Evolution of Uncertainty-Aware DTN Routing: MISSION-Driven Advances** (Fraire et al.) | Prépublication académique (Inria/INSA Lyon/Saarland/Twente) | mission-project.eu/etaps2026/Fraire_DTN_Routing.pdf |
| **Probabilistic DTN routing under exponential and Pareto contact models** (Tuan Le) | Ad Hoc Networks (2026) | dblp.org (référence) |

### CRDT, cohérence et invariants

| Référence | Type | Lien |
|---|---|---|
| **LoRe: A Programming Model for Verifiably Safe Local-first Software** | ACM TOPLAS (2024) | dl.acm.org/doi/full/10.1145/3633769 |
| **Space-optimal CRDTs with garbage collection** | Analyse technique (GitHub) | github.com/samyama-ai/dbms_research |
| **Delta-CRDT et croissance non bornée** | Thèse/article (Universidade do Porto) | sigarra.up.pt |

### Sécurité et révocation

| Référence | Type | Lien |
|---|---|---|
| **Adapting Constrained Devices for Post-Quantum Cryptography** | IETF draft-ietf-pquip-pqc-hsm-constrained-01 | datatracker.ietf.org/doc/html/draft-ietf-pquip-pqc-hsm-constrained-01 |
| **Survey on key management in mobile ad hoc networks** | Article académique (Semantic Scholar) | pdfs.semanticscholar.org/751e/ce4bd6e65e6220343ff54badfd2d1551d674.pdf |
| **Certificate revocation in MANETs** | Article académique (CORE) | core.ac.uk |

### Simulation déterministe

| Référence | Type | Lien |
|---|---|---|
| **simloop** | Bibliothèque Python (PyPI) | pypi.org/project/simloop |
| **seedloop** | Bibliothèque Python (PyPI) | pypi.org/project/seedloop |
| **simraft-kv** | Bibliothèque Python (PyPI) | pypi.org/project/simraft-kv |
| **Simulacra** | Crate Rust (crates.io) | crates.io |
| **madsim, turmoil** | Cadres Rust | github.com/madsim-rs/madsim, github.com/tokio-rs/turmoil |

### Interopérabilité et standardisation

| Référence | Type | Lien |
|---|---|---|
| **Open Mesh Protocol (OMP): A Multi-Radio Proximity Mesh Networking Architecture and Problem Statement** | IETF draft-patel-omp-proximity-mesh-00 | datatracker.ietf.org/doc/draft-patel-omp-proximity-mesh/00/ |
| **MANET Internetworking: Problem Statement and Gap Analysis** | IETF | datatracker.ietf.org |

---

*Document de veille — fin.*