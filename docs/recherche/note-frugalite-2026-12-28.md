# Frugalité : état au 2026-12-28

Note de synthèse, ne décide rien.

## Ce que c'est

La frugalité (mémoire, Flash, instructions) est un axe d'optimisation continu, pas une version de
mx. Il n'existe ni crate, ni branche, ni mode de ce nom.

## Gains livrés

Sources : [`docs/RESULTATS.md`](../RESULTATS.md), numéros de ligne à la date de la note.
Aucun chiffre ne vient d'une carte.

| Gain | Mesure | Section (ligne) |
|---|---|---|
| Purge CRDT en `O(M)` : pire `Tick` de recalcul `12×20`, médiane de 3 graines | 14 430 567 → 2 774 074 instructions (émulé) | « Rejeu post-T6a » (#427), l. 2184-2264 |
| Mesure ultérieure du même pire `Tick` (budget 8) | 2,70 M en médiane, 2,75 M au maximum (émulé) | « pire `Tick` de recalcul » (#409), l. 4556 |
| Purge : cases vides retirées, pic de tas d'une reconstruction | 7 343 914 → 2 653 348 o (retraits en fin) ; temps non réduit (**hôte 64 bits**, pas émulé) | « Pré-T6b : purge CRDT » (#459), l. 3741 |
| Tables triées pour les données par lien : Flash `12×20`, corpus compris | 458 340 → 420 004 o (taille lue sur l'image) ; pire `Tick` inchangé (émulé) | « Tables triées » (#503), l. 4057 |
| Chaîne #454, #455, #456 et #503 : Flash avec la vraie signature | 449 320 → 413 984 o (taille lue sur l'image) | « Chaîne moteur complète » (#454), l. 4905 |

- Le gain de #503 est **contenu** dans celui de la chaîne #454 : ne pas les additionner.
- La section #427 n'attribue l'écart global de son tableau à aucun changement en particulier ;
  elle rattache le pire `Tick` à la correction de la purge.
- Depuis, des ajouts ont repris une part de la marge. Dernière lecture (#487, l. 5010, graine 1) :
  418 176 o de Flash (taille lue sur l'image) ; 21 028 o de pile et pire `Tick` à 2,80 M
  d'instructions (émulé).

## Cibles restantes

| Cible | Fait | Manquant |
|---|---|---|
| nRF52840 (classe 0) | compile et tourne sur Renode ; plafonds de D-194 tenus sur émulateur (450 000 o de Flash, 24 Ko de pile) | carte réelle : #283, fermée faute de carte, mesure **non faite** ; journal en Flash : #342, ouverte, après le MVP (D-224) ; radio, énergie |
| ESP32-S3 | rien de construit ni de mesuré | portage, taille, mémoire, carte |
| STM32 | rien sur une puce STM32 ; seule la compilation croisée du cœur (`thumbv7em`, `thumbv6m`) | puce choisie, édition de liens, mémoire, carte |
| Sans tas (*heap*) | rien : hors périmètre v1 (D-158, L-18) | tout ; un profil `obs` seul reste envisageable en v2 sur demande d'un intégrateur |

D-224 sort le stockage Flash (#342) de la tranche 7a : en classe 0, un nœud perd encore son
journal au redémarrage.

## Conclusion de l'étude sur les microcontrôleurs

Ne rien construire maintenant : Linux d'abord (D-209), un seul firmware pour les puces de 512 Ko
et plus. Détail, chiffres et limites :
[`etude-versions-mcu-2026-12.md`](etude-versions-mcu-2026-12.md).

Mention obligatoire (D-158) : « mesure sur hôte uniquement, mesure MCU en attente ».
