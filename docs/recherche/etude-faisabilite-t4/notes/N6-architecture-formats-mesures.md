> Note brute d'agent (étude de faisabilité du 2026-12-15, session Claude `422c698c`, commit `1418801`).
> **Ne décide rien.** Synthèse et arbitrages : [`../README.md`](../README.md).

Je consolide l'évaluation. Commit de référence : `1418801`, arbre propre, rien modifié.

# Architecture, formats et mesures : faisabilité

## 1. Faits de dépôt qui conditionnent tout le reste

- **Il n'existe aucun banc réel.**
  - Pas de `bench/`, pas de `tools/`.
  - `matrix` fait 16 lignes, `mx-transport-zenoh` 5, `mx-store-redb` 2.
  - `mx-transport-udp` et `mx-crypto-link` n'existent pas.
  - `mx-crdt`, `mx-sched`, `mx-custody`, `mx-sync` et `mx-fec` sont des squelettes (3 à 18 lignes).
- **Le simulateur modélise très peu le lien.**
  - `LinkParams` ne contient que `latency` et `loss` (‰) (`mx-transport-sim/src/lib.rs:69-71`).
  - Il n'a ni débit, ni file de sortie, ni fenêtre de disponibilité (D-055 est prévu en T6).
  - Une seule horloge virtuelle sert tous les nœuds.
  - Les bancs existants sont des bancs CPU (`mx-sim/benches/insertion.rs`, `anomalie.rs`, `mx-crypto/benches`), plus l'exemple `mx-core/examples/etude_hlc`.
- **Le moteur n'émet que des opérations seules.**
  - `emission.rs` produit les formes 3, 5, 0 ou 2, jamais les formes 1 ou 4 (lots).
  - À l'écriture locale, la trame est construite une fois avec le `frame_budget` du nœud, puis clonée vers tous les liens (`engine.rs:357-362`).
  - Les lots sont donc décodés et vérifiés à la réception, mais jamais émis.
  - Le budget est un champ unique d'`EngineConfig`. Les paliers « par lien » de D-130 ne sont pas portables en l'état. `Scheduler::next_frame(budget_bytes)` (`mx-ports`) est le point prévu en T5.
- **Format.**
  - `FORMAT §10` gèle les formes 0 à 5, les contextes et le registre.
  - `§11` (la trame) est hors gel : les types `02`..`ff` sont libres, ce qui permet d'ajouter trames composites et trames de contrôle sans toucher à l'enveloppe. D-130 le dit pour `NameHint`.
- **CI.**
  - `scripts/ci.sh` enchaîne fmt, clippy, tests, `check-deps`, `check-core-lints`, `check-hygiene`, `check-docs`, doc et `stamp-ci`.
  - `ci.yml` ajoute `mutants`, `fuzz-build` et l'étendue par PR (`ci-scope.sh`).
  - `docs/FORMAT.md` est relu par `format_md.rs` : ses exemples hexadécimaux sont des tests.
  - Je n'ai trouvé aucune référence au tag `format-v1` dans `xtask/`, `scripts/` ni `.github/`.

## 2. Évaluation proposition par proposition

| Proposition | Comparaison aux décisions et au PLAN | Coût et gain | Statut |
|---|---|---|---|
| **Banc Docker minimal avant T4** (5 nœuds, 1 kbit/s, 30 % de perte, coupure de 10 min, une alerte Flash) | Contredit D-133 (palier MVP, outillage reconduit pour T4–T6) et D-136 (Docker en T9a, proxy userspace pour R-15). | Coût élevé : il faudrait un binaire de nœud, un transport et un proxy chaos. Gain : un banc qui ne ferait tourner que `mx-sim` ou un transport inexistant. | **À différer** (version Docker) |
| Variante « banc minimal dans `mx-sim` » (même scénario, sans Docker) | Cohérent avec D-120 et D-136 (scénarios pilotes civils en T6). | Faible coût si on ajoute un débit de lien et des horloges par nœud au simulateur. Seuls le CPU, la causalité et la perte sont mesurables, pas le délai Flash (voir §3). | **Faisable sous conditions** |
| **Calendrier des chiffres clés** (T4 Flash, T5 faux rejets, T6 RTT, T7 tombstones) | Le PLAN fixe d'autres tranches (D-060, D-132). Le chiffre n° 3 (délai Flash p50/p99) est en T11 ; T5 mesure seulement « délai Flash sous saturation Routine, un lien ». | Déplacer le délai Flash en T4 est impossible : aucun ordonnanceur avant T5. | **Déjà décidé** pour le calendrier ; **incompatible en l'état** pour « T4 : délai Flash » |
| **Format v2 « lot-first »** | Contredit D-130 et `FORMAT §10` (nouvelle version d'enveloppe). D-094 (auteur en facteur) a été abandonné. D-018 a écarté le lot comme forme par défaut. | Voir ci-dessous. Gain réel mais limité aux liens ≥ 1 000 o. | **À différer** |
| **Geler le format v1 avec 100 vecteurs** | Déjà décidé : tag `format-v1`, `FORMAT §10`, requalifié `v1-rc` jusqu'à T9a (D-130). | Les vecteurs existent déjà, mais « 100 » n'est pas un chiffre du dépôt : environ 101 fonctions `#[test]` dans les 7 fichiers de format, 18 blocs hex dans `FORMAT.md`, 12 vecteurs d'errata RFC 8032 (compte de fonctions, pas de vecteurs). | **Déjà décidé** |
| Contrôle « toute modification casse la CI » | Les tests de vecteurs échouent déjà si l'encodage change. Aucun contrôle ne compare au tag `format-v1` lui-même. | Une vérification du diff des fichiers de vecteurs contre le tag serait peu coûteuse. | **Faisable à étudier** |
| **Fusionner `mx-dag` + `mx-crdt`** | D-129 vient d'extraire `pending` de `mx-dag` vers `mx-engine`. `mx-crdt` est vide ; `mx-dag` fait 137 lignes. | Gain non mesuré. Coût : `check-deps` (`rules.rs`, `CORE` à 10 crates, `WHITELIST` à 6 lignes) et la liste blanche de DECISIONS à modifier. | **À différer** (revue post-T6) |
| **Fusionner `mx-sched` + `mx-custody`** | Les deux implémentent des traits distincts (`Scheduler`, `CustodyPolicy`) ; D-054 les sépare. Squelettes vides. | Aucun gain mesurable aujourd'hui. | **À différer** |
| **Fusionner `mx-store-mem` + `mx-store-redb`** | `mx-store-mem` est dépendance de test de `mx-engine` et `mx-dag` (`allowed_in_tests`). `redb` est sur la liste noire du cœur ; R-13 confine les dépendances lourdes aux adaptateurs. | Une fusion avec feature mettrait `redb` dans l'arbre de tout consommateur de `--all-features` (la CI l'utilise). Je n'ai pas vérifié si la liste noire s'applique aux dépendances de test. | **À différer** |
| **Objectif de 12 crates** | Le workspace en a 18. Les trois fusions donnent 15. Le PLAN prévoit encore `mx-crypto-link`, `mx-transport-udp` et `mx-link`, soit 18 après les trois fusions. | Je ne peux pas atteindre 12 avec les fusions proposées : il faudrait supprimer des crates non cités (`mx-fec`, `mx-adapter-hydris`, `mx-sync`…). Aucune mesure de coût de maintenance dans le dépôt. | **Insuffisamment étayé** |

### Gain du lot, mesuré (`RESULTATS.md:279-337`, tranche 2, enveloppes en octets)

| Contenu | Forme | Enveloppe totale | Surcoût par opération |
|---|---|---|---|
| `obs` 64 o | unitaire compressée (nom court) | 161 o | 97 o |
| `obs` 64 o | lot N = 10 | 1 000 o | 36 o |
| `obs` 64 o | lot N = 50 | 4 721 o | 30,4 o |
| `state2` 32 o | unitaire compressée | 163 o | 131 o |
| `state2` 32 o | lot N = 10 | 1 020 o | 70 o |

- **Octets.** À N = 10, le lot divise le surcoût par un facteur 2,7 pour l'`obs` et 1,9 pour le `state2`. Il faut un lien ≥ 1 000 o (palier 3).
- **Estimation d'opérations par trame de 1 200 o** (analyse à partir de ces tailles, non mesurée) : environ 12 en lot d'`obs` (1 000/10 = 100 o par op) contre environ 7 en trames composites d'opérations unitaires (161 o par op, `reflexion-post-t3.md` §B4).
- **CPU (mesuré, tranche 3).** 173 000 à 226 000 ops/s en lot de 50, contre 17 400 à 18 400 en unitaire (10 à 12 fois). Mais le surcoût du moteur reste de 2 à 3 µs par opération : le lot amortit la signature, pas le moteur.
- **Relais.** Un lot ne se relaie pas seul sans preuve (forme 5) : 301 à 373 o en `obs` et `state2` pour N de 10 à 50. Cette taille tient au palier 2 (≤ 400 o), pas au palier 1.
- **Coût d'un « lot-first ».** C'est une nouvelle version d'enveloppe : les formes 1, 2, 4 et 5 existent déjà dans le v1. Un `Flash` isolé ne doit pas attendre un lot (D-018). Ce qui manque est la **politique d'émission** : une opération du moteur plus un ordonnanceur. Elle ne demande pas de v2.

## 3. Mesures : ce qui est faisable où

Les graines suivent les conventions du dépôt : 5 graines et `MX_RUNS` pour les bancs CPU, 1 000 graines pour l'étude de modèle HLC, grille D-056 pour la réconciliation. Médiane et p99 partout (étape 7 de CLAUDE.md).

| Mesure | Faisable dans `mx-sim` maintenant ? | Ce qui manque | Ligne de base | Graines | Métriques |
|---|---|---|---|---|---|
| **Délai Flash p50/p99** | **Non** | Un ordonnanceur (T5), un débit de lien et une file dans `mx-transport-sim`. Le moteur envoie tout immédiatement à tous les liens. La priorité n'a aucun effet aujourd'hui. | FIFO sans priorité, même charge, même débit (le moteur actuel en est l'équivalent) | 30 graines minimum pour que p99 ait des échantillons (analyse, à fixer au PRD) | Délai écriture → `Publish` chez les k autres nœuds, profondeur de file, taux de livraison, octets émis |
| Idem, 5 nœuds à liens hétérogènes | Non | `mx-link` (T11), plusieurs liens par paire (T6) | Idem | Idem | Chiffre clé n° 3 |
| **Faux rejets HLC** | **Partiellement.** Le modèle tourne déjà (`etude_hlc`, 1 000 graines, 1 à 10 jours). Au niveau moteur, il faut une horloge par nœud dans `mx-sim`. | Horloge par nœud ; règle T4 non décidée | Règle actuelle (plafond fixe 5 000 ms), mesurée | 1 000 (modèle) ; 30 (moteur) | Paires et émetteurs rejetés, opérations abandonnées, descendants bloqués, avance imposée à un nœud |
| **Réconciliation** | **Non** | `mx-sync` (T6) ; fenêtres de disponibilité ; débit | `NaiveHeads` (D-056) ; `negentropy` en oracle de test ; Rateless IBLT en évaluation (D-062) | Grille D-056 : 10k, 100k, 1M opérations × 0,1, 1, 10 % de différence, perte de 5 à 50 % | Octets, allers-retours, temps, convergence, part de réémissions |
| **Croissance CRDT** | **En partie, après `mx-crdt` (T4)** | Comptage mémoire (aucun allocateur instrumenté), partitions (pas d'API de coupure) ; oracle de livraison pour contourner l'absence de T5 et T6 | État complet (D-060), journal sans purge | 30 graines à 50 nœuds | Octets d'état matérialisé et de métadonnées, par rapport aux éléments vivants et aux opérations |
| CPU et chemin chaud | **Oui** | Rien | Mesures T3 et PR #225 (`RESULTATS.md:1031+`) | 5 graines | µs par opération |
| Latence réelle, surcoût réel | **Non** | `mx-transport-udp` et `mx-crypto-link` (T8) ; Zenoh adapté | Essai D-048 déjà fait : 10 à 65 o ajoutés par Zenoh | À définir | En-tête mesuré par protocole |
| Écarts simulation contre banc | **Non** | Banc complet (T13), proxy chaos (T9a) | Résultats `mx-sim` | À définir | Écarts expliqués |

### Point de méthode issu des mesures existantes

Le rejeu #225 (`RESULTATS.md:1056-1062`) relève que `MemStore::heads` filtre linéairement `state_ops[entity]` à chaque insertion. Avec 10 000 opérations sur **une seule entité**, l'insertion coûte 305,8 µs contre 55,4 µs (×5,5). `RESULTATS.md` annonce une issue dédiée ; je ne la vois pas parmi les 16 issues ouvertes (elle peut être fermée ou non créée).

Conséquence : toute mesure à 10 000 opérations sur une entité mesurerait cet artefact. À éviter, ou à répartir sur plusieurs entités tant que l'index incrémental n'est pas livré.

## 4. Les trois paliers de trames

| | Palier 1 : 200 o | Palier 2 : 256–400 o | Palier 3 : 1 200 o |
|---|---|---|---|
| Statut | Défaut (`DEFAULT_FRAME_BUDGET = 200`) | Décidé (D-130), pas encore exercé | Décidé (D-130), pas encore exercé |
| Ce qui entre (mesuré, D-080) | 1 opération compressée : `obs` 161 o, `state` à 2 parents 163 o, enveloppe max 196 o | 1 opération plus grosse (entité CoT/HYDRIS de 176 à 251 o, D-132) ; une preuve de lot jusqu'à N = 50 (371 à 373 o) | Lot de 10 à 12 opérations (≈ 1 000 o) ou 7 opérations unitaires en trame composite (estimation) |
| Code actuel | Seul palier exercé : une opération par trame | Le budget est un paramètre : la même émission passe | Idem : sans trame composite ni émission de lot, la place reste vide |
| Ce qui manque | — | `mx-sched` (T5) pour les trames composites ; budget par lien | `mx-sched` ; politique d'émission des lots ; budget par lien |
| Contrainte multi-sauts | Une opération reçue en lot ne se relaie pas seule sans preuve (forme 5, > 200 o) | Preuve relayable jusqu'à N = 50 | Lots réservés au backbone (D-130) |

**Remarque.** Les trois paliers sont aujourd'hui une valeur de `frame_budget` : la différence d'efficacité n'apparaît qu'avec les trames composites et l'émission de lots (T5). Le palier 3 n'apporte rien de mesurable avant cela.

## 5. Ce qui réduit réellement un risque ou un coût identifié

**À retenir (risque établi dans le dépôt) :**
1. **Modèle de lien dans `mx-sim`** (débit, file de sortie, horloge par nœud). Il débloque le délai Flash, les faux rejets au niveau moteur et la croissance CRDT. Risque levé : R-6 (réémissions), L-4, L-5. Coût : limité à `mx-sim` et `mx-transport-sim`, hors cœur. Il précède naturellement T5 et T6.
2. **Mesurer `MemStore::heads` à plusieurs entités** (ou livrer l'index incrémental avant les mesures). Risque levé : artefact de 5,5× sur les mesures de croissance.
3. **Politique d'émission de lots**, sans changer de version : activer les formes 1, 4 et 5 déjà décodables dans `mx-sched` sur les paliers ≥ 1 000 o. Gain mesuré : jusqu'à environ 60 o par opération, 10 à 12 fois moins de signatures par opération. Risque : latence d'un `Flash`, donc à réserver au rattrapage (D-130).
4. **Vérification du diff des vecteurs contre `format-v1`**, si l'utilisateur le souhaite. Le risque que « un octet change sans que la CI le voie » est déjà couvert par les tests de vecteurs ; le contrôle contre le tag couvre le cas où on modifie en même temps l'encodage et le vecteur.

**À ne pas retenir en l'état :**
- Banc Docker avant T4 : coût élevé pour un gain nul (aucun nœud réel).
- Format v2 lot-first : les lots sont déjà au format ; le risque est la politique d'émission, pas la version.
- Fusions de crates et cible de 12 : aucun risque identifié, aucune mesure de coût de maintenance. Le coût est certain : `rules.rs`, la liste blanche de DECISIONS et les contrôles de mutation par crate du cœur.

## 6. Arbitrages pour l'utilisateur

1. Ajouter à `mx-sim` un débit de lien et une horloge par nœud avant T5 (D-090 situe le scénario L-4 complet en T6), ou attendre T6.
2. Corriger `MemStore::heads` avant la mesure de croissance CRDT, ou répartir la charge sur plusieurs entités.
3. Activer l'émission de lots sur les paliers ≥ 1 000 o en T5, ou la reporter à T6 avec la réconciliation.
4. Maintenir le report des fusions de crates à la revue post-T6 (PLAN §1), ou abandonner l'objectif de 12.
5. Ajouter un contrôle de diff des vecteurs contre le tag `format-v1`.

## 7. Limites de cette évaluation

- Aucun benchmark n'a été exécuté : tout vient de la lecture du code, de `RESULTATS.md` et de la CI.
- Je n'ai pas vérifié si la liste noire de `check-deps` s'applique aux dépendances de test, ni lu `pending.rs`, `xtask/src/rules.rs` en détail, ni les tests de fuzz.
- « Environ 101 fonctions `#[test]` » compte des fonctions, pas des vecteurs ; plusieurs fonctions de `compressed.rs` et `compressed_batch.rs` peuvent partager les mêmes vecteurs.
- Les gains « 12 contre 7 opérations par trame » et la latence d'un lot sont des estimations d'analyse, pas des mesures.
- Les fichiers lus : `crates/mx-engine/src/{engine,emission}.rs`, `crates/mx-ports/src/lib.rs`, `crates/mx-store-mem/src/lib.rs`, `crates/mx-sim/src/lib.rs`, `crates/mx-transport-sim/src/lib.rs`, les `Cargo.toml` du workspace, `scripts/ci.sh`, `scripts/ci-scope.sh`, `scripts/mesures-tranche-3.sh`, `.github/workflows/ci.yml`, `xtask/src/rules.rs`, `docs/FORMAT.md` (§0, §2.3-2.4, §10, §11), `docs/RESULTATS.md` (tailles, tranche 3, rejeu #225), `docs/PLAN.md`, `docs/DECISIONS.md` (D-018, D-046, D-054, D-062, D-129 à D-136).
