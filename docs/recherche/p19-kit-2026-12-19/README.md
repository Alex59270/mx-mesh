# Kit P19 : preuve du besoin (D-143), 2026-12-19

> Note de recherche datée. Elle ne décide rien. Les entretiens sont menés et envoyés par
> l'utilisateur seul ; aucun agent ne contacte un tiers.

## Objet

D-143 demande 3 à 5 entretiens d'opérateurs **civils** (secours, maritime, robotique ; D-124)
pendant les tranches 4 et 5, et leur résultat au cadrage de la tranche 6. Au 2026-12-19, aucun
entretien n'est tracé dans le dépôt.

## Contenu

| Fichier | Usage |
|---|---|
| [`courrier-type.md`](courrier-type.md) | premier contact : courriel, argumentaire en 5 lignes, demande de schéma de pile |
| [`questionnaire-technique.md`](questionnaire-technique.md) | entretien de 45 min, grille T1 à T6 |
| [`questionnaire-marche.md`](questionnaire-marche.md) | les 5 critères de preuve de D-143 et les critères d'adoption |
| [`grille-verdict.md`](grille-verdict.md) | verdict par entretien : Fort / Moyen / Faible et Intégrable / Non intégrable |
| [`suivi.md`](suivi.md) | attestation des entretiens comptés ; suivi détaillé hors du dépôt (D-238) |

## Cibles (choix de l'utilisateur, 2026-12-19)

Opérateurs civils seulement, une organisation par ligne au plus :

1. sécurité civile : SDIS, cellule de transmissions, ou ECASC ;
2. sauvetage en mer : SNSM, CROSS, ou opérateur de bateaux autonomes de surveillance ;
3. robotique d'inspection : drones ou robots en milieu confiné (mines, tunnels, réseaux), longue
   endurance hors couverture ;
4. et 5. au choix : expédition ou recherche polaire, ONG humanitaire avec réseau maillé de
   terrain, intégrateur civil d'ATAK/CivTAK.

Green Communications reste en veille seulement (orientation défense, note N1 §4 point 5,
D-124). SandFox n'apparaît pas dans le dépôt : à vérifier par l'utilisateur avant tout contact.

## Ce qu'on peut affirmer, et ce qu'on ne peut pas (D-146, D-157, D-158)

Affirmable, avec renvoi à `docs/RESULTATS.md` :

- signature Ed25519 de chaque opération, vérification stricte ;
- convergence après partition, prouvée par tests de propriété et 30 graines de simulation
  (OR-set, OR-map, registre LWW ; ajout gagnant) ;
- révocation à horizon qui recalcule l'état sans les écritures de la clé révoquée ;
- admission indépendante de l'horloge locale pour l'état partagé ;
- tailles : un ajout dans un ensemble = delta de 11 o, opération signée de 176 à 211 o sur le fil.

À ne pas affirmer :

- « tourne sur microcontrôleur » : mesure sur hôte uniquement, mesure MCU en attente (#283) ;
  l'étalement du recalcul (#275) manque ;
- priorité `Flash` de bout en bout, garde à `k` gardiens, réconciliation efficace : non livrés
  (tranches 5 et 6) ;
- chiffrement : ni au repos (D-157) ni de lien avant la tranche 8 ;
- toute affirmation d'unicité (D-146).
