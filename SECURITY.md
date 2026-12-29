# Signaler une faille

Utilisez le **signalement privé de GitHub** : onglet « Security » du dépôt, puis
« Report a vulnerability ». **N'ouvrez pas de ticket public** et ne décrivez pas la faille dans une
pull request.

## À joindre

- le commit ou le tag concerné, et le crate ou le programme ;
- la configuration utile (transport, chiffrement de lien, rôle des nœuds), sans clé ni secret ;
- les étapes pour reproduire, ou un test, et la graine s'il s'agit d'une simulation ;
- l'effet observé, et ce qu'un attaquant doit posséder (accès au lien, clé, accès au disque).

## Ce à quoi vous attendre

mx est un **prototype de recherche** : aucune version corrigée n'est garantie et aucun délai n'est
promis.

Avant de signaler, voyez si le point est déjà connu : [menaces](docs/SECURITE.md) et
[limites](docs/LIMITES.md).
