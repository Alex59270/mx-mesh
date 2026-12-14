# Menaces et sécurité de mx

> Ce fichier tient la liste des menaces, traitées et non traitées (D-064). Elle est mise à
> jour à chaque revue d'architecture, puis relue par la revue de sécurité de la tranche 15.
> Les premières entrées prévues par D-064 (R-4, R-7, R-8, signes de vie et sondes non
> authentifiés, D-053) seront reportées à la première revue d'architecture. Les entrées
> ci-dessous sont celles que D-089, D-093, D-107 et D-113 ont déjà décidées.

Les menaces sont numérotées M-n, dans l'ordre d'inscription. Chaque entrée donne : la menace, ce
que mx fait, ce qui est reporté.

## M-1 : analyse de trafic sur les identifiants courts (D-089)

- **Menace.** Rien n'est chiffré dans mx v1. Un observateur du lien lit en clair
  l'identifiant court ou le nom de l'entité, la priorité, l'HLC et l'empreinte d'auteur. Ces
  identifiants sont stables : il peut suivre un nœud et repérer un `Flash`. Les noms
  révèlent l'organisation (`docs/LIMITES.md` §L-2).
- **Parade retenue.** Un chiffrement par lien (AEAD à tag court) est un prérequis de
  déploiement, hors budget de trame (≈ 9 à 17 o par trame, estimation). Il est écrit dans
  `docs/INTEGRATION.md` §9.
- **Reporté.** Le chiffrement d'en-tête propre à mx (tranche 15).
- **Statut.** Traitée par un prérequis de déploiement (D-089) ; chiffrement d'en-tête reporté
  (tranche 15).

## M-2 : capture du dictionnaire de noms (D-093)

- **Menace.** Un nœud capturé livre les noms de son dictionnaire. S'il gardait tous les noms
  du théâtre, il livrerait la carte de l'organisation (`docs/LIMITES.md` §L-1, risque 5).
- **Parade retenue.** Le dictionnaire ne contient que les noms des entités que le nœud
  reçoit, relaie ou écrit. Il évince d'abord les entités inactives ; un nom oublié est
  redemandé comme une donnée manquante.
- **Reporté.** Le stockage chiffré du dictionnaire.
- **À tester (D-093).** La borne mémoire et la politique d'éviction (proptest, `mx-sim`).
- **Statut.** Parade retenue (D-093) ; stockage chiffré reporté.

## M-3 : clé d'administration capturée (L-3 ; D-107, D-113)

- **Menace.** Chaque clé d'administration suffit seule à enrôler et à révoquer (D-027). Une
  clé capturée peut révoquer toutes les autres clés à l'horizon 0 et couper tout le théâtre ;
  révoquée avec un horizon, elle peut encore signer des enrôlements antidatés jusqu'à cet
  horizon ; de l'autre côté d'une partition, elle écrit jusqu'à la reconnexion ; elle peut
  créer des milliers de branches concurrentes sur une entité (`docs/LIMITES.md` §L-3).
- **Parade retenue.** Échec fermé : une révocation compte même si son auteur est révoqué, et
  le plus petit horizon gagne (D-027, D-028). L-3 ne bloque pas le gel du format v1 : un
  seuil k sur n pour révoquer une clé d'administration n'en change pas le fil (D-107). Sa
  forme (k révocations ordinaires comptées par le registre, ou une révocation signée au seuil
  par FROST) est choisie au cadrage de la tranche 5 (D-113).
- **Reporté.** Le seuil k sur n (#90) ; le quota de têtes par auteur et par entité et la
  détection d'équivoque (#89, `mx-dag`).
- **Statut.** Non traitée : risque accepté pour le format v1 (D-107), parade reportée
  (D-113, #89, #90).
