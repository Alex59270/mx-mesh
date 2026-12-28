# Civil très contraint : contraintes et réponses, au 2026-12-28

Note de synthèse, ne décide rien. Périmètre d'usage : `docs/ARCHITECTURE.md` §1 (D-124), des
communications civiles. « Livré » : présent sur `main`. « Prévu » : pas encore sur `main`.
Aucun chiffre ne vient d'une carte.

## Contraintes

| Contrainte | Pourquoi elle existe | Réponse (décision) | État |
|---|---|---|---|
| Trames de 200 o | liens radio à très petit budget d'octets | budget de trame de 200 o, en-têtes de transport non compris (D-046) ; enveloppe d'au plus 196 o (D-047) | livré |
| Contenu utile dans 196 o | la signature et les parents prennent l'essentiel de la place | une `obs` de 64 o et un `state` à 2 parents de 32 o doivent tenir (D-080) : 161 o et 163 o mesurés, forme compressée à nom court (hôte) | livré |
| Liens trop petits une fois chiffrés | en-têtes et chiffrement réduisent la place | budget mx utile calculé à l'ouverture, en-têtes et chiffrement déduits, et refus sous 200 o (D-198) | livré dans `mx-transport-udp`, `mx-transport-zenoh` et `mx-crypto-link` ; l'hôte transmet lui-même ce budget au moteur (`docs/INTEGRATION.md` §9) |
| Coupures longues | des nœuds restent isolés puis reviennent | réconciliation par plages en trame `06` (D-181), comparée à une ligne de base naïve (D-056) | livré |
| Révocation hors ligne | une clé capturée peut signer des écritures antidatées, sans serveur à interroger | horizon de révocation commutatif (D-028), recalcul et aucun relais d'écriture révoquée (D-138) | livré, avec la réserve ci-dessous |
| Auditabilité, licence | un intégrateur doit pouvoir lire, vérifier et réutiliser le code | code public sous Apache 2.0 (`LICENSE`, `Cargo.toml`, `docs/brief/brief-v2.md`) ; **aucune D-NNN ne la fixe** (D-001 la mentionne seulement) | livré |
| Souveraineté : pas de dépendance extraterritoriale | ne pas dépendre d'un tiers pour faire fonctionner le réseau | aucune D-NNN dédiée ; voir « Ce qui est prouvé » | partiel |
| Petites puces | peu de RAM et de Flash | classes matérielles (D-131) ; `no_std` + `alloc` (D-158) ; pile ≤ 24 Ko, et Flash de 450 Ko en seuil d'alerte (D-194, D-250) | livré sur émulateur ; carte en attente |
| Petites puces sans tas | systèmes statiques sans allocateur | hors périmètre v1 (D-158) | non prévu en v1 |
| Chiffrement de lien | la signature authentifie mais ne cache rien | `mx-crypto-link`, 3 modes (D-134, D-197) ; mode à choisir, aucun par défaut avant `noise` (D-240) | livré en partie : clé partagée (`aead_psk`) et `external` livrés, `noise` à venir (#472) |

## Réserve sur la révocation (D-246)

Formule à employer jusqu'à la correction de #521 : « révocation garantie hors partition
simultanée ». Jamais « révocation garantie ».

## Ce qui est prouvé sur la souveraineté

- Le code est ouvert, sous Apache 2.0.
- Les primitives sont publiques : Ed25519, et SHA-256 (D-087).
- Aucun service central n'est nécessaire : le registre des clés circule comme des opérations
  signées, et l'ancre de confiance est une liste de clés d'administration fixée par la
  configuration de chaque nœud (D-027).

Non prouvé, à ne pas affirmer : l'origine des puces, des outils, des bibliothèques tierces et des
services qui hébergent le code. Rien ne dit qu'ils sont européens.

## Chiffres

- Pire `Tick` de recalcul en classe 0 : **2,70 M d'instructions** (émulé, `12×20`, #409). Dernière
  lecture : 2,80 M (#487, graine 1).
- Enveloppe d'une opération qui part seule : au plus **196 o**.
- Environ **240 opérations** (`12×20`) avec le journal en RAM sur 256 Ko (émulé).

## Plan de rédaction de la page « Why mx » (D-146)

Règles : seulement le livré et le mesuré, renvoi à `docs/RESULTATS.md`, aucune affirmation
d'unicité, complétée à chaque tranche.

1. Le problème : liens coupés, intermittents, à faible débit, dans des environnements critiques
   civils.
2. Ce que mx fait aujourd'hui : synchronisation de données signées, fusion des états,
   réconciliation après coupure, fonctionnement sans service central.
3. Petites trames : 196 o, avec les tailles mesurées.
4. Révocation : « révocation garantie hors partition simultanée » (D-246).
5. Petites puces : chiffres d'émulateur, avec la mention « mesure sur hôte uniquement, mesure MCU
   en attente » (D-158).
6. Licence et code ouvert : Apache 2.0, primitives publiques.
7. Limites : renvoi à `docs/LIMITES.md`. Pour le chiffrement de lien, la page ne cite que les modes
   livrés (clé partagée et `external`, qui ne chiffre pas) et dit que le mode est à choisir (D-240) ;
   `noise` y entre une fois livré. Les constats de veille sont datés, critère par critère.
