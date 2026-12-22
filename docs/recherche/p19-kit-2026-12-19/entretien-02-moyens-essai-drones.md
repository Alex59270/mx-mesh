# Entretien P19 #2 — Équipe moyens d'essai drones (industriel civil, anonyme)

> Date : 2026-12-22. Format : [grille-verdict.md](grille-verdict.md) (D-143, D-166).
> Organisation anonymisée ; aucune donnée personnelle. Activité strictement civile (aucun lien avec l'armement).

## Fiche de verdict

```text
Organisation : Industriel civil — équipe moyens d'essai drones (anonyme)
Date : 2026-12-22
Interlocuteur (fonction) : Membre / responsable équipe moyens d'essai drones
Secteur : robotique / industrie civile (moyens d'essai et intégration sur drones)
P1 incident : [oui] preuve : perte de connexion radio classique lors d'essais à plusieurs km (2 à 3 drones), difficulté à retrouver et à révoquer les drones perdus (propriété de l'entreprise) ; ajout de balises GPS LoRa qui manquent de portée sans balises relais ; communications exposées.
P2 contraintes : MTU LoRa inconnu (à mesurer en essai) | débit lent (au sol ou missions courtes) | perte n.c. | coupure max : durée de perte de lien sur plusieurs km | nœuds : 2 à 3 drones (+ balises relais souhaitées) | RAM : balise ESP32-S3 LoRa (heap disponible, D-158 OK)
P3 clés : responsable : non nommé | procédure : aucune révocation aujourd'hui, drones exposés en communication ; besoin explicite de révocation exprimé pour les essais
P4 critère chiffré : partiel (objectif fonctionnel : révoquer les drones et récupérer les positions après coupure en multi-drones, sans seuil chiffré précis à ce stade)
P5 engagement : ouvert à des essais dans 2 semaines sur leurs balises ESP32-S3 / drones (pas de partage de trace/logs)
Critères d'arrêt atteints : aucun confirmé ; MTU LoRa ≥ 196 o (D-047) à vérifier avant essai ; ordres kill switch hors périmètre mx (D-010, D-011)
Substitut actuel : radio classique + balises GPS ESP32-S3 LoRa (messages très courts : position GPS, ID drone, kill switch)
Verdict besoin : Moyen (P1 et P5 prouvés ; P2, P3 et P4 partiels — pas de seuil chiffré ni MTU connu ; engagement d'essai concret dans 2 semaines)
Verdict intégration : Intégrable sous réserve (vérifier MTU LoRa ≥ 196 o D-047, finaliser mesure MCU #283 sur ESP32-S3, exclure le kill switch du périmètre mx)
Citation marquante (anonymisée) : « Pendant nos essais à plusieurs km de distance on perd la connexion à nos drones […] on a du mal à les retrouver et les révoquer […] on est ouverts aux essais dans 2 semaines. »
```

## Critères d'adoption relevés

- **Licence** : Apache 2.0 OK.
- **Partage de trace** : impossible (confidentialité).
- **Périmètre civil (D-124)** : confirmé strictement civil (essais sur cibles inertes type branches d'arbres, aucun lien avec l'armement).

## Enseignements pour `mx`

1. **Cible matérielle concrète (ESP32-S3 LoRa)** : valide la pertinence de la mesure MCU (#283) et d'un futur adaptateur hors IP / LoRa (D-148) ; attention au **plafond MTU LoRa** face aux 176–211 o de `mx` (palier 1, D-047).
2. **Révocation hors ligne & rattrapage multi-drones** : les deux fonctions demandées pour l'essai dans 2 semaines (révocation de drones exposés + récupération des positions après coupure via relais) correspondent directement au cœur de `mx` (tranches 4 à 6).
3. **Frontière stricte `order` (D-010, D-011)** : le *kill switch* reste hors périmètre `mx` et devra rester sur un canal séparé.
