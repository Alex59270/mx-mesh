# Grille de verdict par entretien

Remplie juste après chaque entretien, une copie par organisation. Le verdict agrégé va au
cadrage de la tranche 6 (D-143).

## Ce qui compte comme entretien (D-166)

Un échange synchrone d'au moins 30 minutes avec un opérateur ou un intégrateur civil (ni
vendeur, ni proche du projet), d'une organisation distincte des autres, avec cette grille remplie
et sa ligne du suivi détaillé, tenu hors du dépôt (D-238), renseignée. Il en faut au moins trois
avant le cadrage de la tranche 6 ; sous trois à la clôture de la tranche 5b, l'utilisateur décide
par une `D-NNN` d'attendre ou de passer outre.

## Besoin : Fort / Moyen / Faible

| Verdict | Règle |
|---|---|
| **Fort** | P1 et P4 prouvés, et P5 obtenu (engagement concret) ; au moins 4 critères sur 5 |
| **Moyen** | P1 prouvé et au moins 3 critères sur 5, sans P5 |
| **Faible** | P1 non prouvé, ou moins de 3 critères |

## Intégrabilité : Intégrable / Non intégrable

**Non intégrable** dès qu'un critère d'arrêt est atteint :

- aucune plateforme avec allocateur dynamique (D-158) ;
- MTU utile < 196 o sans fragmentation possible (palier 1, D-047) ;
- exigence d'un chiffrement de bout en bout ou au repos par la bibliothèque dès la v1 (D-145,
  D-157) ;
- licence Apache 2.0 refusée ;
- usage hors du périmètre civil (`docs/ARCHITECTURE.md` §1, D-124) : entretien arrêté, rien noté.

Sinon **Intégrable**, avec la liste des écarts à combler (langage, interface C, transport).

## Fiche

```
Organisation :            Date :            Interlocuteur (fonction) :
Secteur : secours / maritime / robotique / autre
P1 incident : [oui/non] preuve :
P2 contraintes : MTU    débit    perte    coupure max    nœuds    RAM
P3 clés : responsable :          procédure :
P4 critère chiffré :
P5 engagement :
Critères d'arrêt atteints :
Substitut actuel :
Verdict besoin : Fort / Moyen / Faible
Verdict intégration : Intégrable / Non intégrable (écarts : )
Citation marquante (avec accord) :
```

## Agrégat pour le cadrage T6

- au moins 1 verdict Fort + Intégrable : la tranche 6 se cadre sur ce cas (scénario, vitrine) ;
- uniquement des Moyen : la tranche 6 garde le plan, avec les contraintes chiffrées recueillies ;
- uniquement des Faible, ou aucun entretien : D-143 s'applique, et le fait est écrit (« tranches
  suivantes justifiées par la recherche seule »).
