# Entretien P19 #1 — Entreprise de drones autonomes (anonyme)

> Date : 2026-12-22. Format : [grille-verdict.md](grille-verdict.md) (D-143, D-166).
> Organisation anonymisée à sa demande ; aucune donnée personnelle.

## Fiche de verdict

```text
Organisation : Entreprise de drones autonomes (anonyme)
Date : 2026-12-22
Interlocuteur (fonction) : CTO
Secteur : robotique (drones autonomes, civil actuellement ; dual use envisagé à terme)
P1 incident : [oui] preuve : perte de toutes les données envoyées pendant les coupures radio (Doodle Labs / Mesh Rider) dès 2 drones ; redémarrage radio nécessaire pour retrouver le lien ; retarde et dégrade fortement les vols et essais terrain (positions logguées localement sur le drone, mais non reçues au sol ; pas de trace partageable).
P2 contraintes : MTU n.c. | débit saturé (flux vidéo + capteurs + positions à 10 Hz) | perte n.c. | coupure max : quelques minutes (temps de redémarrage radio) | nœuds : 2 (apparition des coupures) à 10 max | RAM : Linux embarqué (ROS 2, middleware générique) | horloge : GNSS-denied en zone urbaine
P3 clés : responsable : non nommé | procédure : codes de connexion au drone gérés à la main, aucune révocation hors ligne ; gros risque identifié sur la perte d'un drone
P4 critère chiffré : résilience à des coupures de plusieurs minutes (temps de redémarrage radio) jusqu'à 10 drones, avec priorisation (positions 10 Hz, état de mission, batterie) et faible coût en bande passante
P5 engagement : prêt à mettre en place un essai terrain avec 2 ou 3 drones en reproduisant leurs coupures réelles, dès que souhaité (pas de partage de trace/logs possible)
Critères d'arrêt atteints : aucun (activité civile à ce jour, compté dans D-166 ; vigilance D-124 si bascule militaire à terme)
Substitut actuel : Doodle Labs Mesh Rider + ROS 2 (middleware générique) + lien télécommande (voué à disparaître avec l'autonomie complète)
Verdict besoin : Fort (P1, P4, P5 prouvés ; P2 chiffré sur nœuds, durée de coupure, fréquence 10 Hz et plateforme, sans MTU/débit exact ; P3 besoin confirmé mais sans procédure actuelle)
Verdict intégration : Intégrable (écarts : bridge ROS 2 / Zenoh ou FFI C++, séparation stricte hors flux vidéo, preuve du coût bande passante)
Citation marquante (anonymisée) : « À partir de deux drones on commence à avoir des problèmes de connexion […] le lien est souvent saturé et on a besoin d'optimiser les formats et la priorité des données. »
```

## Critères d'adoption relevés

- **Licence** : Apache 2.0 acceptable ; GPL non connue de l'interlocuteur.
- **Souveraineté / certification** : contraintes européennes liées au secteur défense (dual use).
- **Pérennité** : projet porté par une seule personne non éliminatoire pour un essai, sous réserve de pouvoir contacter l'auteur en cas de problème.
- **Freins immédiats évoqués** : le prix, ou le coût en bande passante sur un lien déjà très restreint.
- **Partage de trace** : impossible (confidentialité).
- **Autres contacts** : aucun contact à recommander dans le secteur.

## Enseignements pour `mx`

1. **Priorisation et fusion `obs` (tranche 5, `mx-sched`)** : positions envoyées à 10 Hz (fréquence GPS) sur un lien saturé par la vidéo et les capteurs ; le remplacement des `obs` obsolètes en file répond directement à la contrainte de bande passante.
2. **GNSS-denied (tranche 4)** : vols en zone urbaine sans GPS, confirmant l'intérêt de l'admission indépendante de l'horloge locale.
3. **Révocation hors ligne (tranches 4–5b)** : aucun mécanisme aujourd'hui (codes à la main), mais gros risque identifié en cas de perte d'un drone autonome sans télécommande.
4. **Périmètre technique** : aujourd'hui les drones envoient en parallèle vers la station sol, mais avec le chien robot en bâtiment ils visent la **communication d'états entre robots** et un possible **relais par les drones** (store-and-forward). `mx` ne transporte pas la vidéo — un essai 2–3 plateformes devra cibler uniquement les données critiques (position/SLAM, batterie, état de mission, détections IA).
5. **Évolution produit (chiens robots en intérieur)** : bâtiments classiques en béton, Mesh Rider à l'extérieur (flotte mixte drones + chiens robots), pas encore de relais dédiés (drones envisagés comme relais). Même pile **Linux embarqué + ROS 2** ; données prioritaires en intérieur : positions, SLAM, batterie, état de mission et **détections des IA embarquées**. Cela valide directement la convergence d'état pair-à-pair (T4), la priorité `Flash` pour les détections/alertes (T5) et la garde / relais opportuniste (T5–T6).
