> Note brute d'agent (étude de faisabilité du 2026-12-15, session Claude `422c698c`, commit `1418801`).
> **Ne décide rien.** Synthèse et arbitrages : [`../README.md`](../README.md).

# Étude de faisabilité du document « Synthèse — Discussion sur mx » (14 déc. 2026)

**Commit de référence.** L'orchestrateur ne m'a pas communiqué de commit. J'ai donc travaillé sur le `HEAD` du worktree, `1418801` (fusion de la PR #226). L'arbre est propre et je n'ai rien modifié.

## 1. Périmètre examiné

- **Document.** Le fichier LaTeX complet (366 lignes).
- **Troncature.** Le LaTeX s'arrête à la ligne 366, au milieu du tableau « Impact sur les trames » de la section 8 (« 161 o → … »). Tout ce qui suit est absent : la fin de la section routage probabiliste, les conclusions et d'éventuelles sections 9 et suivantes. Mon évaluation du routage probabiliste est donc limitée.
- **Sujet.** La mission ne précise pas de sujet. J'ai donc évalué toutes les propositions : les 10 pistes d'amélioration (§6), `mx-mesh` (§8), le routage probabiliste (§9) et les chiffres du §1.
- **Dépôt.** Lus : `AGENTS.md`, `CLAUDE.md`, `GLOSSARY.md`, `docs/PLAN.md`, `docs/LIMITES.md`, `docs/ARCHITECTURE.md`, `docs/recherche/*`, `docs/RESULTATS.md` (§HLC et mesures T3), `docs/SECURITE.md` (titres), les décisions D-018, D-028, D-046, D-054, D-062, D-089, D-090, D-097, D-108 et D-129 à D-136, `docs/FORMAT.md` (§10) et le code.

## 2. Résumé des conclusions

1. **Le document reprend largement ce que le dépôt a déjà arbitré.** Il redit `docs/recherche/reflexion-post-t3.md` et les décisions D-129 à D-136 : paliers de trame, `_mx` sans DAG, classes matérielles, chiffrement de lien, seuil admin asymétrique. Il n'en tient pas compte comme décisions. Il compte 128 décisions, le dépôt en compte 135 (D-001 à D-136, D-101 réservée).
2. **Trois pistes entrent en conflit avec des décisions, ou avec le calendrier décidé :**
   - abandonner l'HLC ;
   - mettre le chiffrement de bout en bout (E2E) dès la v1 ;
   - le banc Docker avant T4.
3. **Le routage probabiliste est insuffisamment étayé.** Je n'ai pas trouvé la source principale ni d'implémentation. Il contredit « mx ne route pas » (`GLOSSARY.md:474`, D-053), et le LaTeX est tronqué sur ce sujet.
4. **L'état du code est surévalué.** Le §1 décrit la priorité `Flash`, la garde k-gardiens et le « cœur opérationnel de bout en bout » comme « validés fin T3 ». Dans le dépôt :
   - `mx-crdt`, `mx-sched`, `mx-custody`, `mx-sync` et `mx-fec` sont des squelettes de 3 à 18 lignes ;
   - `matrix` fait 16 lignes, `mx-transport-zenoh` 5 et `mx-store-redb` 2 ;
   - `mx-transport-udp` et `mx-crypto-link` n'existent pas.
   
   Le moteur n'est testable que dans un seul processus, avec `mx-transport-sim` (PLAN P-1).
5. **Plusieurs critiques de l'avocat du diable sont déjà reconnues par le dépôt** : L-1, L-2, L-4, L-5 et R-10, ainsi que la section 1.6 de `reflexion-post-t3.md`. Les attaques 1 et 10 (besoin et marché) restent ouvertes. Elles relèvent de la session Business Model (`todo-avant-tranche-4.md` 4.1, non faite).
6. **Une affirmation chiffrée est inexacte.** Le document annonce « 13–41 % de faux rejets en 2–10 jours ». `docs/RESULTATS.md` donne, à ±20 ppm, 3,33 % des paires à 2 jours, 13,33 % à 3 jours et 37,08 % à 10 jours. Pour les émetteurs : 18,75 %, 43,75 % et 81,25 %.
7. **Un point externe est trompeur.** « Ditto accepte 256 KiB » est une limite souple de taille de document, pas une taille de trame (voir §6). Elle ne répond donc pas à la question « et si les trames font 200 octets ? ».

## 3. Tableau des propositions

Dans ce tableau, « T4 » désigne la tranche 4 (CRDT), « T6 » la tranche 6 (réconciliation, simulateur), « T7a » le stockage persistant, « T8 » les transports réels et le chiffrement de lien, « T9a » la façade, la vitrine CoT et le banc Docker, « T11 » la supervision des liens, « T13 » le banc réel complet et « T15 » la finition avec le chiffrement E2E.

| Proposition | État actuel (dépôt) | Faisabilité | Dépendances | Risques | Prochaine expérience utile |
|---|---|---|---|---|---|
| **P1 et P8 : banc Docker minimal avant T4** | Banc Docker prévu en T9a (console `#144` phase 2, proxy chaos UDP *userspace*, R-15) et T13 (D-133, D-136). Aucun transport réel, aucun binaire `mx-node`. `mx-sim` minimal existe (546 lignes, D-120). Le moratoire d'outillage est reconduit pour T4–T6 (D-133). | **À différer** pour le banc réel. La mesure « avant d'optimiser » est **déjà décidée** : chiffres n° 2 (T6), n° 3 (T11) et n° 4 (T14, facultatif, D-132). | `mx-transport-udp` et `mx-crypto-link` (T8), `redb` (T7a), `matrix` (T9a). Sans eux, un Docker ne ferait tourner que `mx-sim`. | Contredit D-133 (effet tunnel et outillage). R-15 sous Windows. | Scénario `mx-sim` à graines : 5 nœuds, 1 kbit/s, 30 % de perte, coupure de 10 min, un `Flash`. Compte tenu de l'état du dépôt, il n'est réaliste qu'avec T5 et T6 (`mx-sched`, `mx-sync`). |
| **P2 : abandonner l'HLC pour un modèle causal pur** | L'HLC est dans l'opération signée (`FORMAT §2.4`). `SyncKey = (Hlc, OpId)` (T6). L'horizon de révocation est un HLC (D-028). `obs` n'a pas de DAG (D-007). La borne +5 s est `DEFAULT_MAX_DRIFT_MS` (`mx-core/src/hlc.rs:11`, `engine.rs:751`). | **Incompatible en l'état** pour l'abandon. Le problème visé (L-4) est lui **déjà mesuré** et sa règle est réservée au cadrage T4 (D-090). Les pistes 2B et B2 de `reflexion-post-t3.md` sont à arbitrer. | Format (§10 : tout changement d'octet est une nouvelle version), D-028, `obs` sans DAG, réconciliation T6. | Une horloge vectorielle croît avec le nombre de nœuds, ce qui est difficile à tenir dans 200 o (mon analyse). Ne couvre pas `obs`. | Au `/grill-with-docs` T4 : comparer la levée de `DriftExceeded` (`max_clock_pull`, priorité DAG) à l'état actuel, sur `mx-sim` avec dérives injectées sur 7 jours. |
| **P3 : format v2 « lot-first »** | Les formes 1, 2, 4 et 5 (lots) existent dans le v1 (D-018, `FORMAT §3.2`, `§5.3`). D-130 réserve les lots Merkle au backbone ≥ 1 000–1 200 o et préfère les trames composites d'opérations unitaires de forme 3. | **Déjà décidé** pour l'usage des lots ; **à différer** pour une unité de transmission = lot (nouvelle version d'enveloppe). | Gel `v1-rc` jusqu'à T9a, puis `format-v1.0` immuable (D-130). Dépend de `mx-sched` (T5). | Un `Flash` isolé ne peut pas attendre un lot (alternative écartée dans D-018). Pas de relais d'une opération seule sans preuve (R-2, résolu par D-018). | Mesurer en T6 le rattrapage en lots contre trames composites, aux paliers 2 et 3. |
| **P4 : borner la croissance CRDT (10 000 ops, 50 nœuds, 30 % de perte)** | L-5 et R-10 sont reportées à T4 (D-082). `mx-crdt` est un squelette. `reflexion-post-t3.md` §4.1 propose l'architecture hybride (pas de tombstone sur le fil). Le plan T4 ne mesure que « taille d'un delta contre état complet, 1 000 entités » (D-060). | **Faisable sous conditions.** Cette mesure n'est pas dans le PRD de T4 tel qu'écrit dans le PLAN. | `mx-crdt` (T4), modèle de perte de `mx-sim` (T6), horizon de purge (T7a) et règle L-5/D-028. Il faut décider qui déclare un nœud mort. | Le DAG croît même sans tombstones ; la borne dépend de l'horizon de purge, qui borne aussi la rétroactivité de D-028. | Avec `mx-crdt` : proptest + scénario `mx-sim` à graines, courbe métadonnées/ops, partition longue avec nœud perdu. |
| **P5 : E2E (DCGKA/BeeKEM) dès la v1 ; seuil < 30 o/op** | Le v1 ne réserve aucun octet (D-089, D-108). Chiffrement de lien dès T8, 3 modes (D-134). E2E v2 en T15 (D-108, nouvelle version d'enveloppe). | **À différer**, **en conflit** avec D-089, D-108 et D-134. | Version d'enveloppe v2, modèle de groupe et de révocation. | Un relais ne peut plus fusionner le CRDT (`ARCHITECTURE §1`). Le tag d'un AEAD seul coûte 16 o. Le surcoût par message de DCGKA/BeeKEM n'est pas établi (§6). Le chiffrement de lien est déjà décidé *avant* l'E2E, l'inverse de la piste. | Spike de lecture : surcoût en octets par message de `p2panda-encryption` et de BeeKEM, avant tout arbitrage. |
| **P6 : fusionner les crates (12 max)** | 18 crates dont 5 squelettes. D-017 et D-129 maintiennent `mx-core` ; D-129 vient d'extraire `pending` de `mx-dag` vers `mx-engine`. `check-deps` impose une liste blanche par crate. R-13 confine les dépendances lourdes aux adaptateurs. | **À différer** : prochaine revue d'architecture après T6 (PLAN §1, D-052). | `xtask check-deps`, D-121, D-133. | Fusionner `mx-store-mem` et `mx-store-redb` (I/O) mélange cœur et adaptateur. Les futurs `mx-link`, `mx-crypto-link` et `mx-transport-udp` augmentent le nombre de crates. | À la revue post-T6 : coût de maintenance réel par crate, sur des crates implémentés. |
| **P7 : README « Why mx », 7 différenciateurs** | Les 7 différenciateurs sont dans `docs/recherche/pack-business-model-mx.md` (§2). Mise à jour de `README.md` prévue par D-136. | **Faisable sous conditions.** | Chiffres de `RESULTATS.md`, T4/T5 pour le recalcul de révocation et les k-gardiens. | « Aucun concurrent ne… » n'est pas prouvé : je n'ai pas pu confirmer Dhava ni « scgraph ». Certains différenciateurs ne sont pas encore implémentés. | N'inscrire que les chiffres mesurés (161/163 o ; débits) et les capacités livrées. |
| **P9 : geler le format v1 (100 vecteurs, CI)** | Fait : tag `format-v1`, `FORMAT §10`, vecteurs d'errata 100–111 RFC 8032 et tests dans `mx-core/tests`. D-130 requalifie en gel de travail `v1-rc` jusqu'à T9a. Je n'ai pas compté 100 vecteurs. | **Déjà décidé.** | — | Le chiffre « 100 vecteurs » n'est pas dans le dépôt. | Aucune. |
| **P10 : un chiffre clé par tranche** | Le PLAN fixe 4 chiffres (D-060, D-132) : surcoût (T1–2), octets et allers-retours de rattrapage (T6), délai `Flash` p50/p99 (T11), reconvergence avec HYDRIS (T14, facultatif). Le chiffre n° 4 du PLAN est lié à HYDRIS, pas à la reconvergence en général. | **Déjà décidé**, avec une numérotation du document qui ne correspond pas : « T4 délai Flash », « T5 faux rejets », « T7 tombstones ». | D-060, D-133. | Confusion de numéros de tranche. | Un seul chiffre de plus est pertinent : la croissance CRDT, déjà possible en T4 (voir P4). |
| **`mx-mesh` : maillage propre** | Aucun crate. `GLOSSARY.md:474` : « mx ne route pas ». Le choix du lien est une fonction pure de `mx-sched` (D-053). La priorité et l'héritage de parents sont déjà prévus dans `mx-sched` et le moteur (D-013). | **À différer** pour un maillage ; **incompatible en l'état** pour un routage sémantique. | Nouvelle décision, ou modification de D-053 et du glossaire. | « Un maillage de plus » (risque que le document nomme lui-même). | Aucune avant le MVP. |
| **`mx` au-dessus de MeshCore ou Reticulum (adaptateur de transport)** | Cohérent avec D-016, D-134 (mode `External`) et `INTEGRATION.md`. `hardy-bpv7` est déjà noté comme futur adaptateur (reflexion §1.5). | **Faisable sous conditions** comme spike d'adaptateur. | Port `Transport` ; taille de charge utile du transport visé (non vérifiée). Licence Reticulum (§6). | Reticulum : licence à vérifier avant tout lien. MeshCore : limite de 64 sauts non confirmée. | Spike : une trame `mx` de 200 o dans la charge utile maximale de MeshCore, mesurée. |
| **Routage probabiliste (CGR stochastique)** | Rien dans le dépôt. Le LaTeX est tronqué à cet endroit. | **Insuffisamment étayé** ; **à différer**. | Plan de contacts, horloges synchronisées (voir risques), nouvelle trame de contrôle. | Voir §4. Le document reconnaît lui-même 4 problèmes non résolus (attaque 5). | Aucune avant d'avoir la source principale et la fin du §9. |
| **Pistes non numérotées** : modèle « trames de contrôle + extension de 8–16 o » | `FORMAT §11` accepte des ajouts hors gel (D-130, B1). | **Insuffisamment étayé** (tableau tronqué). | — | — | — |

## 4. Conflits avec les décisions ou le calendrier

1. **D-089, D-108, D-134 contre l'E2E dès la v1** (P5). Le chiffrement de lien (T8) précède l'E2E (T15) ; l'ordre inverse n'est pas défendu.
2. **D-130, `FORMAT §10` contre P3 et P2.** Toute modification de l'encodage de l'HLC ou une unité « lot » est une nouvelle version d'enveloppe. Un ajustement n'est autorisé par D-130 que jusqu'à T9a.
3. **D-053 et `GLOSSARY.md` contre `mx-mesh` routant.** « mx ne route pas » est dans le glossaire (qui renvoie à D-053), pas dans une D-NNN dédiée. Un maillage sémantique réviserait cette position.
4. **D-133 contre P1 et P8** : banc Docker avant T4, alors que le plan le place en T9a et T13.
5. **Routage probabiliste contre l'hypothèse de base** (mon analyse, non vérifiée par source). Le CGR planifie sur des contacts datés. Cela suppose des horloges synchronisées entre nœuds, alors que le document pose « absence de NTP/GPS » et une dérive de plusieurs secondes par jour (§2). Une table de transfert de 138–486 o par flux dépasse aussi le palier 1 (200 o) et suppose une fragmentation que D-130 exclut du cœur.
6. **D-124.** Le document cible le civil, ce qui est conforme. Les sections concurrentielles mentionnent des déploiements défense chez des tiers. Le pack Business Model signale déjà l'écart à D-124 ; je le répète sans le trancher.
7. **Numérotation des chiffres clés** (P10) contre D-060 et D-132, voir le tableau.

## 5. Questions qui exigent un arbitrage de l'utilisateur

1. **L'HLC :** conserver l'HLC et lever la borne dure de 5 s en T4 (`reflexion-post-t3.md` 2B), ou ouvrir une étude d'un modèle causal comme future version d'enveloppe v2 ? La première option garde le format et le calendrier. La seconde ouvre un chantier hors v1.
2. **Un banc avant T4 :** accepter un scénario `mx-sim` à graines comme « banc minimal » avant T4 (sans Docker, coût faible), ou attendre T6 et T9a ? Un vrai Docker avant T4 contredirait D-133.
3. **L'E2E :** garder T15, ou avancer un spike de mesure (surcoût par message) sans l'intégrer à la v1 ?
4. **Les crates :** reporter la fusion à la revue post-T6, ou fixer maintenant un objectif de nombre de crates ?
5. **`mx-mesh` :** abandonner l'idée au profit d'adaptateurs de transport (MeshCore, Reticulum, DTN) ? Ou rouvrir D-053 ? Le glossaire dit « mx ne route pas ».
6. **Le routage probabiliste :** demander la source principale et le fichier complet avant tout avis ?
7. **La mesure de la croissance CRDT :** l'ajouter au PRD de T4 (le PLAN n'en parle pas explicitement) ?
8. **Le besoin et le marché** (attaques 1, 7, 10) : lancer la session Business Model déjà préparée (`todo-avant-tranche-4.md` 4.1) ?

## 6. Sources

**Dépôt** (faits) : `CLAUDE.md` ; `GLOSSARY.md:474` ; `docs/PLAN.md` §1, §4 ; `docs/DECISIONS.md` (D-007, D-013, D-018, D-028, D-046, D-053, D-054, D-060, D-062, D-082, D-089, D-090, D-097, D-107, D-108, D-129 à D-136) ; `docs/LIMITES.md` (L-1 à L-15) ; `docs/ARCHITECTURE.md` §1–3 ; `docs/RESULTATS.md` (étude HLC, lignes 637–704 ; mesures de lot, lignes 823–1109) ; `docs/FORMAT.md` §10 ; `docs/recherche/reflexion-post-t3.md`, `pack-business-model-mx.md`, `todo-avant-tranche-4.md` ; `crates/*/src/lib.rs` (tailles) ; `crates/mx-core/src/hlc.rs:11`, `crates/mx-engine/src/engine.rs:751`.

**Web** (résultats, avec leur degré de confirmation) :
- Reticulum, licence : un [diaporama FOSDEM 2026](https://fosdem.org/2026/events/attachments/9NCWUR-reticulum_community_meetup_implementations_migration_and_future/slides/262533/reticulum_dimz1j8.pdf) évoque un changement d'avril 2025 (clauses anti-IA et « no harm »). C'est une source secondaire. Le texte exact de la licence n'est pas vérifié ; à lire dans le [dépôt officiel](https://github.com/markqvist/Reticulum). Une [page du miroir](https://git.hackliberty.org/Git-Mirrors/Reticulum/src/branch/master/docs/source/license.rst) est aussi indiquée.
- Reticulum, liaison chiffrée en 3 paquets et 297 octets : confirmé par le README, [dépôt officiel](https://github.com/markqvist/Reticulum).
- MeshCore : licence MIT, rôles Companion/Repeater/Room Server confirmés ([meshcore.io](https://meshcore.io), [README](https://raw.githubusercontent.com/meshcore-dev/MeshCore/main/README.md), [FAQ](https://docs.meshcore.io/faq/?h=ota)). **La limite de 64 sauts n'est pas confirmée.**
- FIPS 206 / FN-DSA : toujours à l'état de projet dans les sources trouvées, jusqu'à mi-2026 ([NIST CSRC](https://csrc.nist.gov/Presentations/2025/fips-206-fn-dsa-falcon), [liste PQC](https://groups.google.com/a/list.nist.gov/g/pqc-forum/c/1HXzjlMUU6Y/m/HUXz-ml0AQAJ)). **La taille de 666 octets n'est pas confirmée par ces sources.**
- Ditto : 256 KiB est une limite *souple* de taille de document, la limite stricte est de 5 MiB ([docs.ditto.live](https://docs.ditto.live/best-practices/document-size-limits)). Ce n'est pas une taille de trame.
- p2panda-encryption, DCGKA et BeeKEM : le surcoût en octets par message est introuvable ; aucun audit trouvé. Voir [docs.rs](https://docs.rs/p2panda-encryption), l'[article DCGKA](https://www.cl.cam.ac.uk/~arb33/papers/WeidnerEtAl-DecentralisedGroupKeyAgreement-CCS2021.pdf), [BeeKEM, ePrint 2026/1434](https://eprint.iacr.org/2026/1434) et la [note Keyhive](https://inkandswitch.com/keyhive/notebook/02).
- UNIFIER : la page CORDIS [101309412](https://cordis.europa.eu/project/id/101309412) existe. Le montant de 4,48 M€ n'est **pas vérifié**.

**Non vérifiables ou introuvables par recherche web :**
- Dhava (aucun projet de ce nom trouvé) et « scgraph / Stochastic Contact Graphs, IEEE 2026 » (non trouvé ; seules des littératures voisines sur le routage DTN sous contacts incertains sont ressorties) ;
- AEGIS-MESH, verified-sabr, smongo, Darkmesh ;
- les chiffres de coût du CGR et Monte-Carlo ;
- PictoMesh 99,2 %, ResQNet, HaLert, INSPIRA6G, Rwanda 34,4 % ;
- Green Communications, Beechat, JET Connectivity, MAPS Messaging, EUCCS, DETERMINISTIC6G ;
- le facteur « 20 à 50× » de vérification BLS (déjà dans `reflexion-post-t3.md` §1.3, non vérifié ici) ;
- la taille de 48 octets d'une signature BLS ;
- le chiffre ML-DSA-44 de 2 420 o, attribué à FIPS 204 par le dépôt (`ARCHITECTURE.md` §1), que je n'ai pas reverifié.

**Hypothèses de mon analyse non vérifiées par source :**
- une horloge vectorielle borne difficilement sa taille avec N nœuds ;
- le CGR suppose des horloges synchronisées ;
- le coût de maintenance des crates.
