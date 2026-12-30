# Questionnaire marché : les cinq critères de preuve (D-143)

Les cinq critères viennent de D-143 et de la note N1 (Q4,
[`docs/recherche/etude-faisabilite-t4/notes/N1-usages-concurrents-integration.md`](https://github.com/Alex59270/mx-mesh/blob/archive-docs-2026-12/docs/recherche/etude-faisabilite-t4/notes/N1-usages-concurrents-integration.md)). Pour chacun :
la question à poser et ce qui compte comme preuve. Une opinion favorable ne compte pas.

| # | Critère (D-143) | Question | Preuve acceptée | Ne compte pas |
|---|---|---|---|---|
| P1 | Incident ou trace de perte documenté | « Racontez la dernière perte ou incohérence de données due au réseau. » | date, contexte, conséquence ; rapport de retour d'expérience ou trace | « ça arrive sûrement » |
| P2 | Contraintes chiffrées | T1 et T2 du questionnaire technique | MTU, débit, perte, durée de coupure, nombre de nœuds, RAM | « réseau lent » |
| P3 | Gestion des clés | T5 du questionnaire technique | un responsable nommé et une procédure de retrait existante ou manquante | « on verra » |
| P4 | Critère d'acceptation chiffré | « Que devrait prouver un essai pour que vous l'adoptiez ? » | un seuil : « reconvergence en moins de X min après Y h de coupure à Z % de pertes » | « que ça marche » |
| P5 | Engagement concret | « Quelle serait l'étape suivante de votre côté ? » | trace partagée, pilote daté, lettre d'intention, temps d'ingénieur | « tenez-moi au courant » |

## Critères d'adoption (éliminatoires possibles)

À poser en fin d'entretien, réponse courte :

- licence : Apache 2.0 acceptable ? GPL refusée chez vous ?
- dépendance : refus d'un service ou d'un éditeur non européen ou fermé ?
- certification exigée (ANSSI, FIPS, autre) ?
- pérennité : un projet porté par une seule personne est-il éliminatoire ?
- langage : une bibliothèque Rust sans interface C est-elle utilisable ?
- chiffrement au repos à la charge de l'hôte (D-157) : acceptable ?
- substitut actuel : qu'utilisez-vous aujourd'hui (Meshtastic + ATAK, radio voix, papier) ?
