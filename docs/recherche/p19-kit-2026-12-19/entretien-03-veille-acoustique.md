# Entretien P19 #3 — Stations de veille acoustique (civil, anonyme)

> Date : 2026-12-22. Format : [grille-verdict.md](grille-verdict.md) (D-143, D-166).
> Organisation anonymisée ; aucune donnée personnelle. Activité strictement civile (aéroports et sites industriels, D-124 OK).

## Fiche de verdict

```text
Organisation : Entreprise de veille acoustique anti-drone civile (anonyme)
Date : 2026-12-22
Interlocuteur (fonction) : Interlocuteur technique
Secteur : sécurité civile / protection de sites industriels et aéroports (capteurs isolés)
P1 incident : [non] preuve : « pas encore eu beaucoup d'incidents de coupures réseaux » ; aucun incident précis documenté à ce stade.
P2 contraintes : MTU n.c. | débit n.c. (message très court : état détecté / non détecté par IA) | perte n.c. | coupure max n.c. | nœuds : réseau de stations | RAM : Nvidia (Jetson / Linux embarqué, heap disponible, D-158 OK) | horloge : environnement sans GPS
P3 clés : responsable : non nommé | procédure : non détaillée ; crainte explicite qu'une station volée injecte de fausses détections sur le réseau de stations
P4 critère chiffré : non obtenu
P5 engagement : non obtenu
Critères d'arrêt atteints : aucun (100 % civil D-124 OK, Linux embarqué D-158 OK, Apache 2.0 OK)
Substitut actuel : lien radio classique entre stations Nvidia (piste LoRa envisagée)
Verdict besoin : Faible (P1 non prouvé, moins de 3 critères complets ; besoin sécurité contre le vol de station confirmé qualitativement)
Verdict intégration : Intégrable (Linux embarqué / Nvidia, charge utile minuscule, Apache 2.0 OK)
Citation marquante (anonymisée) : « On ne veut pas qu'une des stations soit volée et envoie de fausses informations sur notre réseau de stations. »
```

## Critères d'adoption relevés

- **Licence** : Apache 2.0 OK.
- **Périmètre civil (D-124)** : confirmé (aéroports et sites industriels).

## Enseignements pour `mx`

1. **Authenticité et révocation hors ligne** : même sans douleur réseau forte aujourd'hui, le risque qu'une station isolée soit volée et injecte de fausses alertes est identifié comme prioritaire — c'est le cœur de la signature Ed25519 + révocation à horizon de `mx`.
2. **Charge utile compatible palier 1** : un état binaire (`détecté / non détecté` + identifiant) tient largement dans les 176–211 o d'une opération `mx`, y compris si le passage à LoRa se concrétise.
