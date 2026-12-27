# Dossier de cadrage T7a : retrouver son état après une coupure

> **Date** : 2026-12-26. **Base du code** : `chaine/454` et `fix/455` (`5e2aae5`). **Ne décide
> rien** : à lire avant `/grill-with-docs` de la tranche 7a. Repart de la
> [fiche d'audit T7a](../audit-bottlenecks-2026-12-26/t7a-store-redb-purge.md) et de la
> [note sur la purge](../note-borne-crdt-t7a.md). Corrigé le 2026-12-27 (rejeu du registre,
> D-204). **Toutes les questions sont
> tranchées** : D-211 et D-214 à D-225 font foi, les recommandations ci-dessous sont celles d'avant
> le cadrage.

## En bref

- **Aujourd'hui, un nœud qui redémarre a tout perdu**, et un journal sur disque ne suffirait pas :
  le moteur ne relit que son horloge. Il ne rebâtit ni la garde, ni l'affichage. La façade
  `matrix`, elle, rejoue déjà le registre depuis le journal (`replay`, corrigé le 2026-12-27).
- **Le risque le plus grave est une révocation oubliée**, pas une valeur perdue.
- **Périmètre proposé** : `redb` pour la durabilité, l'index actuel gardé en mémoire et rechargé au
  démarrage. Pas d'index sur disque, pas de purge.
- **Le goulot est l'écriture forcée sur disque**, pas le calcul : 178 op/s une par une, 14 710 op/s
  par lots de 100, sur le SSD d'un PC de développement. Regrouper est donc la décision centrale.

## a) Ce qu'un opérateur attend

Déduit des usages visés (secours, D-124 et D-144). Aucun entretien d'opérateur ne l'a confirmé
(D-143).

| Attente | Aujourd'hui, même avec un journal conservé |
|---|---|
| Après une coupure de courant, revoir la situation sans attendre un voisin | Rien n'est republié à l'hôte : `Engine` n'a ni restitution au démarrage ni lecture d'état, seulement `store()` |
| Un nœud exclu reste exclu | Tenu par la façade `matrix`, qui rejoue les `_mx` du journal et refuse de démarrer sur erreur. Un hôte qui utilise `Engine` directement doit le faire lui-même. Les révocations d'une clé retirée de l'ancre sont ignorées sans signal |
| Un `state` annoncé « sécurisé » n'est pas perdu | L'accusé part après `Store::insert`. Il ne vaut que si l'insertion est durable |
| Ce que j'ai écrit juste avant la coupure finit par partir | La réconciliation le renverra ; la réémission de garde, elle, n'est pas réarmée |
| Ne pas user la carte SD | Une écriture forcée par opération, `obs` comprises, serait le pire choix |

`docs/INTEGRATION.md` se contredit : §10 promet que les opérations sous garde « reprennent leur
réémission », alors que la partie sur la garde dit que son état « vit en mémoire seulement ». Le
code donne raison à la seconde.

## Constats de la fiche, revérifiés

| Constat | Verdict |
|---|---|
| Une transaction par opération plafonne le débit | **Confirmé et mesuré**, y compris sur SSD |
| Le démarrage ne relit que `max_local_hlc` | **Confirmé** (`Engine::complete_boot`) |
| Le repli de `sync_digest` part du début du journal, pas de `range.lower` | **Confirmé**. Sans effet si l'index reste celui de `MemStore` |
| Pas de test de présence léger dans `Store` | **Confirmé**. Sans effet si les lectures restent en mémoire |
| `assume_verified` interdit à `mx-store-redb` par `xtask` | **Confirmé** : décision nécessaire (D-025) |
| Durabilité « `Eventual` » pour les `obs` | **Périmé** : `redb` 5.0.1 ne propose que `None` et `Immediate` |
| Borner la garde (`#437`) avant toute persistance | **À nuancer** : c'est vrai si l'on persiste toute la garde, voir question 6 |
| Index disque par blocs pour les empreintes | **Pas nécessaire au MVP** : voir les mesures |

## Mesures

PC de développement, une seule machine, rustc 1.101.0. **Aucune carte SD ni Raspberry Pi mesurée.**

| Écriture suivie de `fdatasync`, 300 o par opération, SSD, ext4, 4 s par ligne | op/s | p50 | p99 |
|---|---:|---:|---:|
| une par une | 178 | 5,1 ms | 12,7 ms |
| par lots de 10 | 1 790 | 5,2 ms | 11,2 ms |
| par lots de 100 | 14 710 | 5,0 ms | 48,0 ms |

C'est un simple ajout en fin de fichier. Le même essai avec `redb` 5.0.1, `Durability::Immediate`,
valeurs de 214 o, 6 s par ligne, une exécution, machine partagée :

| Clé du journal | Lot | op/s | p50 | p99 | écrit sur disque par opération |
|---|---:|---:|---:|---:|---:|
| empreinte, 32 o | 1 | 406 | 2,1 ms | 5,9 ms | 30 437 o |
| empreinte, 32 o | 10 | 2 381 | 4,1 ms | 10,7 ms | 8 717 o |
| empreinte, 32 o | 100 | 7 833 | 11,3 ms | 44,1 ms | 5 295 o |
| numéro d'arrivée, 8 o | 1 | 376 | 2,1 ms | 8,8 ms | 29 254 o |
| numéro d'arrivée, 8 o | 10 | 2 630 | 3,7 ms | 10,1 ms | 3 447 o |
| numéro d'arrivée, 8 o | 100 | 17 088 | 4,7 ms | 42,0 ms | 570 o |

| Fichier `redb` de 100 000 opérations | par opération | après compactage | relecture |
|---|---:|---:|---:|
| clé empreinte | 713 o | 368 o | 63 ms |
| clé numéro d'arrivée | 357 o | 245 o | 31 ms |

**Lecture.** Valider une par une écrit environ 30 Ko sur le disque pour 214 o utiles : la
validation groupée ménage surtout la carte SD. L'index étant en mémoire (question 1), le journal
peut être rangé par numéro d'arrivée : par lots de 100, il écrit neuf fois moins que rangé par
empreinte. `redb` sort ici plus rapide que l'ajout simple une par une ; les deux essais n'ont pas
tourné au même moment, l'écart entre les deux tableaux n'est donc pas un résultat. La source est
dans `sonde/redb.rs.txt`.

| Recharge d'un journal `state`, 1 000 entités, une exécution | 10 000 op | 100 000 op |
|---|---:|---:|
| octets utiles par opération | 211 | 214 |
| décodage | 25 ms | 218 ms |
| vérification des signatures | 812 ms | 7 621 ms |
| insertion dans `MemStore` | 37 ms | 406 ms |
| mémoire résidente par opération | 1 019 o | 854 o |

**Lecture.** 100 000 opérations se rechargent en 0,6 s sans revérifier les signatures, en 8,2 s en
les revérifiant, pour 85 Mo. Vingt nœuds qui écrivent chacun un `state` par minute font 28 800
opérations par jour (calculé) : 6 Mo de données et 25 Mo de mémoire par jour. Le million
d'opérations, environ 850 Mo de mémoire, arrive vers 35 jours. Les `obs` ne s'accumulent pas : une
seule est gardée par entité (D-007).

La source de la recharge est dans `sonde/recharge.rs.txt` (binaire jetable, dépendances par chemin
vers `mx-core`, `mx-crypto`, `mx-ports`, `mx-crdt` et `mx-store-mem`).

## Croissance du suivi de garde (`#437`, partie mesure)

`StaticPolicy` seule, quatre gardiens, plus une copie de l'ensemble des identifiants signalés que
tient `mx-engine`. PC de développement 64 bits, rustc 1.101.0, 15 graines par ligne, médianes. La mémoire est
celle demandée à l'allocateur. Opérations écrites par le nœud, chacune accusée par `k` gardiens,
puis révocation d'un gardien qui les avait toutes accusées : le pire cas.

| `k` | N | octets par opération sécurisée | révocation, médiane | révocation, maximum |
|---:|---:|---:|---:|---:|
| 1 | 100 | 268 | 0,02 ms | 0,04 ms |
| 1 | 1 000 | 272 | 0,29 ms | 0,34 ms |
| 1 | 10 000 | 270 | 3,6 ms | 4,3 ms |
| 2 | 100 | 308 | 0,03 ms | 0,06 ms |
| 2 | 1 000 | 312 | 0,31 ms | 0,36 ms |
| 2 | 10 000 | 310 | 4,3 ms | 7,0 ms |
| 3 | 100 | 348 | 0,03 ms | 0,03 ms |
| 3 | 1 000 | 352 | 0,31 ms | 0,34 ms |
| 3 | 10 000 | 350 | 3,9 ms | 4,3 ms |

- **La mémoire est proportionnelle au nombre d'opérations**, sans palier : 230 o de base, plus 40 o
  par accusé. Dans ce total, l'ensemble des identifiants signalés pèse 50 o.
- **Avec 28 800 opérations par jour et `k = 2`, 9 Mo par jour** (calculé), en plus des 25 Mo du
  journal en mémoire. La garde n'est donc pas le premier poste sur Linux.
- **Le calcul de la révocation n'est pas un problème à cette échelle** : 4 ms pour 10 000
  opérations. Il en coûte 1 ms quand aucune ne repasse sous `k`.
- **La suite de la révocation reste à mesurer** : toutes les opérations locales repassées sous `k`
  deviennent à réémettre aussitôt, ici 10 000 d'un coup.
- Non couvert : le moteur entier, la classe 0 (pointeurs de 32 bits, tas borné) et plus de 10 000
  opérations. `#437` reste ouverte : tableau dans `RESULTATS.md`, décision et borne sont à faire.

Pour la question 6 : une simple marque « sécurisée » par opération supprimerait les accusés et
l'auteur, mais une marque par identifiant grandit encore. Seul l'oubli complet arrête la croissance.
Source : `sonde/garde.rs.txt` (binaire jetable, dépendances par chemin vers `mx-core`, `mx-ports` et
`mx-custody`).

## Contraintes de `redb`, relues dans ses sources

- **Deux niveaux seulement.** `Immediate` : durable au retour de `commit`. `None` : perdu à la
  coupure tant qu'aucune validation `Immediate` ne suit. Une validation `Immediate` rend donc
  durables les `obs` passées avant elle ; sans trafic `state`, un délai doit la provoquer.
- **Version 5.0.1 au moins.** Le journal des versions corrige des pertes ou des corruptions après
  un arrêt brutal, notamment en 4.2 (coupure pendant l'agrandissement du fichier, puis seconde
  coupure pendant la réparation) et en 4.3 (validation annulée à la réouverture). L'épreuve de
  coupure doit donc aussi couper **pendant la reprise**.
- **N'y stocker que des octets bruts**, déjà encodés par `mx` : la 5.0 a changé l'encodage de
  certains `Option`, et une table créée avant ne s'ouvre plus.
- **Pas d'agrégats dans les pages** : `redb` n'expose pas ses nœuds internes. Si un index sur
  disque devient nécessaire, la piste reste l'index par blocs de la fiche (voir arXiv 2603.19820,
  signalé par la veille, non relu ici).

## b) Plus petit périmètre pour Linux

1. **`mx-store-redb`** : une table des opérations, une table de métadonnées (version du schéma,
   théâtre, clé du nœud). Lectures et index délégués à `MemStore`, rechargé à l'ouverture.
2. **Validation groupée** : l'hôte traite les événements en attente, valide une fois, **puis**
   émet. Aucun accusé de garde ni aucune annonce « sécurisé » ne sort avant l'écriture durable.
3. **Reprise du moteur** : état republié, garde réarmée (le registre est déjà rejoué par la
   façade). C'est la partie la plus utile, et elle se teste sans disque.
4. **Épreuve de coupure** : arrêt brutal répété pendant l'écriture et pendant la reprise, puis
   réouverture et contrôle.
   `kill -9` ne teste pas une coupure de courant : il faut aussi un support simulé qui perd les
   écritures non forcées. `redb` a un port de support remplaçable (`StorageBackend`), à essayer.
5. **Mesures** : débit, octets réellement écrits par opération, temps de réouverture, à 10 000 et
   100 000 opérations ; sur Raspberry Pi avec carte SD si l'utilisateur en a un.

## c) Ce qui peut attendre

| Reporté | Pourquoi c'est supportable | Ce qu'on y perd |
|---|---|---|
| Purge et horizon commun | Un mois de marge au rythme estimé ; la note existante juge la convergence délicate | Un nœud très bavard finit par manquer de mémoire |
| Index sur disque | Recharge de 0,6 s pour 100 000 opérations | Mémoire proportionnelle au journal |
| Flash de microcontrôleur (`#342`) | Le MVP vise Linux | Pas de reprise en classe 0 |
| Conflict Inbox | Ne concerne pas la reprise | Conflits non exposés à l'hôte |
| Dictionnaire de noms persistant | Se réapprend par échange, coût en trames non mesuré | Quelques trames de plus au démarrage |

## d) Questions pour l'utilisateur

1. **Où vit l'index ?** *Recommandé : en mémoire, rechargé au démarrage.* On perd la possibilité de
   dépasser la mémoire de la machine. L'alternative, des index sur disque, est plus longue à écrire
   et multiplie les écritures sur la carte SD.
2. **Quand une écriture est-elle garantie ?** *Recommandé : `state` et `_mx` durables avant tout
   envoi (`Immediate`), une validation par tour de boucle ; `obs` en `None`, rendues durables par la
   validation suivante, ou au bout de 30 s.* On perd jusqu'à 30 s de positions à la coupure.
   Demande une méthode de validation dans `Store`, donc une décision (D-051).
3. **Relit-on les signatures au démarrage ?** *Recommandé : non, une somme de contrôle par
   opération, comme le prévoit D-179, et `mx-store-redb` ajouté aux appelants autorisés de
   `assume_verified` (D-025).* On n'y détecte pas un journal modifié volontairement (M-2, L-17).
4. **Que voit l'hôte au redémarrage ?** *Recommandé : le moteur republie chaque valeur par
   `Publish`, déjà idempotent.* On perd un peu de temps au démarrage sur un grand journal.
5. **Et si le registre ne peut pas être rebâti ?** *Recommandé : le nœud refuse de démarrer.* On
   perd la disponibilité plutôt que d'accepter un nœud révoqué.
6. **Que garde-t-on de la garde ?** *Recommandé : une marque durable « sécurisée » par opération
   locale ; les autres sont réémises au démarrage.* On perd le détail des accusés : après un
   redémarrage, révoquer un gardien ne fait plus repasser une ancienne opération sous `k` (D-164).
7. **Que faire d'un journal abîmé ?** *Recommandé : refuser de démarrer, garder le fichier, et
   repartir de zéro seulement sur ordre explicite.* On perd l'automatisme ; l'opérateur doit agir.
8. **Que faire quand le disque est plein ou que la carte SD meurt ?** *Recommandé : arrêter
   d'écrire et d'accuser réception, et le signaler à l'hôte.* On perd le nœud comme gardien, sans
   mentir sur ce qu'il garde.
9. **Accepte-t-on de livrer sans purge ?** *Recommandé : oui, avec la taille du journal dans les
   métriques, sans nouveau seuil.* On perd l'usage de plusieurs mois sans intervention.
10. **Reprise du temps CoT (`#181`) ?** *Recommandé : la retrouver dans la dernière valeur connue de
    l'entité, sans la stocker à part.* Avec la question 2, on accepte un événement ancien de 30 s
    au plus après une coupure. D-125 met déjà les temps CoT et l'UID d'origine dans le contenu
    publié : rien à ajouter au format, mais `#182` devra le tester, l'adaptateur n'existant pas
    encore.

## e) Découpage proposé (tickets non créés)

| Ordre | Ticket | Crates | Dépend de |
|---|---|---|---|
| 1 | Le moteur rebâtit le registre et republie l'état depuis un journal existant | `mx-engine`, `mx-registry` | questions 4 et 5 |
| 2 | Validation groupée : rien ne sort avant l'écriture durable | `mx-ports`, `mx-engine` | question 2 |
| 3 | `mx-store-redb` : journal durable, index en mémoire, contrat commun des `Store` | `mx-store-redb`, `xtask` | 2, questions 1 et 3 |
| 4 | Épreuve de coupure, journal abîmé, disque plein | `mx-store-redb` | 3, questions 7 et 8 |
| 5 | Garde réarmée après redémarrage | `mx-custody`, `mx-engine` | 1, `#437`, question 6 |
| 6 | Mesures, puis `INTEGRATION.md` corrigé | documentation | 3, 4, 5 |

- Les tickets 1 et 2 peuvent commencer **sans `redb`**, avec `MemStore`.
- **`#437`** se place avant le ticket 5, pas avant toute la tranche : D-204 dit l'inverse
  (« avant T7a »), amendée depuis par D-223. Sa mesure peut partir tout de
  suite ; sa borne dépend de la question 6. Si une marque suffit, le détail d'une opération
  sécurisée devient oubliable, ce qui répond aussi à L-30.
- **`#342`** sort de 7a si l'utilisateur valide un périmètre Linux seul.
- **`#181`** se clôt par la réponse à la question 10.

## Ce que ce dossier ne sait pas

- Le débit et l'usure de `redb` sur une vraie carte SD. La norme A1 garantit 500 écritures
  aléatoires par seconde, sans rien dire des écritures forcées.
- Le temps de recharge sur Raspberry Pi, probablement plusieurs fois celui du PC.
- La taille d'un fichier `redb` avec de vraies opérations : elle est mesurée avec des valeurs
  aléatoires de 214 o, dans une seule table.

Sources externes, consultées le 2026-12-26 : [`Durability` de `redb`
5.0.1](https://docs.rs/redb/latest/redb/enum.Durability.html), [`WriteTransaction` de
`redb`](https://docs.rs/redb/latest/redb/struct.WriteTransaction.html), [classes A1 et A2 de la SD
Association](https://www.sdcard.org/developers/overview/application/).
