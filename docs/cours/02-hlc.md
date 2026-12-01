# 2. Une horloge qui ne ment pas trop : le HLC

## Le problème

Pour savoir quelle écriture est la plus récente, il faut des dates. Mais sur le terrain :

- les horloges des nœuds dérivent (plusieurs secondes, pas de NTP garanti) ;
- une horloge en retard peut produire une écriture « plus ancienne » qu'une écriture
  qu'elle a pourtant déjà vue.

Une **horloge logique** (Lamport) résout l'ordre mais perd la notion de temps réel. Une
horloge physique garde le temps réel mais ment sur l'ordre. Le **HLC** (*Hybrid Logical
Clock*, Kulkarni et al., 2014) combine les deux.

## Comment ça marche dans mx

Un HLC est un entier de 64 bits :

```
 ┌──────────── 48 bits ────────────┬──── 16 bits ────┐
 │ millisecondes Unix (temps réel) │    compteur      │
 └─────────────────────────────────┴──────────────────┘
```

Comparer deux HLC, c'est comparer deux entiers : le temps d'abord, le compteur ensuite.

**Écriture locale** (`local_write`) : le nouveau HLC est le plus grand entre « le dernier
HLC + 1 » et « l'heure physique, compteur à 0 ». Si l'horloge physique avance, on la suit ;
sinon, le compteur monte. Le HLC ne recule jamais.

**Réception** (`receive`) : on prend le plus grand de son HLC et du HLC reçu, plus 1, sans
descendre sous l'heure physique. Ainsi, tout ce qu'on écrit après avoir lu une opération
est daté **après** elle : l'ordre de cause à effet est respecté.

**Garde-fou de dérive** : un HLC reçu dont le temps dépasse « maintenant + 5 s »
(`DEFAULT_MAX_DRIFT_MS`) est rejeté. Sans lui, un nœud à l'horloge très en avance (ou
hostile) gagnerait toutes les fusions « dernière écriture gagne ».

Exemple : mon HLC vaut `(1000 ms, 3)`, l'heure physique est 1000 ms, je reçois
`(1002 ms, 0)` ; nouveau HLC : `(1002 ms, 1)`. Si je reçois `(9000 ms, 0)` à 1000 ms, la
dérive dépasse 5 s : rejet.

## Ce que le HLC n'est pas

**Ce n'est pas une preuve de date.** Un nœud capturé peut signer n'importe quel HLC sous le
plafond, y compris dans le passé (antidatage). C'est pourquoi la révocation utilise un
horizon choisi par l'administrateur (D-028), et pourquoi `docs/LIMITES.md` (L-4) étudie les
partitions longues, où deux nœuds honnêtes peuvent dériver de plus de 5 s.

## Dans le code

- `crates/mx-core/src/hlc.rs` : `Hlc`, `UnixMillis`, `local_write`, `receive`, erreurs
  typées (temps hors 48 bits, dérive dépassée, compteur épuisé) ; aucune panique possible.
- `crates/mx-core/tests/hlc.rs` : tests de propriétés, dont « le HLC est strictement
  croissant ».

## Pour aller plus loin

- D-008 (HLC maison de 64 bits plutôt que `uhlc`), D-022 (plafond de dérive).
- Kulkarni, Demirbas et al., *Logical Physical Clocks* (2014).
