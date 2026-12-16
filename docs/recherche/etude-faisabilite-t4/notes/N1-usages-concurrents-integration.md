> Note brute d'agent (étude de faisabilité du 2026-12-15, session Claude `8eeabe56`, commit `1418801`).
> **Ne décide rien.** Synthèse et arbitrages : [`../README.md`](../README.md).

# Note d'étude de faisabilité : usages civils, valeur de mx, concurrents et intégration

Commit examiné : `1418801` (branche `Alex59270/Refactor-tranche-4`). Mission en lecture seule : aucun fichier modifié, aucune issue, branche ni commit créé.

---

## 1. Périmètre examiné

**Document de synthèse.** `deepseek_latex_20261214_ada5f7.tex`, 365 lignes.
- **Le fichier est tronqué** : il s'arrête ligne 366 au milieu d'une cellule de tableau (« 161 o → »). La section « Processus stochastiques », l'éventuelle conclusion et le `\end{document}` manquent.
- **Le document ne cite aucune source** : il n'a ni bibliographie ni URL. Toutes ses affirmations comparatives sont donc invérifiables telles qu'écrites.

**Dépôt.**
- Règles et vocabulaire : `AGENTS.md`, `CLAUDE.md`, `GLOSSARY.md`.
- Plan et décisions : `docs/PLAN.md`, `docs/DECISIONS.md` (D-053, D-061, D-063, D-097, D-124, D-125, D-130, D-132, D-133, D-136).
- Architecture et limites : `docs/ARCHITECTURE.md` §1-2, `docs/LIMITES.md` (L-9, veille), `docs/INTEGRATION.md`, `docs/RESULTATS.md`.
- Recherche : `docs/recherche/reflexion-post-t3.md`, `docs/recherche/pack-business-model-mx.md`.
- `README.md` et la taille réelle du code de chaque crate.
- Issues ouvertes : #179 à #184, #181, #144.

**Mon axe.** Usages civils, valeur, concurrents, intégration. Les pistes 2 à 6 et 9-10 du LaTeX (modèle temporel, format par lots, CRDT, E2E, fusion de crates, gel) ne sont abordées que lorsqu'elles touchent le calendrier.

**Légende utilisée dans la note.**
- **[Dépôt]** : fait vérifié dans le dépôt.
- **[Publié]** : source externe vérifiée.
- **[Estimation]** : calcul de ma part.
- **[Analyse]** : jugement de ma part.
- **[Non vérifié]** : affirmation que je n'ai pas pu confirmer.

---

## 2. Résumé des conclusions

1. **Le LaTeX surévalue l'état du projet.**
   - Il dit « cinq propriétés validées en fin de T3 ». [Dépôt] En réalité, `mx-crdt`, `mx-sched` et `mx-custody` ne contiennent que des en-têtes (17-18 lignes chacun). `mx-adapter-hydris` en fait 5. Le chiffrement de lien est prévu en T8 (D-134).
   - Seules la signature et le registre (②), le cœur sans-IO et la simulation (①), et le budget de trame (⑤) sont livrés et mesurés.
   - Les chiffres 161/163 o et environ 18 000 ops/s en unitaire sont exacts (`docs/RESULTATS.md` l. 205-208 et 827-828). Pour les lots de 50, le dépôt mesure 173 000 à 226 000 ops/s, et non 175k-226k.
   - Une page « Why mx » qui reprendrait ce tableau annoncerait donc des fonctions inexistantes.

2. **Le vrai substitut du scénario 1 (secours ATAK hors couverture) existe, en open source, et le LaTeX ne le cite pas.** [Publié]
   - Meshtastic transporte du CoT sur LoRa avec son plugin ATAK et le TAKPacket-SDK.
   - Ce SDK convertit le CoT en protobuf puis le compresse en zstd à dictionnaire, dans une limite (MTU) de 225 o.
   - Taille compressée : médiane 93 o, pire cas 193 o.
   - Licence GPL-3.0. Chaque paquet est indépendant, sans état partagé.
   - **Conséquence** : l'argument « personne ne tient 200 o » est faux pour le CoT. La différence défendable de mx se réduit à ce que Meshtastic ne fait pas :
     - convergence d'état après partition ;
     - rattrapage ;
     - signature par opération avec révocation à horizon ;
     - garde.
   - Ces fonctions sont précisément celles qui ne sont pas encore livrées (T4 à T6).

3. **Le besoin d'un intégrateur n'est pas établi.** [Dépôt]
   - D-097 : « Project Q (HYDRIS) n'a pas exprimé de besoin ».
   - D-132 a rendu HYDRIS optionnel.
   - [Publié] HYDRIS annonce lui-même un maillage pair à pair qui tolère les coupures, avec CoT et gRPC. C'est donc en partie un substitut, et pas seulement un hôte.
   - Le LaTeX n'apporte aucune preuve de demande. Son attaque n° 10 (« qui paie pour 200 octets ? ») reste sans réponse.

4. **Un adaptateur de transport conscient de la sémantique est compatible avec l'architecture.** Un routage propre à mx ne l'est pas.
   - [Dépôt] Le port `Transport` échange des trames binaires et ne suppose pas IP.
   - [Dépôt] D-097 prévoit en repli « une couche de confiance au-dessus d'un transport (Zenoh, Meshtastic, BPv7) ».
   - [Dépôt] `GLOSSARY.md` écrit au contraire, sous « Choix du lien » : « *À éviter* : routage (mx ne route pas) » (D-053). Aucune tranche ne prévoit `mx-mesh`.
   - Un routage conscient de la priorité et de la causalité contredit donc le vocabulaire et le plan actuels.

5. **Les comparaisons concurrentielles du LaTeX sont en partie invérifiables ou fausses.**
   - Darkmesh, AEGIS-MESH, « scgraph / Stochastic Contact Graphs IEEE 2026 », JET Connectivity et « MAPS Messaging (Estonie) » sont introuvables.
   - Le déploiement hospitalier de Green Communications n'est pas confirmé.
   - Ditto « 256 KiB » : la documentation de Ditto donne une limite dure de 5 MiB.
   - Ces erreurs se retrouvent en partie dans les documents du dépôt (voir §4).

6. **Les affirmations d'unicité** (« la seule bibliothèque… ») ne tiennent qu'en tant que combinaison, datée et limitée aux fonctions livrées.
   - `docs/LIMITES.md` L-9 dit déjà, avec prudence : « Aucun projet ouvert trouvé ne réunit… ».
   - Je n'ai rien trouvé qui infirme cette combinaison au 15/12/2026.
   - Mais une partie des éléments de la combinaison n'existent encore que sur le plan.

---

## 3. Tableau des propositions

| Proposition | État actuel | Faisabilité | Dépendances | Risques | Prochaine expérience utile |
|---|---|---|---|---|---|
| **Scénario 1 : secours hors couverture (ATAK/CoT)** | Pilote n° 1 (D-136). Vitrine T9a (D-132, D-133). PRD #179 ouvert, issues #180-#184 | **Déjà décidé.** Besoin intégrateur **insuffisamment étayé** | T4-T6 (sans CRDT ni rattrapage, aucun avantage sur Meshtastic), T7a, T8, T9a | Substitut ouvert existant (Meshtastic + TAKPacket-SDK, Ditto ATAK plugin). [Estimation] CoT médian 93 o + environ 97 o de surcoût mx (forme 3, `obs`) ≈ 190 o, à la limite du palier 1. Le pire cas (193 o) donne environ 290 o, donc palier 2 (D-130) | Rejouer les 51 fixtures CoT publiques du TAKPacket-SDK dans l'encodeur mx (taille par palier), **sans** réutiliser le code ni les dictionnaires GPL |
| **Zones isolées / Rwanda / mules DTN** | Absent du dépôt comme scénario. Partiellement couvert par le pilote 3 (« capteurs isolés ») | **Insuffisamment étayé** : chiffres non sourcés, non vérifiés | Adaptateur BPv7 (`hardy-bpv7`, seulement mentionné dans `reflexion-post-t3.md` §1.5), absent du plan | Glissement de périmètre. Confusion entre pénétration d'Internet et besoin de synchronisation signée | Identifier un opérateur réel (ONG, réseau de santé) et sa trace de connectivité |
| **Robotique d'inspection longue endurance** | Pilote n° 2 (D-136, « ROS 2/MAVLink »). `mx-transport-zenoh` vide (5 lignes), prévu en T8 | **Déjà décidé** comme pilote. Intégration MAVLink **faisable à étudier** (aucune tranche) | T8 (Zenoh), adaptateur MAVLink non planifié | Zenoh + ROS 2 couvre déjà le transport. [Publié] ACL locale et authentification de session, sans signature par message. La valeur de mx tient à l'authenticité par opération et à la convergence, pas au transport | Décrire une mission type (débit, durée de coupure, volumes) avec un acteur de la robotique, puis la rejouer dans `mx-sim` en T6 |
| **Maritime / expéditions** | Pilote n° 3 (D-136) | **Déjà décidé.** Transports satellite **à différer** | Liens à fort RTT (L-7, T6). Adaptateur satellite ou BPv7 non planifié | Les offres store-and-forward satellite existantes ([Publié] Viasat MAPS : mise en tampon, déduplication, lots) couvrent le transport | Scénario `mx-sim` RTT 2-5 s, 30 % de perte (déjà prévu en T6 par D-133) |
| **Industrie (mines, offshore, chantiers)** | **Absent** de D-136 et d'ARCHITECTURE §1 | **Faisable à étudier** ; l'ajouter amenderait D-136 | Aucune | 4G/5G privés, Wi-Fi maillé : contraintes moins sévères (attaque 8 du LaTeX) | Entretien avec un exploitant avant tout ajout |
| **CoT/TAK comme vitrine** | D-063, D-125 (client TCP+TLS, bidirectionnel, suppression des échos), D-132, D-133 | **Déjà décidé**, faisable | `matrix`, T9a, #181 (reprise après redémarrage) | **Ambiguïté** sur « TAK Protobuf v2 » (PLAN T9a, D-133) : le protobuf officiel s'appelle « TAK Protocol Version 1 » (en-têtes Mesh `0xbf 0x01 0xbf` et Stream). « TAKPacketV2 » est le format de Meshtastic (GPL-3.0). Le gain « −60 à −80 % » vient de `reflexion-post-t3.md` sans source | Préciser dans #179 quel format est visé et vérifier la licence de tout dictionnaire de compression |
| **HYDRIS** | Optionnel en T9b/T14 (D-132). Point d'extension `engine/world.go:728-731` à demander à Project Q | **Déjà décidé** (à différer) | Accord de Project Q (verrou H4) | HYDRIS a déjà sa fédération et son maillage pair à pair ([Publié]) : il peut juger mx superflu. Il annonce aussi SAPIENT, un standard d'origine défense (vigilance D-124) | Demander à Project Q un cas de perte documenté avec sa fédération seule, avant d'investir en T14 |
| **Autres intégrations (MAVLink, MQTT/JSON, C ABI/UniFFI)** | Mentionnées seulement dans `reflexion-post-t3.md` §1.5. Aucune D-NNN | **Faisable à étudier** | `matrix` (T9a) | Coût de chaque adaptateur. Le C ABI exige une API stable avant le gel `format-v1.0` (D-130) | Lister les hôtes nommés par des intégrateurs réels, pas par l'analyse |
| **Comparatifs du LaTeX (§3, §4)** | `docs/LIMITES.md` L-9 (veille du 2026-11-30), `reflexion-post-t3.md` §1.7 | **Insuffisamment étayé** : aucune source, plusieurs acteurs introuvables | Aucune | Diffuser des affirmations fausses (§2.5, §4) | Tenir une seule table sourcée et datée (D-111) |
| **« Vrai concurrent = ne rien faire / bricoler »** (attaque 7) | Non traité dans le dépôt | **Faisable à étudier** | Entretiens | Pour le secours, le vrai substitut est un assemblage ouvert existant (Meshtastic + ATAK), pas « rien » | Entretiens avec 3 à 5 opérateurs (voir §5, Q4) |
| **Page README « Why mx »** | README sans cette section. Les « 7 différenciateurs » sont dans `pack-business-model-mx.md` §2 | **Faisable sous conditions** : n'annoncer que ce qui est livré et mesuré, renvoyer à `RESULTATS.md` (D-111), marquer le reste « prévu (Tn) » | Mesures T6 (chiffre clé n° 2) pour les différenciateurs 2 et 3 | Annonces prématurées (garde k, priorité, recalcul D-028 non implémentés) | Rédiger une version « livré seulement » et comparer sa force à la version complète |
| **« La seule bibliothèque… » (§7 du LaTeX)** | L-9 : « Aucun projet ouvert trouvé ne réunit… » | **Insuffisamment étayé** comme absolu. Acceptable comme constat de veille daté | Aucune | Une affirmation d'unicité est réfutable par un seul contre-exemple. p2panda 0.6 annonce désormais un « mesh-routing pour BLE et LoRa » tolérant aux délais | Veille datée par critère (tableau), au lieu d'une phrase |
| **Adaptateur de transport conscient de la sémantique (au-dessus de MeshCore/Reticulum)** | Port `Transport` (trames binaires). Priorité de trame et choix du lien par classe dans `mx-sched` (D-053, D-058). Repli D-097 | **Faisable à étudier** (adaptateur pur) | T8 (premier transport réel), puis un transport hors IP non planifié | Les relais MeshCore/Reticulum ne sont pas des nœuds mx : ils ne voient ni la priorité, ni la causalité, ni les révocations. Licences : Reticulum (implémentation Python) sous licence restrictive, mais `reticulum-rs` de Beechat sous MIT ([Publié], interopérabilité non vérifiée). MeshCore sous MIT, certaines fonctions « premium » en binaires fermés (commentaire tiers) | Prototype jetable : une trame mx de 161-196 o dans un message MeshCore (compagnon série) et dans un paquet `reticulum-rs`. Mesurer en-tête, fragmentation et taux de livraison |
| **`mx-mesh` avec son propre routage** | Absent de PLAN/D-133. « mx ne route pas » (GLOSSARY, D-053) | **Incompatible en l'état** | Décision d'amendement de D-053 et du vocabulaire, nouvelle tranche | Réimplémenter un maillage existant (le LaTeX le dit lui-même, §8.3). Contredit le moratoire d'esprit D-110 / D-133 | Aucune avant les preuves de l'adaptateur |
| **Créneau européen (EUCCS, UNIFIER…)** | Non traité | **À différer** | Aucune | [Publié] EUCCS (proposée le 30/09/2026) repose sur MCX 3GPP haut débit, à partir de 2030 : sans lien avec 200 o. UNIFIER existe (CORDIS 101309412 : 4G/5G, Wi-Fi maillé, satellite, VHF/UHF, zero-trust) mais le budget de 4,48 M€ n'est pas vérifié | Lire les appels « Civil Security » ouverts pour y repérer une exigence « hors couverture, sans infrastructure » |
| **Validation auprès d'un intégrateur** | Aucune à ce jour (D-097, D-132) | **Faisable sous conditions** (voir §5) | Démo T9a, ou plus tôt une trace `mx-sim` en T6 | Confondre problème technique et marché | Voir §5, Q4 |

---

## 4. Conflits avec les décisions, le calendrier ou les documents du dépôt

Je les signale sans les résoudre.

### Conflits du LaTeX avec le dépôt

1. **État d'avancement.** Le tableau §1.1 du LaTeX présente les cinq propriétés comme « validées ». Le code (`crates/mx-crdt`, `mx-sched`, `mx-custody` en en-têtes seuls) et D-134 (chiffrement de lien en T8) le contredisent.
2. **Scénario industrie.** Il n'est pas parmi les trois pilotes de D-136 ni dans ARCHITECTURE §1 (source unique du périmètre, D-124). L'ajouter amenderait D-136.
3. **`mx-mesh` et routage.** Contredit `GLOSSARY.md` (« mx ne route pas ») et D-053. Absent de PLAN §1 et de D-133.
4. **Calendrier.**
   - Pistes 1 et 8 (« banc Docker avant T4 ») : D-133 et D-136 placent la console en T6 et Docker en T9a.
   - Piste 10 (« T4 : délai Flash p50/p99 ») : le chiffre clé n° 3 est en T11 selon D-060 et D-133. T5 garde une mesure du délai `Flash` sur un seul lien.
   - Piste 5 (« E2E dès la v1 ») : D-108 et PLAN T15 le placent en v2.
   - Piste 9 (« geler le format v1 ») : D-130 en fait un gel de travail jusqu'à T9a.
   - Ces points sortent de mon axe ; je les signale seulement.
5. **Acteurs d'orientation défense.** Green Communications (« utilisé par les forces armées »), Beechat (« tactique »), Ditto (USSOCOM) et SAPIENT dans HYDRIS. Les citer en veille est compatible avec D-124. En faire des partenaires ou un marché rouvrirait D-124, comme le notent déjà `reflexion-post-t3.md` §1.7 et `pack-business-model-mx.md` §5.

### Conflits des documents du dépôt avec les sources Web

Ce sont des documents de recherche, qui ne décident rien.

6. **« `p2panda-encryption` (DCGKA audité 2025) »** (`reflexion-post-t3.md` §1.7 et §6, `pack-business-model-mx.md` §2). [Publié] La page docs.rs de la version 0.5.1 dit : « This crate has not yet received a security audit ».
7. **« Reticulum : licence non-OSI incompatible »** (`reflexion-post-t3.md` §1.7, §6 ; LIMITES L-9). C'est exact pour l'implémentation de référence en Python. Mais le protocole est dans le domaine public depuis 2016, et `reticulum-rs` de Beechat est sous MIT ([Publié], fichier LICENSE non lu directement).
8. **« TAK Protobuf v2 »** (PLAN T9a, D-133). Le nom ne correspond ni au protocole officiel (« TAK Protocol Version 1 ») sans ambiguïté, ni au format Meshtastic (« TAKPacketV2 », GPL). À clarifier dans #179.

---

## 5. Questions qui demandent un arbitrage de l'utilisateur

**Q1. Que faire du LaTeX ?**
- (a) Le traiter comme matériau de challenge, sans rien en reporter. Conséquence : aucune.
- (b) Reporter dans `LIMITES.md` les attaques 7 et 10 et le substitut Meshtastic. Conséquence : une mise à jour de doc au prochain cadrage.
- (c) Ignorer.

**Q2. « Why mx » : quel contenu ?**
- (a) Seulement le livré et mesuré, avec renvoi à `RESULTATS.md`. Une page courte et vraie aujourd'hui.
- (b) Les 7 différenciateurs avec le marquage « prévu (Tn) ». Plus vendeur, mais annonce du non-livré.
- (c) Attendre T6 (chiffre clé n° 2). Pas de page avant plusieurs tranches.

**Q3. Comment se positionner face à Meshtastic + ATAK pour le pilote 1 ?**
- (a) Viser explicitement « au-dessus de Meshtastic » : un transport mx sur Meshtastic, avec CoT en `obs`. Exige un adaptateur hors IP non planifié et une vigilance GPL.
- (b) Rester sur un client TCP CoT (D-125) et IP/UDP (T8), en laissant LoRa hors champ. La comparaison avec Meshtastic n'est alors plus directe.
- (c) Changer de vitrine. Rouvrirait D-132 et D-136.

**Q4. Valider un besoin avant T9a ?** Une option : entretiens avec 3 à 5 opérateurs (SDIS/sécurité civile, SAR maritime, robotique d'inspection), avant le cadrage T6. Critères de preuve :
1. un incident ou une trace de perte de données documenté avec leur outil actuel ;
2. leurs contraintes réelles (débit, durée de coupure, nombre de nœuds, volume CoT) ;
3. qui gère les clés (enrôlement, révocation) ;
4. un critère d'acceptation chiffré ;
5. un engagement concret : trace partagée, pilote ou lettre d'intention.

Conséquence : un temps hors code, compatible avec le moratoire. Sans cette preuve, les tranches T4 à T6 restent justifiées par la recherche, pas par la demande.

**Q5. Adaptateur « conscient de la sémantique » ?**
- (a) Spike jetable de mesure (MeshCore / `reticulum-rs`). Hors plan, à décider.
- (b) Inscrire un transport hors IP au plan. Amende D-133.
- (c) Ne rien faire avant T9a.

Dans tous les cas, `mx-mesh` avec son propre routage exigerait de rouvrir D-053 et le vocabulaire du glossaire.

**Q6. Corriger les deux affirmations erronées** des documents de recherche (audit p2panda, licence Reticulum) ? Écrire dans ces documents relève de la décision de l'utilisateur ou de l'orchestrateur, pas de cette mission.

---

## 6. Angles morts utiles au projet

Pour chacun : le problème qu'il aiderait à résoudre, puis la preuve à obtenir avant de l'ajouter au plan.

| Piste | Problème précis | Preuve nécessaire avant d'ajouter au plan |
|---|---|---|
| **Exploitation des clés** (enrôlement, rotation, révocation, perte de l'ancre) | Toute la sécurité repose sur un admin qui agit vite et hors ligne (D-135). Aucun outil d'admin n'est planifié ; `reflexion-post-t3.md` §2B le suppose | Un parcours d'exploitation écrit avec un opérateur : qui enrôle, sur quel poste, en combien de minutes |
| **Énergie et temps d'antenne** | Sur LoRa EU868, le duty cycle réglementaire (de l'ordre de 1 % sur plusieurs sous-bandes, [Non vérifié] ici, sources déjà listées dans LIMITES [LORA-EU868]) limite le débit bien plus que les 200 o. Les signes de vie, demandes de parents et réponses de garde coûtent du temps d'antenne | Calcul du temps d'antenne par opération et par facteur d'étalement, puis consommation sur une carte réelle (classe 0/1, D-131) |
| **Observabilité** | Sans métriques, un intégrateur ne peut ni diagnostiquer ni accepter. `mx-metrics` est prévu en T6 (D-057), la console #144 en T6/T9a | Liste des 5 indicateurs qu'un opérateur demande (âge de la dernière position, file `Flash`, retard de rattrapage…) |
| **Reprise après panne** | Redémarrage, carte SD corrompue, nœud restauré depuis une sauvegarde (équivoque, #89). Tranche T7a | Scénario `mx-sim` « crash + restauration ancienne », mesure du temps de reprise |
| **Provenance des traces terrain** | Aucune trace réelle de réseau dégradé dans le dépôt. Les scénarios T6 seraient synthétiques et l'écart simulation/terrain inconnu avant T13 | Au moins une trace publique ou partenaire (débit, perte, coupures), avec licence de réutilisation. Les 51 fixtures CoT du TAKPacket-SDK sont une source de tailles, pas de dynamique réseau |
| **Interopérabilité** | CoT (D-125), MAVLink (qui a sa propre signature de message, [Non vérifié] ici), formats propriétaires | Matrice « hôte → champs obligatoires → taille → palier » pour 2 hôtes réels |
| **Coût d'intégration** | Rust seul, sans C ABI ni UniFFI au plan, tandis que les hôtes sont en Go (HYDRIS), Kotlin (ATAK) ou C. D-064 vise une intégration en moins d'une heure (T15) | Essai chronométré avec un développeur extérieur sur `INTEGRATION.md` dès T9a |
| **Critères d'adoption** | Licence (Apache 2.0 contre GPL pour Meshtastic : un atout réel pour l'industrie), support, certification (FIPS/ANSSI, R-9), pérennité d'un projet porté par une seule personne | Questions directes aux intégrateurs (Q4) : critères éliminatoires |
| **Mesure comparative contre le substitut** | Le chiffre clé n° 4 compare à HYDRIS, devenu optionnel (D-132). Il n'existe aucune comparaison avec Meshtastic + ATAK, le substitut réel du pilote 1 | Scénario « 10 min de coupure, 5 nœuds, CoT » : perte et reconvergence, CoT sans état contre mx. À cadrer en T6 si l'utilisateur le retient |

---

## 7. Hypothèses que je n'ai pas pu vérifier

- **Dhava.** [Publié, partiel] Moteur de synchronisation « DDIL » en Python sur PyPI : horloges vectorielles, SQLite en WAL, priorité `P0`. Non vérifiés : AES-256-GCM, l'échelle P0-P4, LWW, la maturité. La page PyPI est bloquée par un défi JavaScript.
- **Limite de Ditto.** Le « 256 KiB » n'est pas vérifié ; la documentation donne une limite dure de 5 MiB. Le seuil souple et le prix d'Enterprise (sur devis) ne sont pas vérifiés.
- **Introuvables** : Darkmesh (le plus proche : *darkwire*, hackathon Bitcoin 2025), AEGIS-MESH, scgraph / « Stochastic Contact Graphs IEEE 2026 » (le plus proche : RUCoP, 2021), JET Connectivity, « MAPS Messaging Estonie » (seul Viasat MAPS apparaît).
- **Acteurs vérifiés en partie** :
  - Green Communications : existe, mais déploiement hospitalier non confirmé ;
  - Beechat : basé à Londres, la mention « Finlande » n'est pas vérifiée ;
  - UNIFIER : existe, budget non vérifié.
- **Non vérifiés faute de recherche** : DETERMINISTIC6G, verified-sabr, PictoMesh, ResQNet, HaLert, INSPIRA6G, les chiffres sur le Rwanda, smongo.
- **MeshCore « 64 sauts »** : 64 est la taille maximale du chemin en octets (`MAX_PATH_SIZE`). Cela fait 64 sauts avec des empreintes de 1 o selon une documentation de fork ; le README officiel dit seulement « configurable ».
- **Willow** : l'état de son protocole de synchronisation dans `willow25` en 2026 n'est pas confirmé.
- **Gain « TAK Protobuf v2 + Zstd −60 à −80 % »** : non sourcé dans le dépôt.
- **Tailles CoT dans mx** (≈ 190 o au médian, ≈ 290 o au pire) : estimation à confirmer par la mesure.

---

## 8. Sources

**Dépôt (commit `1418801`)**
- `README.md`, `GLOSSARY.md` (entrée « Choix du lien »)
- `docs/PLAN.md` §1, §3, §4
- `docs/DECISIONS.md` : D-053, D-060, D-061, D-063, D-097, D-124, D-125, D-130, D-132, D-133, D-136
- `docs/ARCHITECTURE.md` §1-2, `docs/LIMITES.md` (L-4, L-9, veille), `docs/RESULTATS.md` (l. 205-208, 823-828), `docs/INTEGRATION.md`
- `docs/recherche/reflexion-post-t3.md`, `docs/recherche/pack-business-model-mx.md`
- `crates/*/src` (taille du code), issues #179-#184 et #144

**Web**
- Ditto : [limites de taille](https://docs.ditto.live/best-practices/document-size-limits), [plugin ATAK v1, mai 2025](https://www.ditto.com/blog/now-mission-ready-v1-of-the-edge-sync-plugin-for-atak-deploys-may-2025), [page produit ATAK](https://ditto.com/products/ditto-atak-plugin), [tarifs P2P](https://www.ditto.com/pricing/p2p-sync), [transports](https://docs.ditto.live/sync/concepts/transports-overview)
- Dhava : [PyPI](https://pypi.org/project/dhava/) (extrait de recherche seulement)
- Meshtastic : [TAKPacket-SDK](https://meshtastic.github.io/TAKPacket-SDK/), [protocole TAK](https://meshtastic.org/docs/software/apple/developer/tak-protocol/), [plugin ATAK](https://www.github.com/meshtastic/ATAK-Plugin)
- TAK : [takproto, description du protocole](https://takproto.readthedocs.io/en/latest/tak_protocols/), [crate `takproto`](https://docs.rs/crate/takproto/latest/source/src/framing.rs)
- MeshCore : [README](https://raw.githubusercontent.com/meshcore-dev/MeshCore/main/README.md), [FAQ](https://docs.meshcore.io/faq/?h=), [spécification non officielle](https://swaits.github.io/meshcore-spec/v0.1.0/print.html), [CNX Software](https://www.cnx-software.com/2025/07/19/meshcore-lightweight-alternative-to-meshtastic-for-lora-based-off-grid-messaging/)
- Reticulum : [dépôt](https://github.com/markqvist/Reticulum), [diapositives FOSDEM 2026](https://fosdem.org/2026/events/attachments/9NCWUR-reticulum_community_meetup_implementations_migration_and_future/slides/262533/reticulum_dimz1j8.pdf), [`reticulum-rs` (MIT)](https://docs.rs/crate/reticulum-rs/0.1.3)
- Beechat : [army-technology](https://www.army-technology.com/contractors/software/beechat-network-systems/)
- p2panda : [p2panda 0.6.0](https://docs.rs/crate/p2panda/0.6.0/source/README.md), [p2panda-encryption 0.5.1](https://docs.rs/crate/p2panda-encryption/0.5.1)
- Willow : [willow25](https://docs.rs/crate/willow25/0.5.0), [meadowcap](https://docs.rs/crate/meadowcap/0.3.2/source/README.md)
- Zenoh : [1.10](https://zenoh.io/blog/2026-08-17-zenoh-1.10/), [contrôle d'accès](https://zenoh.io/docs/manual/access-control/), [authentification (spécification)](https://spec.zenoh.io/spec/1.0.0/security/authentication.html)
- HYDRIS : [projectqai.github.io](https://projectqai.github.io)
- Green Communications : [c-its.developpement-durable.gouv.fr](https://c-its.developpement-durable.gouv.fr/en/acteurs/green-communications-2/)
- EUCCS : [Commission européenne, 30/09/2026](https://home-affairs.ec.europa.eu/news/new-eu-critical-communication-system-first-responders-2026-09-30_en?prefLang=fr), [Digital Strategy](https://digital-strategy.ec.europa.eu/en/news/commission-proposes-new-eu-critical-communication-system-first-responders)
- UNIFIER : [CORDIS 101309412](https://cordis.europa.eu/project/id/101309412)
- Viasat MAPS : [miroir de documentation, non officiel](https://docs-site-9m6.pages.dev/docs/protocols/viasat/maps-handling)
- Routage DTN incertain : [RUCoP](https://arxiv.org/pdf/2108.07092)
- Darkmesh (piste la plus proche, *darkwire*) : [Decrypt](https://decrypt.co/322192/project-send-bitcoin-without-internet-access)
