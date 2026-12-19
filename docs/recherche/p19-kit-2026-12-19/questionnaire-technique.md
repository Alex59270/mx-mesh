# Questionnaire technique (45 min)

Règle d'entretien : demander des **faits passés et des chiffres**, jamais une opinion sur `mx`.
« La dernière fois que… », pas « Est-ce que vous aimeriez… ». Ne pas présenter `mx` avant la
fin. Noter chaque réponse avec sa source (vécu, estimation, document).

## T1. Lien et contraintes radio (10 min)

1. Quels liens utilisez-vous sur le terrain (radio, LoRa, satellite, cellulaire, Wi-Fi maillé) ?
2. Pour le pire lien : **taille maximale d'un message** (MTU), **débit utile** réel, **perte**
   observée ?
3. Avez-vous un **duty cycle** réglementaire ou un budget de temps d'antenne ? Lequel ?
4. **Coupures** : durée typique, la plus longue vécue, fréquence ?
5. Combien de **nœuds** au plus sur un même théâtre, et combien de sauts ?

## T2. Matériel (5 min)

6. Sur quel matériel tournerait une bibliothèque : téléphone, PC durci, passerelle Linux,
   microcontrôleur ? **RAM et Flash** disponibles ?
7. Si microcontrôleur : un **allocateur dynamique** (`malloc`, heap) est-il acceptable ?
   (Critère d'arrêt de D-158 : sans heap, `mx` v1 ne s'intègre pas.)
8. Langage de l'application hôte (C, Go, Kotlin, Python, Rust) ?

## T3. Données et écritures concurrentes (10 min)

9. Quelles données doivent être partagées (positions, listes, cartes, statuts, consignes) ?
   Volume par heure ?
10. **Plusieurs personnes modifient-elles la même donnée pendant une coupure ?** Racontez la
    dernière fois. Comment le conflit a-t-il été résolu ?
11. Une donnée a-t-elle déjà été **perdue** ou **écrasée** à la reconnexion ? Trace disponible ?

## T4. Horloges (5 min)

12. Les appareils ont-ils une heure fiable (GPS, NTP) en permanence ? Que se passe-t-il sans ?
13. Avez-vous déjà eu un problème d'ordre des événements dû à une horloge fausse ?

## T5. Clés et appareils perdus (10 min)

14. **Qui gère les identités** des appareils (enrôlement, retrait) ? Combien de temps prend
    l'enrôlement d'un nouvel appareil ?
15. Un appareil a-t-il déjà été **perdu ou volé** en opération ? Qu'avez-vous fait ? Combien de
    temps avant que tous les autres le sachent ?
16. Pourriez-vous révoquer un appareil **sans réseau** vers un centre ?

## T6. Validation (5 min)

17. Comment testeriez-vous une bibliothèque avant de l'adopter ? Un **banc reproductible**
    (simulation par graine, pertes et coupures rejouables) vous suffirait-il pour un premier
    avis ?
18. Pourriez-vous partager une **trace** réelle (débit, pertes, coupures) sous une licence qui
    permet de la rejouer ?

## Clôture

- Présenter `mx` en 2 minutes (courrier type, 5 lignes), puis : « Qu'est-ce qui vous ferait dire
  non tout de suite ? »
- Demander un autre interlocuteur à contacter.
