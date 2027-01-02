# Démonstration : cinq nœuds en chaîne sous Docker

Cinq `mx-node` en chaîne, `a – b – c – d – e`. `a` et `d` ont chacun leur serveur TAK d'essai
(`taky`) ; `b`, `c` et `e` publient vers un témoin, un faux serveur qui note ce qu'il reçoit. Un
objet posé sur un serveur TAK doit arriver chez l'autre en passant par les nœuds.

## Ce que cela ne montre pas

Cette démonstration tourne sur une seule machine, avec des liens simulés. Elle ne prouve rien sur
une vraie radio, la portée, la batterie, le nombre d'appareils ou des horloges mal réglées.

Avec un serveur TAK, seules les positions passent : **ni alerte, ni évacuation, ni dessin ; ne pas
compter sur mx pour l'urgence.** Le mode texte de `mx-node`, hors de cette démonstration, porte des
écritures d'un programme, alertes comprises, sans garantir leur arrivée. mx garde la dernière
position de chaque objet, pas son trajet.

Les cinq nœuds partagent une même clé d'essai pour leurs liens. Les coupures sont posées par le
noyau de la machine (`netem`) sur des liens virtuels. Aucune
exclusion d'un nœud n'est montrée ici.

## Lancer, vérifier, arrêter

Il faut Linux amd64, Docker et Docker Compose, `flock` et `setsid` (paquet `util-linux`, pour les
coupures), le droit d'employer Docker (qui vaut un accès administrateur à la machine) et un accès
réseau pour la première construction (images de base, paquets Python, dépendances Rust). Depuis la
racine du dépôt :

```sh
sh demo/demo.sh lancer        # construit les images, crée les clés, démarre les dix conteneurs
sh demo/demo.sh verifier      # pose un objet sur chaque serveur TAK et attend l'accord des cinq nœuds
sh demo/demo.sh mesurer 10    # temps d'un objet dans chaque sens, sur 10 passages
sh demo/demo.sh scenario      # les quatre cas de coupure, l'un après l'autre
sh demo/demo.sh arreter       # efface conteneurs, réseaux, volumes et secrets
```

`arreter` marche aussi après un lancement interrompu. Les images `mx-demo-noeud`,
`mx-demo-outils` et `mx-demo-liens` et le cache de construction restent ; les retirer : `docker rmi
mx-demo-noeud mx-demo-outils mx-demo-liens`.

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

## Coupures et retours

La démonstration lancée, `sh demo/demo.sh coupure CAS [secondes] [délai]` joue un cas (90 s de
coupure et 120 s de délai sans précision), `scenario` joue les quatre :

| Cas | Geste | Côtés pendant la coupure |
|---|---|---|
| `lien` | coupe le lien `c–d` | `a b c` et `d e` |
| `noeud` | isole `d` (ses liens `c–d` et `d–e`) | `a b c`, `d`, `e` |
| `partage` | partage entre `a b` et le reste | `a b` et `c d e` |
| `pertes` | 30 % de pertes et 200 ms de retard sur `c–d`, dans chaque sens | aucune coupure |

Les nœuds ne sont ni arrêtés ni prévenus : les paquets disparaissent sans erreur. Chaque cas
rétablit d'abord tous les liens, pose un objet sur chaque serveur TAK (donc de chaque côté), attend,
vérifie, rétablit et attend l'accord. Avant de rétablir, et sauf pour `pertes`, le script exige que
chaque nœud ait les objets posés de son côté et **aucun de ceux de l'autre**. `scenario` contrôle en
plus, à la fin, les objets des quatre cas. `e`, seul dans le cas `noeud`, n'a aucun des deux objets ;
ce cas ne montre pas que `e` reçoit encore quelque chose.

| Code | Sens |
|---|---|
| 0 | accord des cinq nœuds après le retour |
| 1 | un service arrêté, un objet non posé, un lien qui ne se coupe ou ne se rétablit pas, ou un autre scénario en cours |
| 2 | pas d'accord dans le délai après le retour |
| 3 | pendant la coupure, un côté n'a pas reçu son objet, ou a reçu celui de l'autre |

Voir le contrôle échouer, avec un lien laissé coupé (code 2) :

```sh
sh demo/liens.sh couper cd
sh demo/demo.sh verifier
sh demo/liens.sh retablir
```

Ctrl+C, `SIGTERM` et `SIGHUP` pendant `coupure`, `scenario` ou `mesurer-retour` rétablissent les
liens avant de sortir. La remise en état dure quelques secondes et s'annonce à l'écran ; d'autres
Ctrl+C pendant ce temps sont sans effet. Un `SIGKILL` ou l'arrêt de la machine ne le peuvent pas :
`sh demo/liens.sh retablir`, ou `sh demo/demo.sh arreter`.

Si la remise en état ne finit pas (Docker ne répond plus), tuer le script et `liens.sh retablir`,
repérés par `pgrep -af 'demo.sh|liens.sh'`, avec `kill -KILL` (les autres signaux sont ignorés), puis
`sh demo/demo.sh arreter`.

`retablir` échoue tant qu'un nœud est arrêté (tué pendant une coupure, par exemple) : le redémarrer
d'abord, ou tout effacer avec `arreter`.

```sh
docker compose -p mx-demo -f demo/compose.yml start c   # le nœud arrêté
sh demo/liens.sh retablir
```

Un seul de `coupure`, `scenario` et `mesurer-retour` à la fois : un second est refusé (code 1) sans
toucher aux liens. Le verrou (`/tmp/mx-demo.lock`, par `flock`) tombe avec le processus, même tué.
Les gestes de `liens.sh` à la main ne le prennent pas.

À la main, sans scénario ; ces gestes restent en place jusqu'à `retablir` :

```sh
sh demo/liens.sh couper cd            # ab, bc, cd ou de
sh demo/liens.sh isoler d             # tous les liens d'un nœud
sh demo/liens.sh partager a,b         # tout lien dont un seul bout est dans le groupe
sh demo/liens.sh degrader cd 30 200   # pertes en %, retard en ms, dans chaque sens
sh demo/liens.sh etat
sh demo/liens.sh retablir             # tous les liens, ou ceux nommés
sh demo/liens.sh nettoyer             # efface les conteneurs brefs restés après une interruption
```

### Droits nécessaires

Poser une règle réseau demande la capacité `NET_ADMIN`. Les nœuds ne l'ont pas et gardent
`cap_drop: ALL`. `liens.sh` lance pour chaque bout de lien un conteneur bref (image
`mx-demo-liens`), qui rejoint la pile réseau du nœud, reçoit cette seule capacité, pose ou retire la
règle avec `tc`, puis s'efface. Il ne règle que la pile réseau du nœud, jamais celle de la machine ;
comme le nœud, il peut toutefois joindre la machine par la passerelle (voir plus bas). Le script ne
vise que les conteneurs du projet `mx-demo`.

Un signal reçu pendant que Docker crée ce conteneur peut le laisser sur place, créé mais jamais
démarré. La remise en état après le signal et `arreter` retirent ces restes, reconnus à leur
étiquette `mx.demo.coupure=mx-demo` ; après un geste à la main interrompu, `sh demo/liens.sh
nettoyer` le fait aussi.

Le noyau de la machine doit fournir le module `sch_netem`. Il le charge de lui-même à la première
pose, et le module reste chargé ensuite. S'il manque, `liens.sh` le dit et sort en 1.

### Temps de retour à l'accord

`sh demo/demo.sh mesurer-retour 10 lien` joue dix fois un cas, avec une coupure de 90 à 119 s tirée
au hasard, et compte le temps **du lien rétabli à l'accord des cinq nœuds**. Mesuré sur conteneurs,
une seule machine, cas `lien` (`c–d`), sans perte ni retard ajoutés, commit `70015122` :

| Lancement | Passages | Médiane | Étendue |
|---|---:|---:|---|
| 1 | 10 | 48,0 s | de 18,2 à 64,6 s |
| 2 | 10 | 17,8 s | de 11,5 à 34,1 s |

L'accord est constaté par des rondes de contrôle successives : un temps est surestimé de quelques
secondes. **Les deux lancements diffèrent nettement** et l'écart n'est pas expliqué : ne pas tirer
une valeur typique d'un seul. Les cas `noeud`, `partage` et `pertes` ne sont pas chronométrés ici.

## Avec et sans mx

`sh demo/demo.sh comparaison [passages] [fichier]` : [`docs/RESULTATS.md`](../docs/RESULTATS.md).
La commande demande `git` et un dépôt (le commit est écrit sur chaque ligne).
`fichier` part du dossier courant et ne doit rien contenir. Code 0 : tableau ; 1 : passage non
mesuré, aucun tableau ; 4 : charge ou mémoire hors seuil, à refaire. Les octets émis demandent les
modules `cls_matchall` et `act_gact` du noyau, chargés au besoin comme `sch_netem`.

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
capacité), sauf le conteneur bref des coupures.

Le projet Compose se nomme `mx-demo` et prend les sous-réseaux `10.214.1.0/24` à `10.214.4.0/24` et
`10.214.11.0/24` à `10.214.15.0/24`. Si l'un est déjà pris, `lancer` échoue : faire `arreter`, puis
libérer le sous-réseau.

La construction n'envoie à Docker que ce que `.dockerignore` nomme. Un fichier non suivi par git
sous `crates/` ou `xtask/` en fait partie, sauf les clés, certificats, `.env`, `.redb` et `.epoch` :
il entre dans l'étape de construction, pas dans les images finales.

## Versions et licences

Images de base, figées par empreinte dans `Dockerfile` : `rust:1.101.0-slim-trixie` (construction),
`debian:trixie-slim` (nœuds et conteneur des coupures), `python:3.13.18-slim-trixie` (serveurs et
témoins). Elles contiennent des paquets Debian sous diverses licences, dont la GPL, et CPython sous
licence PSF.

Paquets Python, figés avec leurs empreintes (`requirements.txt` ; `taky` dans `Dockerfile`) :

| Licence | Paquets |
|---|---|
| MIT | `taky` 0.10, `blinker` 1.9.0, `gunicorn` 27.0.1, `pytz` 2026.6, `redis` 8.2.1, `setuptools` 79.0.1 |
| MIT-0 | `cffi` 2.1.1 |
| BSD | `click` 8.5.1, `dateutils` 0.6.12, `Flask` 2.3.3, `itsdangerous` 2.2.0, `Jinja2` 3.1.6, `lxml` 6.2.1, `MarkupSafe` 3.0.4, `pycparser` 3.12, `python-dateutil` 4.0.0, `Werkzeug` 3.1.9 |
| Apache-2.0 | `tzdata` 2026.6 ; `cryptography` 51.0.1 (ou BSD) |

Le conteneur des coupures ajoute `iproute2` de Debian (GPL-2.0, selon le fichier `copyright` du
paquet), installé à la construction avec ses dépendances, sans version figée.

La roue binaire de `lxml` embarque aussi iconv, sous LGPL 2.1. Les images sont construites chez
soi pour l'essai et **ne sont pas publiées** ; les publier demanderait de joindre ces textes. `taky`
est en bêta et sans version depuis 2024 ; il ne sert qu'à l'essai.

## Essais du témoin et des scripts

```sh
python3 -B -m unittest discover -s demo
```

La CI ne lance ni Docker ni ces essais : la démonstration se vérifie à la main.
