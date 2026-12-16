> Note brute d'agent (étude de faisabilité du 2026-12-15, session Claude `422c698c`, commit `1418801`).
> **Ne décide rien.** Synthèse et arbitrages : [`../README.md`](../README.md).

# Modèle temporel, CRDT, tombstones et révocations : faisabilité

Commit de référence : `1418801` (HEAD du worktree, arbre propre, rien modifié). Les faits viennent du dépôt. Les estimations et l'analyse sont signalées comme telles.

## 1. Ce que le code fait réellement

| Constat | Source |
|---|---|
| L'admission d'une opération reçue applique `Hlc::receive(op.hlc, now, max_drift)` à **toutes** les classes, `_mx` compris. Un échec devient `Refusal::Clock` : l'opération n'est ni insérée ni mise en attente. | `engine.rs:737-754`, `hlc.rs:62-77` |
| Après une admission, `self.clock = max(self, remote)+1`. L'horloge locale est donc tirée vers l'HLC reçu, au plus `now + 5 000 ms` (ms seulement, le compteur est exclu). | `engine.rs:708`, `hlc.rs:69-76` |
| Le DAG ne vérifie ni la monotonie de l'HLC le long des parents, ni rien de lié à l'HLC. Il vérifie seulement que les parents sont présents et de la même entité. | `mx-dag/src/lib.rs:100-119` |
| Une opération dont un parent a été refusé pour dérive reste en `AwaitingParents`. Elle est relancée `parents_retry_limit = 3` fois (1 s doublé : environ 7 s cumulées), puis abandonnée. | `engine.rs:55-63`, `pending.rs` (non relu en détail) |
| `is_authorized` est évalué **à la réception**. Une révocation reçue plus tard ne retire rien du `Store`. | `engine.rs:743`, `registry.rs:272-330` |
| `answer` (réponse à une demande de parents) renvoie les opérations du `Store` sans consulter le registre. | `engine.rs:482-494` |
| `MemStore::insert` détruit l'`obs` supplantée, qui sort de `ops`, de `keys` et de l'index auteur. Aucune suppression pour `state`. `cited` et `state_ops` croissent sans borne. | `mx-store-mem/src/lib.rs:66-110` |
| `mx-crdt` ne contient que la documentation du crate (18 lignes) : pas de fusion, pas de recalcul. | `mx-crdt/src/lib.rs` |
| Le registre fait l'union des enrôlements et garde le plus petit horizon par clé. `0` signifie coupure totale. Il est testé en proptest. | `registry.rs:320-330`, `tests/registry/convergence.rs` |
| `mx-sim` a une seule horloge virtuelle `now` pour tous les nœuds. Aucune dérive par nœud, aucune API de coupure : seuls `connect` avec `latency` et `loss` (en ‰) existent. | `mx-sim/src/lib.rs:110-111, 262, 313-315` ; `mx-transport-sim/src/lib.rs:69-71` |
| Les faux rejets ont été mesurés hors moteur, sur l'API `Hlc` : 16 nœuds, graines 0 à 999, dérive ±20 ppm. Le plafond est franchi dès 1,45 jour. | `RESULTATS.md:637-704`, `mx-core/examples/etude_hlc` |

Chiffres de l'étude HLC à ±20 ppm :

| Durée | Paires rejetées | Émetteurs touchés |
|---|---|---|
| 2 jours | 3,33 % (p99 10,83 %) | 18,75 % |
| 3 jours | 13,33 % | 43,75 % |
| 10 jours | 37,08 % | 81,25 % |

Le « 13–41 % en 2–10 jours » du document n'est donc pas exact. Une contagion de 5 000 ms d'avance sur un seul nœud est établie.

## 2. Faisabilité proposition par proposition

| Proposition | Statut | Garantie établissable | Conditions |
|---|---|---|---|
| Lever le rejet +5 s sur `state` et `_mx` | **Faisable sous conditions** (arbitrage T4, D-090) | Admission indépendante de l'horloge du récepteur | Voir §3 pour `obs`. |
| Priorité causale du DAG sur l'HLC | **Faisable sous conditions**, `state` seulement | Valeur d'un registre = fonction du seul ensemble d'opérations | Causalité limitée à une entité (`ForeignParent`). |
| `max_clock_pull` | **Faisable à étudier** | Borne l'avance imposée par un pair | Arbitrage contagion contre vivacité `obs` (§3). |
| Remplacer l'HLC par un modèle causal pur | **Incompatible en l'état** | — | Format v1 gelé ; HLC dans l'`OpId`, D-028, `obs`. |
| Horloge vectorielle bornée | **Insuffisamment étayé** | — | Voir §3. |
| CRDT hybride (Pure Op-Based sur DAG) | **Faisable sous conditions** | SEC si fonction pure de l'ensemble d'opérations | Voir §4. |
| Borne dure de croissance des tombstones | **À différer** pour toute borne ; **faisable à étudier** pour la mesure | Aucune borne n'est démontrable aujourd'hui | Purge T7a, déclaration de nœud mort, stabilité. |
| Recalcul après révocation à horizon | **Faisable sous conditions** | Résultat = op set filtré a priori | Voir §5. |
| Mesures 10 000 ops / 50 nœuds / pertes / partitions | **Faisables en partie en T4** | SEC, déterminisme d'admission, pente de croissance | Voir §6. |

## 3. Modèle temporel

**Admission non déterministe (analyse).** Le rejet dépend de l'heure physique du récepteur. Deux nœuds honnêtes admettent donc des ensembles d'opérations différents pour la même trame. La convergence forte (SEC) d'un état matérialisé exige qu'il soit une fonction de l'ensemble d'opérations. Tant que `DriftExceeded` s'applique à `state`, cette fonction diffère entre nœuds.

La perte est durable. Une opération refusée n'est ni conservée ni mise en attente, et ses descendants sont abandonnés après environ 7 s. Elle ne revient que par une réconciliation ultérieure (T6) ou une réémission.

**Priorité DAG sur HLC (analyse).** Elle est réalisable pour `state` si l'état se calcule depuis les têtes. Un descendant remplace toujours son ancêtre, et l'HLC ne départage que les têtes concurrentes, avec `(hlc, author, OpId)`. Le DAG n'impose aucun lien entre l'HLC d'un descendant et celui de ses ancêtres, donc rien ne casse si l'HLC local retarde.

Elle ne s'applique **pas** à `obs`. Une `obs` n'a pas de parents (D-007) : seul le LWW `(hlc, author, OpId)` arbitre. `MemStore` écarte silencieusement toute `obs` plus ancienne que la dernière (`AlreadyPresent`). Un nœud à horloge lente voit ses `obs` perdre contre un nœud en avance. Ce qui l'en protège aujourd'hui, c'est le tirage de son horloge locale vers l'HLC reçu.

**`max_clock_pull`, un arbitrage à deux faces (analyse).**
- Plafonner le tirage limite la contagion : l'avance de 5 s injectée chez un nœud honnête, chiffrée dans `RESULTATS.md`.
- Mais cela ôte aux `obs` d'un nœud lent le mécanisme qui les fait gagner. Pour `state`, la priorité DAG le remplace ; pour `obs`, rien.
- Tirage et fenêtre d'admission sont aujourd'hui confondus (même 5 s). Les découpler suppose de décider séparément la fenêtre `obs`, la fenêtre `state` et le plafond de tirage.
- Une fenêtre `obs` très large permet à une clé volée d'épingler une valeur à HLC futur jusqu'à sa révocation. Et `MemStore` aura détruit la valeur honnête précédente (voir §5).

**Remplacer l'HLC (analyse, le dépôt tranche déjà une partie).** L'HLC est signé et haché dans l'`OpId` (`FORMAT §2.4-2.5`), il porte `SyncKey` (T6) et l'horizon de D-028. Le retirer est une nouvelle version d'enveloppe : incompatible avec `FORMAT §10`. La piste 2B retient déjà que B2 (Lamport pur) est incompatible avec D-028. Pour `state`, une contribution causale est possible sans changer le fil : le DAG est déjà le contexte causal.

**Horloge vectorielle bornée.** Estimation arithmétique : 50 nœuds × (4 o d'empreinte d'auteur + au moins 1 à 2 o de compteur) ≥ 250 o par opération, pour un budget d'enveloppe de 196 o. Hors budget, sans compresser le reste. « Bornée » ferait perdre l'exactitude causale. Source externe : les vector clocks croissent linéairement avec les nœuds en réseau ouvert, d'après [arXiv 2004.00107](https://arxiv.org/pdf/2004.00107v2.pdf) (Merkle-CRDTs). Non reverifié en détail. AEGIS-MESH et « smongo » (cités par le document) sont **introuvables** par recherche web : leurs résultats ne peuvent pas être retenus.

## 4. CRDT hybride : ce qui peut être garanti

**Garanties.**
1. **Journal** : l'insertion est idempotente et indépendante de l'ordre, sous livraison causale (proptest `mx-dag/tests/journal.rs`). Fait du dépôt.
2. **Registre** : union et horizon minimal sont commutatifs et idempotents (proptest). Fait du dépôt.
3. **État `state`** : SEC conditionnelle, si l'état est une fonction pure de `(ensemble d'opérations, registre final)`. Cela demande le §3 (admission sans horloge) et le §5 (recalcul).
4. **Livraison** : SEC suppose que tout opération atteigne finalement tout réplica correct, par fiabilité fair-lossy plus réconciliation (T6) ou garde (T5). Aucun de ces deux composants n'existe aujourd'hui.

**Point que le document ne voit pas : la causalité sur le fil ne suffit pas à la réception.** « Zéro dot / zéro tombstone sur le fil » est vrai pour la taille des messages. Mais un OR-Set exige, à la réception d'un `remove`, de savoir quels `add` y sont ancêtres. Avec `MAX_PARENTS = 3` (D-091), le `remove` ne peut pas citer les `add` observés. Le récepteur doit répondre à des questions d'ancêtre dans le DAG. Cela coûte soit une traversée du DAG de l'entité (non bornée avant purge), soit des index de contexte par opération (mémoire). Le code actuel ne justifie aucune borne : `mx-crdt` est vide. **Je n'en invente pas.**

**Autres points d'implémentation.**
- `fold_heads` émet aujourd'hui des opérations de fusion à contenu vide (`Vec::new()`, `engine.rs:393-406`). Le CRDT devra les décoder comme `NoOp` (piste CBOR neutre).
- Les `add` concurrents à un `remove` doivent survivre : add-wins. Cela exige de retenir les `add` jusqu'à ce que l'ancêtre soit établi.

## 5. Révocation à horizon, recalcul, snapshots

**Recalcul.** D-028 le prévoit en T4. Le port expose `entities_by_author` (défaut par balayage, index dans `MemStore`). Le coût est un rejeu topologique filtré par entité, O(|ops de l'entité|). Aucun test de recalcul n'existe encore.

Conditions de cohérence :
- **Relais** : `answer` doit cesser de renvoyer les opérations au-delà de l'horizon (D-028 dit « non relayée »). Non vérifié dans le code : aucun contrôle.
- **Obs** : D-028 exigerait de retirer les `obs` au-delà de l'horizon. Mais `MemStore` a **détruit** l'`obs` honnête précédente. Après révocation de l'auteur de la dernière, l'entité n'a plus de valeur jusqu'à la prochaine `obs`. C'est un choix à écrire, pas une erreur à corriger. Il pèse d'autant plus si la fenêtre future `obs` est élargie.
- **Résurrection** : exclure un `remove` d'un auteur révoqué peut ressusciter des éléments. Résultat déterministe, mais visible de l'utilisateur.
- **Cascade (D-135)** : le verrou 3 invalide les opérations `_mx` d'un admin après `t_vol`, donc l'état du registre dépend lui-même d'un recalcul. Il faut un ordre fixe : registre d'abord, puis données. Non implémenté (T5).

**Tombstones, compaction, snapshots.** Hypothèses de stabilité causale nécessaires (analyse, avec LIMITES L-5 et R-10) :
1. Une appartenance connue : l'ensemble des réplicas à attendre. Le registre donne les clés enrôlées, pas les nœuds vivants.
2. Pour chaque membre, sa frontière de livraison, ce qui coûte des octets sur le fil.
3. Une règle pour les nœuds détruits ou muets : sans déclaration, la stabilité n'arrive jamais. La révocation à horizon peut jouer ce rôle, mais cela lie gouvernance et GC (question ouverte de L-5).
4. Pour un snapshot signé : qui signe, et son interaction avec D-028. Un horizon de révocation antérieur au snapshot ne peut plus être appliqué pleinement (rétroactivité bornée, acceptée dans `reflexion-post-t3.md` §4.1 mais pas décidée).
5. Après purge, une opération concurrente plus ancienne que l'horizon de purge ne peut plus être fusionnée. Elle cite des parents absents et reste en attente (D-054, point 2).

**Aucune borne dure n'est donc démontrable en T4.** Le journal `state` croît linéairement tant qu'aucune purge n'existe (T7a). Ce qu'on peut mesurer : la croissance de l'état matérialisé en fonction des éléments vivants et des opérations.

## 6. Ce qui est réalisable en T4, avant le stockage persistant

**Prérequis, non mesurés ici.**
- Dérive d'horloge par nœud dans `mx-sim` : aujourd'hui une seule `now`. L'ajout est local à `mx-sim` (chaque `Event` porte déjà `now`). D-090 prévoyait pourtant le scénario complet de L-4 avec le simulateur en T6 : à arbitrer.
- Partitions : pas d'API de coupure. Émulation par connexions différées, ou `loss = 1000 ‰`. Je n'ai pas vérifié si `connect` est appelable après un `run`.
- **Réconciliation absente.** T4 n'a ni `mx-sync` ni garde. Les opérations perdues ne sont rattrapées que par les demandes de parents. La **reconvergence après coupure n'est donc pas mesurable en T4**. Contournement de test : un « oracle » qui réinjecte à chaque réplica les opérations de l'union, via `Simulation::inject`. Il isole la propriété CRDT de la dissémination.
- Comptage mémoire : pas d'allocateur instrumenté dans le dépôt. Un allocateur de comptage dans un binaire d'exemple suit le précédent `etude_hlc`, sans changer le cœur. Le moratoire d'outillage (D-133) n'exclut pas un exemple de mesure.

## 7. Protocole expérimental (reproductible)

**Conventions** (calquées sur `RESULTATS.md` et le précédent `scripts/mesures-etude-hlc.sh`) : commit mesuré noté, arbre propre, graines explicites, médiane et p99, deux exécutions identiques octet pour octet, machine et compilateur consignés.

**E1 : admission et horloge (hors moteur, 1 000 graines).** Étendre l'étude HLC : partitions de 1 à 10 jours, dérive ±5/±20/±50 ppm, et trois règles : (a) actuelle ; (b) sans rejet ; (c) rejet avec `max_clock_pull` paramétré. Mesures : faux rejets, avance imposée par un pair hostile (contagion), part d'`obs` perdant le LWW d'un nœud lent.

**E2 : SEC du CRDT (proptest, sans simulateur).** Pour des ensembles d'opérations aléatoires (entités `state`, adds et removes concurrents, DAG à plus de 3 têtes) : toute permutation causale valide donne le même digest ; digest égal au repli séquentiel de référence.

**E3 : révocation (proptest).** Pour un horizon `h` et une arrivée de la révocation à un instant quelconque : état recalculé = état construit depuis l'ensemble filtré a priori. Idempotence, commutativité des horizons (minimum). Cas `obs` et résurrection documentés comme comportements attendus.

**E4 : admission déterministe (`mx-sim`, dérive par nœud).** Faire varier l'heure physique des récepteurs. Après oracle, les digests finaux doivent être identiques.

**E5 : croissance (`mx-sim`, 50 nœuds, 30 graines).** Charge de 10 000 opérations `state` avec churn ajout/suppression, pertes de 0, 5, 30 %, un nœud qui disparaît à un instant donné, puis un autre scénario avec partition de 3 jours virtuels. Relever, par réplica et par temps virtuel :
- nombre et octets d'opérations stockées (`ops`, `cited`) ;
- octets de l'état matérialisé et de ses métadonnées ;
- éléments vivants.

Rapporter la pente de croissance par rapport aux opérations et par rapport aux éléments vivants. Estimation de coût : environ 50 × 10 000 vérifications à environ 54 µs par opération (mesure de `RESULTATS.md` sur un PC 28 threads) donnent de l'ordre de 30 s par graine, mono-thread, à confirmer.

**Critères.**

| Critère | Seuil | Si échec |
|---|---|---|
| **S1** SEC (E2, E4) | Zéro divergence sur toutes les graines | **Arrêt** : issue avec la graine, avant T5 |
| **S2** Révocation (E3) | Zéro écart avec l'état filtré a priori | **Arrêt** |
| **S3** Admission (E1, E4) | Ensemble admis indépendant de l'heure du récepteur pour `state` et `_mx` | Retour au cadrage T4 |
| **S4** Croissance de l'état matérialisé à nombre d'éléments vivants constant | Pente par opération nulle (à tolérance statistique fixée avant mesure) | Revoir la représentation avant T5 |
| **S5** Croissance du journal | **Rapportée, sans seuil** : linéaire attendue avant purge (T7a) | Noter ; ne pas inventer de borne |

Les seuils chiffrés en octets (profil Classe 0, D-131) restent à fixer par l'utilisateur. Mes critères évitent tout nombre que le code ne justifie pas.

## 8. Décisions à arbitrer

1. Séparer fenêtre d'admission `obs`, fenêtre `state` et plafond de tirage de l'horloge, ou garder 5 s unique.
2. Accepter la perte de la valeur `obs` précédente après révocation (compaction actuelle), ou conserver un historique `obs` borné.
3. Étendre `mx-sim` en T4 (dérive par nœud) ou attendre T6 comme D-090 le prévoit.
4. Ajouter la mesure de croissance au PRD de T4 : le PLAN ne mesure que « delta contre état complet, 1 000 entités ».
5. Ordre de recalcul registre/données (D-135) et prise en compte du filtre de relais (`answer`).

## Sources

**Dépôt.** `crates/mx-core/src/hlc.rs`, `mx-engine/src/engine.rs`, `mx-dag/src/lib.rs`, `mx-registry/src/lib.rs`, `mx-ports/src/lib.rs`, `mx-store-mem/src/lib.rs`, `mx-sim/src/lib.rs`, `mx-transport-sim/src/lib.rs` ; tests `mx-dag/tests/journal.rs`, `mx-registry/tests/registry/`, `mx-engine/tests/engine/{receive,registry}.rs`, `mx-sim/tests/captured_key.rs` ; `docs/RESULTATS.md:637-704`, `docs/LIMITES.md` (L-4, L-5), `docs/DECISIONS.md` (D-007, D-028, D-054, D-090, D-091, D-131, D-135), `docs/recherche/reflexion-post-t3.md` §2B, §4.1, §B2.

**Web.** [Merkle-CRDTs, arXiv 2004.00107](https://arxiv.org/pdf/2004.00107v2.pdf) (croissance des vector clocks, snippet de recherche, non relu en entier). Les sources LIMITES sur la stabilité causale ([CAUSAL-STABILITY], [DELTA-CRDT], [CONFLICTSYNC]) ne sont pas rechargées ici. AEGIS-MESH et « smongo » : introuvables, hypothèses non vérifiées.
