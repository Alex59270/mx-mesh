# Note de cadrage — Borne de croissance CRDT et mécanismes de purge T7a (P2)

> **Date** : 2026-12-18 · **Base vérifiée** : `origin/main` (`1722324`, après fusion PR `#269` `#239` et PR `#270` `#240`) · **Décisions liées** : `D-006`, `D-028`, `D-051`, `D-054`, `D-140`, `D-153`  
> **Portée** : note préparatoire au cadrage de la tranche 7a (`mx-store-redb`). **Ne décide rien seule.**

---

## 1. État réel mesuré (`#240` fermé — PR `#270`, `docs/RESULTATS.md`)

Contrairement à la critique externe (antérieure aux fusions du 2026-12-18), **`#239` (cache LRU borné) et `#240` (mesures CRDT) sont désormais fermées** (`fe290a3` et `1722324`). Les mesures rejouables (`scripts/mesures-crdt.sh`, 30 graines, 3 nœuds, 8 entités, 1 000 ops, écart inter-séances = 0) changent profondément le diagnostic :

1. **À livraison complète, l'état matérialisé CRDT NE grossit PAS sans fin** : il suit les éléments vivants (**1,5 à 3,3 marqueurs retenus par élément vivant**, p99 5,2) et plafonne sur charge bornée (« roulement »).
2. **Ce qui grossit linéairement sans borne, c'est le journal `Store`** : **176 à 211 o par opération stockée** (pour 9 à 15 o de contenu), quel que soit le nombre d'éléments vivants. Sur une flash embarquée, le risque de saturation est donc **d'abord un risque de croissance du journal `redb`**.
3. **Ce qui reste non mesuré (et non spécifié)** :
   - la croissance des marqueurs en cas de **nœud perdu définitivement ou de partition très longue** (`R-10`, `L-5`), explicitement hors périmètre de `#240` (livraison complète par injection) ;
   - le **mécanisme concret de purge en tranche 7a** (`D-054`, `D-140`, `D-153` posent les contraintes et questions ouvertes, mais ne choisissent aucun mécanisme).

---

## 2. Comparaison de 3 mécanismes candidats pour la purge T7a

Rappel des contraintes structurantes : DAG cloisonné **par entité** (`D-006`), `MAX_PARENTS = 3` (`D-091`), révocation rétroactive `D-028`, sécurisation par `k` gardiens (`D-054`), et **convergence** face à un nœud tardif ou déclaré mort qui revient (`D-153`).

| Critère | Option 1 — Purge par fenêtre / horizon temporel (HLC) | Option 2 — État matérialisé scellé par entité (point de contrôle « shallow ») | Option 3 — Purge sous stabilité causale + déclaration de nœud mort (`D-028`) |
|---|---|---|---|
| **Principe** | Chaque nœud purge localement les opérations `state` sécurisées dont l'HLC est antérieur à `now - W` et remplace le préfixe par l'état fusionné à la coupure. | Un point de contrôle d'entité (état CRDT + frontière causale + auteurs scellés) est créé localement (ou co-signé par `k` gardiens / admin pour rattrapage de nœud neuf), puis les ops antérieures sont supprimées de `redb`. | Les opérations antérieures à un vecteur de stabilité causale (vu par tous les nœuds actifs ; les clés révoquées/mortes sont exclues du quorum) sont purgées et remplacées par l'état fusionné à cette frontière. |
| **Coût en octets (fil / disque)** | **Fil : 0 o** (local). **Disque** : réduit le journal à la fenêtre `W` (~190 o × ops dans `W`). | **Fil : 0 o** en purge locale ; **taille d'état publié + ~100 o** par entité si diffusé/attesté. **Disque** : O(éléments vivants) + index d'identifiants purgés (~32 o/op ou horizon). | **Fil** : échange léger de vecteurs d'avancement en réconciliation T6. **Disque** : O(éléments vivants) dès que la stabilité avance. |
| **Complexité** | Faible en local, mais **haute en cas limites réseau**. | Moyenne (transaction ACID `redb`, sérialisation d'état CRDT, gestion des op tardives). | Élevée (suivi de l'ensemble des nœuds vivants/morts, gouvernance `_mx`). |
| **Interaction avec `D-006` (DAG par entité)** | Bonne (chaque entité se coupe indépendamment), mais une op tardive citant un parent purgé bloque en `AwaitingParents` si non indexée. | Très bonne : **chaque entité a son propre point de contrôle indépendant** (`D-006`), sans coordination globale inter-entités. | Bonne par entité, mais la stabilité causale dépend d'un état global des nœuds du théâtre (registre `_mx`). |
| **Risque convergence (`D-153`) & `D-028`** | **Critique** : deux nœuds à fenêtres ou horloges différentes peuvent admettre/refuser différemment une op tardive (casse la convergence SEC) ; l'HLC est manipulable. | **À verrouiller** : en purge locale pure, risque de divergence si un nœud lent revient ; résolu si l'horizon de purge est **commun** (signé par admin ou quorum `k` gardiens) et si `mx-sync` synchronise le point de contrôle. | **Meilleure sûreté formelle** (aucune perte d'opération concurrente valide), mais **se bloque** tant qu'un nœud silencieux n'est pas déclaré mort ; borne `D-028` à la frontière purgée. |

---

## 3. Recommandation argumentée (à trancher au cadrage T7a)

- **Écarter l'Option 1 pure (fenêtre HLC locale seule)** : elle réintroduit exactement la dépendance à l'horloge locale et la non-convergence que `D-137` vient d'éliminer (`D-153`).
- **Piste recommandée au cadrage T7a : combinaison Option 2 + Option 3** :
  1. **Unité de purge = l'entité** (`D-006`) via un point de contrôle d'état matérialisé en `redb`, déclenché uniquement quand les ops du préfixe sont **sécurisées par `k` gardiens** (`D-054`) et au-delà d'une fenêtre minimale de rétention `D-028`.
  2. **Stabilité causale débloquée par gouvernance** (`L-5`) : une clé révoquée à horizon (`D-028`) vaut déclaration de nœud mort. **Point de vigilance sécurité** : toute détection automatique de « nœud mort » est manipulable (un adversaire qui isole ou fait taire un nœud vivant déclencherait une purge prématurée) ; il est donc exclu de la fonder sur les signes de vie non authentifiés de `mx-link` (`R-14`, `M-7`, cf. `D-152`), seule une décision signée d'administration (`_mx`) faisant foi.
  3. **Convergence garantie** : distinguer au cadrage T7a le mode **purge locale bornée sur nœud contraint** (qui n'empêche pas le rattrapage depuis un gardien Classe 2) de l'**horizon de purge commun** (qui nécessite une règle unique de rejet/rébase sur tous les nœuds, plus l'index par préfixes 16 o `D-084` et un signal d'audit sans collision avec `Snapshot` du `GLOSSARY.md`).

---

## 4. Complément de mesure manquant (post-`#240`, pour T6)

`#240` ayant déjà mesuré la croissance à livraison complète (30 graines, 1 000 ops), le seul protocole restant à exécuter (en **T6**, une fois `mx-sync` et les partitions `mx-transport-sim` livrés) est le scénario **nœud perdu / partition longue** (`R-10`) :
- **Charge** : 10 000 opérations `state` (mix LWW / `OR-set` / `OR-map` avec roulement), 5 à 20 nœuds (dont 1 nœud coupé pendant toute la campagne ou perdu définitivement), perte 30 %, 30 graines.
- **Grandeurs relevées** : croissance du journal (`redb` / `MemStore` en octets), croissance des marqueurs retenus par élément vivant sous nœud muet, et gain mesuré d'une purge à horizon avant/après déclaration de nœud mort.

**Proposition de décision candidate (à trancher par l'équipe)** : confirmer que le choix exact du mécanisme T7a (Option 2+3 vs Option 3 pure) reste tranché au cadrage T7a après les mesures T6 de nœud perdu, conformément à `D-153`.
