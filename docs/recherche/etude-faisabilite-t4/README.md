# Étude de faisabilité de la « Synthèse — Discussion sur mx » : propositions P01 à P20

> **Date** : 2026-12-15. **Commit étudié** : `1418801` (avant la fusion de #227, `no_std`).
> **Portée** : document de cadrage et de challenge. **Il ne décide rien.** Seules les décisions
> `D-NNN` de [`docs/DECISIONS.md`](../../DECISIONS.md) font foi.
> **Consigne pour les agents** : à lire, avec [`../reflexion-post-t3.md`](../reflexion-post-t3.md) et
> [`docs/LIMITES.md`](../../LIMITES.md), avant les cadrages `/grill-with-docs` des tranches 4, 5, 6 et
> 8, et avant la revue d'architecture post-T6. Chaque point retenu est re-challengé avec
> l'utilisateur en questions cliquables, puis devient une décision `D-NNN`.

## Contenu du dossier

| Fichier | Contenu |
|---|---|
| `README.md` (ce fichier) | Synthèse de l'orchestrateur : propositions P01 à P20, désaccords, recommandations par tranche, arbitrages |
| [`source-synthese-deepseek-2026-12-14.tex`](source-synthese-deepseek-2026-12-14.tex) | Document étudié. Il est **tronqué** à la ligne 365, n'a pas de bibliographie et ne cite aucune source |
| [`notes/N1-usages-concurrents-integration.md`](notes/N1-usages-concurrents-integration.md) | N1 : usages civils, valeur, concurrents, intégration |
| [`notes/N2-routage-probabiliste-mx-mesh.md`](notes/N2-routage-probabiliste-mx-mesh.md) | N2 : routage probabiliste et `mx-mesh` |
| [`notes/N3-signatures-lots-chiffrement.md`](notes/N3-signatures-lots-chiffrement.md) | N3 : signatures, lots Merkle, chiffrement de lien, E2E |
| [`notes/N4-revue-generale.md`](notes/N4-revue-generale.md) | N4 : revue générale de toutes les pistes |
| [`notes/N5-modele-temporel-crdt-revocation.md`](notes/N5-modele-temporel-crdt-revocation.md) | N5 : modèle temporel, CRDT, tombstones, révocation |
| [`notes/N6-architecture-formats-mesures.md`](notes/N6-architecture-formats-mesures.md) | N6 : architecture, formats, mesures |

Les six notes ont été écrites en lecture seule par trois sessions Claude. Elles ont vérifié les
affirmations externes sur le Web ; l'orchestrateur ne les a pas revérifiées. Il a en revanche
contrôlé dans le dépôt les faits marqués « vérifié » ci-dessous.

Types de preuve : **R** fait du dépôt · **X** source externe · **M** mesure · **E** estimation ·
**O** opinion ou analyse.

## A. Résumé

1. **Le document surévalue l'état du projet.** Il annonce « cinq propriétés validées fin T3 ». En
   réalité, `mx-crdt`, `mx-sched`, `mx-custody`, `mx-sync` et `mx-fec` sont des squelettes, et
   `mx-crypto-link` et `mx-transport-udp` n'existent pas.
2. **La moitié des pistes est déjà tranchée ou déjà au plan** : gel du format (D-130), chiffres clés
   (D-060, D-132), lots Merkle (D-018, D-130), levée du rejet HLC sur `state` et `_mx` (ligne T4 de
   `PLAN.md`).
3. **Quatre pistes heurtent des décisions en vigueur** : banc Docker avant T4 (D-133), abandon de
   l'HLC (`FORMAT §10`, D-028), E2E dès la v1 (D-089, D-108, D-134), pile `mx-mesh` qui route
   (`GLOSSARY.md`, D-053).
4. **Pour T4, la valeur est dans les constats faits sur le code** (N5, N6) : admission dépendante
   de l'heure du récepteur, `obs` sans DAG face à `max_clock_pull`, OR-Set et `MAX_PARENTS = 3`,
   `answer` qui ignore l'horizon de révocation, `obs` détruite par `MemStore`, `MemStore::heads`
   en O(K). Voir §C.
5. **Signal stratégique** (N1) : pour le pilote 1 (secours ATAK), le substitut existe et est
   ouvert. Meshtastic et son TAKPacket-SDK (GPL-3.0) font tenir du CoT sous un plafond de 225 o
   (médiane de 93 o selon N1, non confirmée : voir §I). La différence défendable de mx tient à la convergence après partition, à la
   révocation à horizon et à la garde, c'est-à-dire aux tranches 4 à 6, pas encore livrées. Le
   besoin d'un intégrateur n'est pas prouvé (D-097, D-132). Piste à discuter, non décidée :
   assumer mx comme couche de confiance et de convergence au-dessus d'un maillage existant, ce qui
   est le repli déjà écrit dans D-097.

## B. Propositions

| ID | Proposition (§ du document) | Avis des agents | Situation du dépôt et D-NNN | Preuves | Statut proposé | Tranche |
|---|---|---|---|---|---|---|
| P01 | Piste 1 : mesurer avant d'optimiser (5 nœuds, 1 kbit/s, 30 % de perte, coupure de 10 min, `Flash`) | N4, N6 : Docker à différer ; même scénario dans `mx-sim` faisable sous conditions. N6 : ajouter débit et horloge par nœud est peu coûteux | Aucun nœud réel. `mx-sim` : latence et perte seulement, une horloge (R vérifié). Docker en T9a (D-133, D-136) | R, O | Sous conditions (`mx-sim`) ; à différer (Docker) | T4 à T6 ; T9a |
| P02 | Piste 2 : abandonner l'HLC pour un modèle causal pur ou une horloge vectorielle bornée | N4, N5 : abandon incompatible (HLC dans l'`OpId`, `SyncKey`, D-028). Horloge vectorielle ≥ 250 o à 50 nœuds (E). Levée du rejet sur `state`/`_mx` : sous conditions ; `max_clock_pull` : à étudier | Règle à décider en T4 (D-090), déjà dans la ligne T4 du PLAN. Faux rejets à ±20 ppm : 3,3 % des paires à 2 j, 13,3 % à 3 j, 37,1 % à 10 j | R, M, E | Incompatible (abandon) ; déjà décidé (levée) | T4 |
| P03 | Piste 3 : format v2 « lot-first » | N3 : incompatible (forme 5 à N = 10 : 301 o). N4 : décidé ou à différer. N6 : le gain est une politique d'émission. Lots : 36 o/op à N = 10 contre 97 o | Formes 1, 2, 4, 5 déjà au format, jamais émises (R). Lots sur liens ≥ 1 000 o (D-130) ; unitaire par défaut (D-018) | R, M, E | Incompatible (format) ; à étudier (émission) | T5 ou T6 |
| P04 | Piste 4 : borner la croissance CRDT (10 000 ops, 50 nœuds, 30 %) | N5 : aucune borne démontrable avant la purge ; mesure partielle en T4 avec oracle ; protocole E1 à E5, critères S1 à S5. N6 : l'artefact `heads` fausse une mesure sur une entité | Mesure T4 du PLAN : delta contre état complet, 1 000 entités seulement. R-10, L-5 | R, M, O | Sous conditions (mesure) ; à différer (borne) | T4 ; T7a |
| P05 | Piste 5 : E2E DCGKA ou BeeKEM dès la v1 si < 30 o/op | N3 : incompatible ; le seuil ignore le plan de contrôle (≈ 1,6 Ko par événement à 20 membres, E), la confidentialité persistante et la fusion par les relais. N4 : à différer | D-089, D-108, E2E en T15 (D-133, D-134). audit de `p2panda-encryption` incertain (X, §I) | R, X, E, O | Incompatible (v1) ; à différer | T15 |
| P06 | Piste 6 : fusionner des crates, 12 au maximum | N4, N6 : 18 crates, 15 après fusions, 18 avec les crates prévues. Coût certain, gain non mesuré | D-129 ; revue d'architecture (D-052) | R, O | Insuffisamment étayé (12) ; à différer | Post-T6 |
| P07 | Piste 7 : README « Why mx » | N1, N4 : seulement le livré et mesuré, le reste « prévu (Tn) » | `pack-business-model-mx.md` §2 ; D-136 | R, O | Sous conditions | Après les preuves de besoin |
| P08 | Piste 8 : Docker Compose avant T4 | N4, N6 : coût élevé, gain nul sans nœud réel | D-133 : Docker en T9a | R, O | À différer | T9a |
| P09 | Piste 9 : gel v1 avec 100 vecteurs en CI | N4, N6 : fait (tag `format-v1`) ; « 100 » n'est pas un chiffre du dépôt ; un contrôle contre le tag serait peu coûteux | D-130 (`v1-rc` jusqu'à T9a) | R | Déjà décidé ; contrôle à étudier | T9a |
| P10 | Piste 10 : un chiffre clé par tranche | N4 : numérotation fausse. N6 : délai `Flash` impossible en T4, pas d'ordonnanceur | D-060, D-132 ; délai `Flash` en T11 | R | Déjà décidé | — |
| P11 | `mx-mesh` comme pile de routage propre (§8) | N1, N2 : incompatible. N4 : à différer ou incompatible | « mx ne route pas » (`GLOSSARY.md`, D-053) | R, O | Incompatible | — |
| P12 | Adaptateur de transport conscient de la sémantique au-dessus de MeshCore ou Reticulum (§8) | N1 : à étudier, prototype jetable. N2 : principe décidé (D-069), transport à choisir. N4 : prototype sous conditions | Port `Transport` en trames binaires ; repli D-097 | R, X, O | Déjà décidé (principe) ; à étudier | Hors dépôt avant, T8 au plus tôt |
| P13 | Routage probabiliste : contacts stochastiques, CGR, Monte-Carlo, POMDP, PRoPHET (§9) | N2 : problème mal posé (mx réplique, ne livre pas vers une destination) ; chiffres introuvables ; contacts manipulables (R-14) ; expérience `mx-sim` conçue | Fenêtres de contact en T6 (D-055) ; le moteur ne relaie pas (D-114) | X, O | Insuffisamment étayé ; à différer | Après T6, T11 |
| P14 | Métadonnées de contact (+8 à 16 o, ou trames de contrôle) | N2 : +8 à 16 o incompatible (D-080) ; table de 200 à 500 o hors palier 1 | `FORMAT §11` | R, E | Incompatible (données) ; insuffisamment étayé (contrôle) | Après T6 |
| P15 | Alternatives à Ed25519 : MAC, BLS, post-quantique (§1.3) | N3 : MAC casse horizon, équivoque, accusés ; BLS hors FIPS ; sur MCU, c'est le CPU qui limite | D-026 à D-028, D-087, L-6 | R, M, X | Déjà décidé | T4 (profil contraint, D-131) |
| P16 | Scénarios : secours, zones isolées, robotique, maritime, industrie | N1 : 3 pilotes décidés ; zones isolées non étayées ; industrie amenderait D-136 | D-124, D-136 | R, X, O | Déjà décidé (3) ; reste insuffisamment étayé | Entretiens |
| P17 | Comparatifs concurrentiels (§3) | N1, N2, N4 : acteurs introuvables, chiffres faux | L-9 | X | Insuffisamment étayé | Veille |
| P18 | « La seule bibliothèque… » (§7) | N1 : tient comme combinaison datée, en partie non livrée | L-9 | X, O | Insuffisamment étayé | Après T6 |
| P19 | Attaques 1, 7, 10 : besoin, substitut, marché | N1 : substitut Meshtastic + TAKPacket-SDK ; HYDRIS a son maillage ; 5 critères de preuve. N4 : session Business Model jamais faite | D-097, D-132 ; tâche 4.1 de `todo-avant-tranche-4.md` | R, X, O | À étudier (hors code) | Avant T6 |
| P20 | « Cinq propriétés validées » (§1.1) | N1, N3, N4 : faux | Taille des crates (R vérifié) | R | À corriger | — |

## C. Désaccords et constats hors document

**Désaccords entre agents.**

1. *Concurrents.* Dhava : N1 trouve une page PyPI, N4 rien. `scgraph` : N2 a lu le README GitHub
   (`juanfraire/scgraph`), N1 et N4 ne l'ont pas trouvé. Ditto « 256 KiB » : limite souple confirmée
   par N4, non par N1 ; tous deux disent que ce n'est pas une taille de trame.
2. *Licence de Reticulum.* Domaine public et `reticulum-rs` MIT (N1), passage au MIT non confirmé
   (N2), clauses anti-IA et « no harm » depuis avril 2025 (N4). À trancher en lisant les fichiers
   LICENSE officiels.
3. *Lot-first.* Les étiquettes diffèrent ; le fond concorde (politique d'émission). Reste le moment,
   T5 ou T6 : à trancher par une mesure des octets par opération livrée entre 5 et 50 % de perte.
4. *Enrichir `mx-sim` avant T6.* N5 et N6 le proposent ; D-090 place le scénario L-4 complet en
   T6 et D-133 reconduit la discipline d'outillage. C'est une question d'interprétation de D-133.
5. *Prototype d'adaptateur.* Maintenant hors dépôt (N1), pas avant T6 (N2), sous conditions (N4).
6. *Surcoût de l'E2E.* Estimé à 17 à 24 o/op (N3), non établi (N4).

**Constats hors document.**

| Constat | Source | Vérifié par l'orchestrateur | Tranche |
|---|---|---|---|
| `MemStore::heads` en O(K) : ×5,1 sur 10 000 ops d'une entité ; l'issue « dédiée » annoncée par `RESULTATS.md` n'existe pas | N6 | Oui | T4 |
| L'admission HLC dépend de l'heure du récepteur : pas de convergence forte sur `state` tant que le rejet s'applique | N5 | En partie | T4 |
| `answer` renvoie des opérations sans consulter l'horizon de révocation (D-028 : « non relayée ») | N5 | Non | T4 ou T5 |
| Après révocation, l'`obs` honnête précédente a été détruite par `MemStore` | N5 | Non | T4 |
| OR-Set : questions d'ancêtre dans le DAG ; `MAX_PARENTS = 3` ne cite pas les ajouts observés | N5 | Non | T4 |
| `fold_heads` émet des fusions à contenu vide, à lire comme `NoOp` | N5 | Non | T4 |
| D-134 en mode XChaCha : `obs` de 161 o + 42 o dépasse le palier 1 | N3 | Oui | T8 |
| D-134 ne coupe pas une session Noise à la révocation ; rotation PSK et partition longue | N3 | Oui | T8 |
| « TAK Protobuf v2 » (D-130, D-133) désigne le format Meshtastic (GPL) ; le protocole officiel est « TAK Protocol Version 1 » | N1 | Non | T9a (#179) |
| Docs de recherche : audit de `p2panda-encryption` non établi ; licence de Reticulum à revoir | N1 | Oui (§I) | Veille |

## D. Recommandations par tranche

**T4.**
1. Cadrer la règle HLC avec les constats de N5 : fenêtres `obs`, `state`, `_mx` et plafond de
   tirage séparés.
2. Ajouter au PRD les tests de propriété E2 (convergence) et E3 (révocation filtrée a priori), avec
   les critères d'arrêt S1 et S2 de N5.
3. Mesurer la croissance (E5) seulement si `heads` est corrigé ou si la charge couvre plusieurs
   entités.
4. Trancher `obs` après révocation et le filtre de relais d'`answer`.
5. Mesurer sur une cible contrainte (D-131), déjà prévu.

**T5 et T6.** Émission de lots sur le palier 3 (P03). Modèle de lien de `mx-sim` : débit, file,
horloge par nœud, coupures. Scénario comparatif contre Meshtastic + CoT. Revue post-T6 : crates
(P06), expérience de routage stochastique dans l'ordonnanceur et la garde (P13).

**T8.** Taille par mode et par palier, coupure de session Noise à la révocation, rotation PSK sous
partition. Choix d'un adaptateur multi-sauts existant (P12).

**T9a.** Nom exact du format TAK et licence des dictionnaires (#179). Gel `format-v1.0`.

**Hors code, avant T6.** Valider le besoin (P19), puis la page « Why mx » limitée au livré (P07).

**À ne pas retenir en l'état.** P05 en v1, P08, P11, P14 (extension des trames de données), la
cible de 12 crates.

## E. Arbitrages à poser à l'utilisateur

Les arbitrages marqués ★ conditionnent la tranche 4.

1. ★ Règle HLC : fenêtres séparées et `max_clock_pull` ; borne unique de 5 s ; ou étude d'un modèle
   causal pour une enveloppe v2.
2. ★ Croissance CRDT au PRD T4 : tests E2 et E3 plus mesure E5 ; tests seuls ; ou rien de plus que
   D-060.
3. ★ `MemStore::heads` : index incrémental avant les mesures ; charge répartie ; ou rien.
4. ★ `obs` après révocation : entité sans valeur jusqu'à la prochaine `obs` ; ou historique borné
   (rouvre #191).
5. ★ `mx-sim` en T4 (horloge par nœud, débit) ; ou T6, comme le prévoit D-090.
6. Lots : émission en T5 ou en T6, sans format v2.
7. E2E : T15 ; prototype hors dépôt après T6 ; ou rouvrir la v1.
8. T8 : marge du palier 1 contre XChaCha, coupure de session à la révocation, durée de partition
   tolérée par la rotation PSK.
9. Périmètre réseau : « mx ne route pas » ; adaptateur multi-sauts existant ; ou rouvrir D-053.
10. Prototype d'adaptateur MeshCore ou `reticulum-rs` : maintenant hors dépôt, en T8, ou après T9a.
11. Pilote 1 face à Meshtastic : au-dessus de Meshtastic ; CoT sur TCP et IP seulement ; ou changer
    de vitrine.
12. Validation du besoin : entretiens avec 3 à 5 opérateurs ; session Business Model 4.1 ; les deux ;
    ou aucune.
13. Page « Why mx » : livré seulement ; 7 différenciateurs avec « prévu (Tn) » ; ou attendre T6.
14. Corrections de la veille dans `LIMITES.md` : audit p2panda, licence Reticulum, nom TAK, chiffres
    des concurrents.
15. Crates : report post-T6 ; ou abandon de l'objectif de 12.
16. Contrôle des vecteurs contre le tag `format-v1` : maintenant ou en T9a.

## F. Références

Les sources externes sont à la fin de chaque note de `notes/`. Fichiers du dépôt les plus cités :
`docs/DECISIONS.md` (D-007, D-013, D-018, D-019, D-026 à D-028, D-053, D-055, D-060, D-069, D-080,
D-087, D-089 à D-091, D-097, D-108, D-114, D-124, D-125, D-129 à D-136), `docs/PLAN.md` (ligne T4,
R-7, R-10), `GLOSSARY.md` (« Choix du lien »), `docs/RESULTATS.md` (étude HLC, lots, `heads`),
`docs/FORMAT.md` §10 et §11, `docs/LIMITES.md`, `docs/SECURITE.md`, `crates/mx-core/src/hlc.rs`,
`crates/mx-engine/src/engine.rs`, `crates/mx-store-mem/src/lib.rs`, `crates/mx-sim/src/lib.rs`,
`crates/mx-transport-sim/src/lib.rs`.

## G. Relecture complémentaire (2026-12-16, `origin/main` = `205b3ed`)

**Faits de code de N5 et N6 confirmés** sur `origin/main` : admission HLC pour toutes les classes
(`engine.rs:745-754`) ; tirage d'horloge borné à `now + 5 000` ms ; `answer` sans registre ni
horizon (`engine.rs:484-532`) ; `is_authorized` seulement à la réception, aucune suppression dans
le `Store` ; `obs` précédente supprimée (`mx-store-mem/src/lib.rs:74-93`) ; `heads` linéaire
(`mx-store-mem/src/lib.rs:118-127`) ; fusions à contenu vide (`engine.rs:397-402`) ;
`parents_retry_limit = 3` (`engine.rs:62`) ; aucun contrôle d'HLC dans `mx-dag` ; `MAX_PARENTS = 3`.
Correction : #211 ne propose pas 8. Elle constate que `lost_parents.rs` fixe `RetryLimit(8)` alors
que le défaut est 3, et demande de prouver ce défaut à 30 % de perte ou de documenter la limite.
C'est `PLAN.md` (ligne T4) qui retient `RetryLimit = 8` avec backoff et jitter.

**Points T4 de `reflexion-post-t3.md` et `todo-avant-tranche-4.md` absents de la synthèse** :
- `_mx` émis sans parents, horizon admin calculé sur le dernier HLC observé (§2A, §2B) ;
- extension du port `Store` (D-051) (§2C) ;
- CRDT hybride et `fold_heads` en CBOR neutre (§2B, §4.1) ;
- `RetryLimit = 8` avec backoff et jitter (#211, §B2) ;
- amorçage à froid : `LinkUp` en `Flash`, `unverified` par classe, `NameHint` (§B1) ;
- `max_verifs_per_tick`, `MAX_RESOLUTION_TRIES` par classe, caches bornés (§4.5, D-131) ;
- portes Go/No-Go 1, 2, 4, 5 de `todo-avant-tranche-4.md` non cochées, alors que les refactors
  pré-T4 (#213 à #218) sont fusionnés.

**Écarts relevés.** Les taux de faux rejets de §B sont des **paires** ; `reflexion-post-t3.md` §2B
cite des **émetteurs** (43,75 % à 3 j). `reflexion-post-t3.md` §3.4 et §5 excluent les lots de
`mx-sched` en T5, alors que §D et §E.6 les envisagent en T5 ou T6. Les cinq propriétés sont en
§1.2 de `reflexion-post-t3.md`, pas en §1.1.

## H. Suites : cadrage de la tranche 4 (2026-12-16)

Le `/grill-with-docs` de la tranche 4 a tranché les arbitrages ★ et plusieurs points de §C et §G :
D-137 (règle HLC), D-138 (révocation : `obs` sans repli, aucun relais d'écriture révoquée, recalcul
immédiat), D-139 (ajout gagnant), D-140 (index des têtes, tests de convergence et de révocation,
courbe de croissance ; L-5 renvoyée au cadrage T7a), D-141 (8 relances, attente exponentielle avec
aléa), D-142 (profil de classe 0 en T4), D-143 (preuve du besoin avant le cadrage T6). La veille de
`docs/LIMITES.md` a été corrigée (Meshtastic, Reticulum) ; l'ambiguïté « TAK Protobuf v2 » est
signalée dans #179.

Le même jour, les arbitrages restants de §E et les propositions P12, P13, P16 et P17 ont été
tranchés : D-144 (mx couche de confiance et de convergence au-dessus des transports, ne route pas ;
vitrine T9a comparative), D-145 (E2E en T15, prototype de coût complet après T6), D-146 (page
« Why mx » limitée au livré), D-147 (lots en T6, contrôles du lien en T8, crates après T6,
vecteurs en T9a), D-148 (prototype MeshCore et expérience stochastique après T6, scénarios après
D-143, document source archivé sans autorité). **Aucun arbitrage de §E ne reste ouvert.**

## I. Vérification des faits contestés (2026-12-16)

Un agent a relu les sources primaires des points du §C sur lesquels les notes divergeaient.

| Fait | Résultat | Source |
|---|---|---|
| Licence de Reticulum (Python) | « Reticulum License » à restrictions d'usage : pas d'usage nuisible, pas de jeux de données d'IA ; date du texte actuel non établie | `github.com/markqvist/Reticulum`, fichier LICENSE |
| Licence de `reticulum-rs` | **EPL-2.0 ou GPL-2.0+**, pas MIT (N1 se trompait) ; parité visée avec Reticulum 1.5.2, interopérabilité non déclarée | `docs.rs/crate/reticulum-rs` |
| Licence de MeshCore | MIT ; charge utile maximale non trouvée | `github.com/meshcore-dev/MeshCore` |
| Dhava | existe : paquet PyPI `dhava` 0.1.0, moteur de synchronisation DDIL, Apache-2.0 (N4 se trompait) | `pypi.org/pypi/dhava/json` |
| `scgraph` | existe (miroir GitHub du dépôt GitLab) ; 1,3 s de sélection de route sur 14 640 contacts, millisecondes non revendiquées (N2 confirmé) | `github.com/juanfraire/scgraph` |
| TAKPacket-SDK | GPL-3.0 et plafond de 225 o confirmés ; **la médiane de 93 o n'apparaît pas** sur la page | `meshtastic.github.io/TAKPacket-SDK` |
| Audit de `p2panda-encryption` 0.5.1 | la mention « not yet received a security audit » n'a **pas** été retrouvée : point incertain | `docs.rs/p2panda-encryption/0.5.1` |

Conséquence pour un adaptateur hors IP : MeshCore (MIT) est le seul candidat dont la licence ne pose
pas de question ; Reticulum et `reticulum-rs` imposent des contraintes de licence à examiner.
