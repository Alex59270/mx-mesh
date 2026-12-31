# Démonstration : cinq nœuds en chaîne sous Docker

Cinq `mx-node` en chaîne, `a – b – c – d – e`. `a` et `d` ont chacun leur serveur TAK d'essai
(`taky`) ; `b`, `c` et `e` publient vers un témoin, un faux serveur qui note ce qu'il reçoit. Un
objet posé sur un serveur TAK doit arriver chez l'autre en passant par les nœuds.

## Ce que cela ne montre pas

Cette démonstration tourne sur une seule machine, avec des liens simulés. Elle ne prouve rien sur
une vraie radio, la portée, la batterie, le nombre d'appareils ou des horloges mal réglées.

Seules les positions passent. **mx ne transmet ni alerte, ni évacuation, ni dessin : ne pas compter
sur lui pour l'urgence.** mx garde la dernière position de chaque objet, pas son trajet.

Les cinq nœuds partagent une même clé d'essai pour leurs liens. Aucune coupure, comparaison avec et
sans mx, ni exclusion d'un nœud n'est montrée ici.

## Lancer, vérifier, arrêter

Il faut Linux amd64, Docker et Docker Compose, le droit d'employer Docker (qui vaut un accès
administrateur à la machine) et un accès réseau pour la première construction (images de base,
paquets Python, dépendances Rust). Depuis la racine du dépôt :

```sh
sh demo/demo.sh lancer        # construit les images, crée les clés, démarre les dix conteneurs
sh demo/demo.sh verifier      # pose un objet sur chaque serveur TAK et attend l'accord des cinq nœuds
sh demo/demo.sh mesurer 10    # temps d'un objet dans chaque sens, sur 10 passages
sh demo/demo.sh arreter       # efface conteneurs, réseaux, volumes et secrets
```

`arreter` marche aussi après un lancement interrompu. Les images `mx-demo-noeud` et
`mx-demo-outils` et le cache de construction restent ; les retirer : `docker rmi mx-demo-noeud
mx-demo-outils`.

`lancer` rend la main quand les serveurs TAK et les témoins écoutent ; il sort en 1, en nommant le
premier qui n'écoute pas, après 60 s d'attente au plus pour chacun.

`verifier` prend le délai en secondes en argument (120 sans lui). Il sort :

| Code | Sens |
|---|---|
| 0 | les cinq nœuds ont les objets posés, à la même position et à la même heure |
| 1 | un service est arrêté, avant ou pendant l'attente (nommé), ou un objet n'a pas pu être posé |
| 2 | pas d'accord dans le délai : chaque objet manquant ou différent est listé, nœud par nœud ; un accord atteint trop tard sort aussi en 2 |

Pour `a` et `d`, le contrôle porte sur l'objet venu de l'autre serveur, lu sur leur `taky`. Que leur
propre objet soit sorti se voit chez les autres nœuds.

## Temps observés

Mesuré sur conteneurs, une seule machine, sans perte ni retard ajoutés, de `a` à `d` (trois liens),
en deux lancements :

| Lancement (commit) | Sens | Passages | Médiane | Étendue |
|---|---|---:|---:|---|
| 1 (`1d41f8d2`) | `a` vers `d` | 12 | 9,1 s | de 0,3 à 59,4 s |
| 1 (`1d41f8d2`) | `d` vers `a` | 12 | 20,2 s | de 1,6 à 29,1 s |
| 2 (`736397cc`) | `a` vers `d` | 12 | 15,7 s | de 3,2 à 34,2 s |
| 2 (`736397cc`) | `d` vers `a` | 12 | 40,3 s | de 27,2 à 54,2 s |

Le temps compte de la pose sur un serveur TAK à la réception sur l'autre. **Il varie beaucoup d'un
lancement à l'autre** : ne pas tirer une valeur typique d'un seul. Il dépend entre autres de
l'instant de la pose dans le cycle des nœuds : un nœud intermédiaire peut attendre jusqu'à 30 s.
`d` vers `a` est le plus lent dans ces deux lancements, mais un lancement antérieur donnait
l'inverse ; l'écart entre les sens n'est pas expliqué.

## Ce qui est créé

`mx-node create` fait les identités, la clé partagée des liens et les droits ; `openssl` fait une
autorité et les certificats TLS des serveurs et des nœuds, valables 7 jours. Tout naît au lancement
dans des volumes Docker ; rien n'est dans le dépôt ni dans les images. La clé d'administration reste
dans le volume `mx-demo_admin`, qu'aucun nœud ne monte. La clé de l'autorité TLS n'est jamais écrite
sur disque. Qui a la main sur Docker lit ces volumes.

Chaque lien a son réseau Docker, sans route vers l'extérieur : deux nœuds non voisins n'ont aucun
chemin direct. La passerelle de chaque réseau mène toutefois à la machine hôte : un conteneur peut
joindre ce qu'elle écoute sur toutes ses adresses. Chaque serveur TAK n'est joignable que de son
nœud. Aucun port n'est publié. Les conteneurs tournent sans privilège (utilisateur 10001, aucune
capacité).

Le projet Compose se nomme `mx-demo` et prend les sous-réseaux `10.214.1.0/24` à `10.214.4.0/24` et
`10.214.11.0/24` à `10.214.15.0/24`. Si l'un est déjà pris, `lancer` échoue : faire `arreter`, puis
libérer le sous-réseau.

La construction n'envoie à Docker que ce que `.dockerignore` nomme. Un fichier non suivi par git
sous `crates/` ou `xtask/` en fait partie, sauf les clés, certificats, `.env`, `.redb` et `.epoch` :
il entre dans l'étape de construction, pas dans les images finales.

## Versions et licences

Images de base, figées par empreinte dans `Dockerfile` : `rust:1.101.0-slim-trixie` (construction),
`debian:trixie-slim` (nœuds), `python:3.13.18-slim-trixie` (serveurs et témoins). Elles contiennent
des paquets Debian sous diverses licences, dont la GPL, et CPython sous licence PSF.

Paquets Python, figés avec leurs empreintes (`requirements.txt` ; `taky` dans `Dockerfile`) :

| Licence | Paquets |
|---|---|
| MIT | `taky` 0.10, `blinker` 1.9.0, `gunicorn` 27.0.1, `pytz` 2026.6, `redis` 8.2.1, `setuptools` 79.0.1 |
| MIT-0 | `cffi` 2.1.1 |
| BSD | `click` 8.5.1, `dateutils` 0.6.12, `Flask` 2.3.3, `itsdangerous` 2.2.0, `Jinja2` 3.1.6, `lxml` 6.2.1, `MarkupSafe` 3.0.4, `pycparser` 3.12, `python-dateutil` 4.0.0, `Werkzeug` 3.1.9 |
| Apache-2.0 | `tzdata` 2026.6 ; `cryptography` 51.0.1 (ou BSD) |

La roue binaire de `lxml` embarque aussi iconv, sous LGPL 2.1. Les images sont construites chez
soi pour l'essai et **ne sont pas publiées** ; les publier demanderait de joindre ces textes. `taky`
est en bêta et sans version depuis 2024 ; il ne sert qu'à l'essai.

## Essais du témoin

```sh
python3 -B -m unittest discover -s demo
```

La CI ne lance ni Docker ni ces essais : la démonstration se vérifie à la main.
