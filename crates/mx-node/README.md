# mx-node

Programme d'un nœud mx relié à un serveur TAK ou, en mode texte, à un programme. Il lit un fichier
de configuration, le juge avec les clés et les droits qu'il désigne, crée la clé d'une machine ou les
fichiers d'un essai de deux à cinq nœuds en chaîne et, sous Linux, lance le nœud : un lien par
voisin, journal, serveur TAK ou lignes JSON, jusqu'à un arrêt demandé.

## Limites, à lire avant de s'en servir

- **Ne pas compter sur lui pour l'urgence.** Avec un serveur TAK, seuls passent les objets CoT de
  position : ni alerte, ni évacuation, ni dessin, ni itinéraire. Le mode texte porte des écritures
  `flash`, sans garantir leur arrivée.
- **L'état ne dit pas tout.** Ce qu'un voisin refuse d'une écriture d'ici n'est pas connu ici
  (#607), et à deux nœuds une heure fausse peut ne donner aucune alerte (voir « Heure »).
- **Heure.** Lancer le nœud seulement une fois l'heure synchronisée. À deux nœuds, une heure fausse
  peut ne donner aucune alerte : comparer `date -u` sur les deux machines. Redémarrer ne suffit que
  pour une heure qui était en retard. Après une avance de plus de 10 minutes, attendre que l'heure
  rattrape la date fausse ou, nœud arrêté, mettre de côté le seul journal en gardant le fichier
  d'époque : les objets que les autres nœuds n'ont pas sont alors perdus, et les révocations
  oubliées (L-33 de `docs/LIMITES.md`).
- **Cinq nœuds au plus avec `create`, en chaîne.** Aucune commande n'ajoute un nœud à un essai :
  en créer un autre avec le bon nombre, dans un dossier neuf, et repartir de ses clés, de ses
  droits et de journaux neufs. Des droits signés autrement s'ajoutent par un fichier (« Droits »).
- **Au-delà d'un voisin direct, c'est lent.** Une position peut mettre jusqu'à 90 s pour traverser la
  chaîne de cinq (calculé, sans perte). Essayé en boucle locale au temps simulé, pas sur cinq
  machines.
- **1 024 objets TAK** suivis au plus. Une fois ce nombre atteint, tout objet neuf est refusé, sur
  tous les nœuds ; ceux dont la validité est longue gardent leur place, même après un redémarrage.
- Rien n'est supprimé sur un serveur TAK avant le `stale` de l'objet, retrait compris.
- Le journal est validé sur disque au plus une fois par tour (#544). Un `state` l'est avant d'être
  envoyé ; une `obs` peut être envoyée avant, puis manquer au journal après un arrêt brutal (D-225,
  D-259).
- Un arrêt brutal avant la validation sur disque d'une révocation reçue laisse le nœud comme s'il ne
  l'avait pas reçue : au redémarrage, l'objet révoqué peut repartir vers TAK. Le voisin qui l'a
  envoyée la rend à la reconnexion et le nœud retire alors l'objet ; le serveur TAK le garde
  jusqu'à son `stale`.
- Clé partagée posée à la main : `mx-node` ne propose pas la rotation, et révoquer un nœud ne
  ferme pas son lien (#473). Effacer ou restaurer un nœud impose de changer la clé sur tous les
  nœuds qui la partagent (ci-dessous).
- La boucle se réveille toutes les 20 ms : consommation au repos à revoir avant les appareils sur
  batterie.
- Après l'arrêt d'un nœud, reposer les repères : un serveur ne renvoie pas forcément à `mx-node`
  ceux posés pendant l'arrêt. `taky` les renvoie ; OpenTAKServer a rendu un objet après 5 s et 40 s
  d'arrêt, mais pas avant la première connexion ; un arrêt long n'a pas été essayé.

## Lancer et arrêter

```sh
cargo build --release -p mx-node          # le programme : target/release/mx-node
target/release/mx-node check a/node.toml
target/release/mx-node run a/node.toml    # reste au premier plan
```

Un chemin qui commence par `~` n'est pas développé dans la configuration. Hors les lignes JSON du
mode texte, tout est écrit sur la sortie d'erreur : « nœud lancé » donne la clé publique et la
taille de trame ; sans `--json` ni section `[tak]`, le nœud le dit et tourne avec ses seuls
voisins ; puis les lignes d'état et les avis du nœud (« Lire l'état »).

Après « nœud lancé », une sortie d'erreur qui n'est pas lue ne retient pas le nœud : au-delà de 64
lignes en attente, les lignes sont perdues, et leur nombre est dit quand l'écriture reprend. Il sort
avant les lignes encore en attente (64 au plus), qui sont anciennes et sans date : un « reçu il y a
3 s » lu alors ne décrit pas l'état présent. Un tube déjà plein au démarrage, lui, bloque encore le
nœud, et `SIGTERM` reste alors sans effet : lire la sortie, ou `kill -9`. Une ligne que la sortie
refuse (tube fermé) est perdue sans être comptée.

**Arrêt** : Ctrl+C ou `SIGTERM`. Le client TAK, s'il y en a un, s'arrête, puis le nœud, et le code
de retour est 0.
Ce qui n'a pas encore été envoyé à un voisin ne part pas avant le prochain lancement. Une sortie
d'erreur bloquée ajoute jusqu'à 1 s à l'arrêt, le temps d'attendre les dernières lignes. Un second
Ctrl+C ne force rien : si l'arrêt ne finit pas, `kill -9`.

**Code 1** : un refus au démarrage, dit sur la sortie d'erreur, ou un disque qui ne s'écrit plus en
cours de route (le nœud s'arrête et dit quoi faire).

**Au redémarrage**, le nœud retrouve son journal. Après une remise à zéro (`reset-journal`, ou un
autre programme), une ligne `ATTENTION` le dit une fois : joindre un voisin avant d'écrire. Elle
est tenue pour lue dès qu'elle est écrite : avec la sortie d'erreur vers `/dev/null`, personne ne la
verra.

**Lien sain mais rien n'arrive** : vérifier que le receveur a l'enrôlement et le droit de l'auteur,
par son fichier des droits ou reçus d'un voisin, sans révocation ni retrait qui les vise (des
fichiers différents d'un nœud à l'autre sont normaux ; `mx-node rights` n'affiche que le fichier,
pas ce que le journal a reçu), le théâtre et l'heure ; puis `link.key`, `key_id` et
`link.neighbor`. Un refus chez le receveur reste invisible (#607).

**Journal perdu** : s'il manque alors que le fichier d'époque est là (`aead_psk`), un journal neuf
est créé, et une ligne `ATTENTION` le dit. En `external`, rien ne permet de le voir.

**Journal abîmé** : `mx-node` refuse de démarrer et n'y touche pas. Le copier à l'abri, puis voir
« Remettre à zéro un journal abîmé ».

**Changer la clé partagée** : sur une machine, `head -c 32 /dev/urandom > link.key`, copier ce
fichier sur toutes les autres qui la partagent, puis `chmod 600 link.key` sur chacune, tous ces
nœuds arrêtés.

Le journal porte les objets en clair. Sous Unix, lui et son `.lock` sont créés sans droit pour le
groupe ni pour les autres (0600, ou moins selon l'`umask`). Un journal déjà là garde ses droits :
s'il est plus ouvert, faire `chmod 600` sur lui et sur les `journal.redb.damaged-N`. Un `.lock` déjà
là est ramené à 0600, sauf si c'est un lien, s'il a un autre nom ou si le système le refuse ; s'il
n'est pas un fichier ordinaire, le démarrage est refusé. Garder aussi le journal dans un dossier en
mode 0700.

## Mode texte (`--json`)

`mx-node run <configuration> --json` remplace le serveur TAK par les entrée et sortie standard : un
objet JSON par ligne. La section `[tak]` est alors refusée, et le droit sur `<cell>/obs/cot` n'est
pas exigé. La section `[cot]` reste exigée, pour sa seule `cell`, que la ligne `ready` annonce.
`mx-node check <configuration> --json` juge la configuration de la même façon.

```json
{"v":1,"op":"write","id":"p1","entity":"/t1/c1/obs/pos/a","text":"48.85,2.35"}
```

### Les lignes (version 1)

Chaque ligne, dans les deux sens, porte `"v":1`. Une demande a les champs `op` (`write`), `id`
(1 à 64 caractères, rendu dans la réponse), `entity` (classe `obs` ou `state`), `priority` (`flash`,
`immediate` ou `routine`, par défaut) et un seul de `text` ou `hex` (chiffres `0-9a-f`). Elle fait
16 384 octets au plus et finit par `\n` : `\r\n`, un champ inconnu ou en double sont refusés.
Le contenu, lui, doit tenir avec la signature dans une trame du lien. Avec `frame_bytes = 1200`,
qu'écrit `create` : 1 100 octets passent pour une `obs` et 1 207 sont refusés (`too_large`) ; un
`state` réécrit en accepte un peu moins (1 079 octets mesurés).

| `type` en sortie | Autres champs | Dit |
|---|---|---|
| `ready` | `node`, `theatre`, `cell` | le nœud est lancé ; `node` est sa clé publique |
| `written` | `id`, `durable` | écriture acceptée ici |
| `refused` | `id`, `reason`, `message` | écriture non faite : `name`, `class`, `access`, `too_large`, `unsupported`, `clock`, `storage`, `stopping`, `internal` |
| `error` | `line`, `id` (ou `null`), `reason`, `message` | ligne non comprise : `malformed`, `too_long`, `version` ; le nœud continue |
| `data` | `entity`, `hlc`, `time_ms`, `text` ou `hex` ; au besoin `priority`, `author`, `replay` | valeur d'un nom ; `priority` et `author` pour une `obs` seulement |
| `retracted` | `entity` | la valeur de ce nom est retirée (révocation) |
| `blocked` | `entity`, `author` | écriture à refaire (`docs/INTEGRATION.md` §11) |
| `lost` | `count` | tant de lignes abandonnées, faute de lecture |

La sortie standard ne porte que ces lignes ; les messages vont sur la sortie d'erreur.

### Écrire un programme

[`examples/echange.py`](examples/echange.py), en Python sans paquet à installer, est le même sur
chaque nœud. Après `create` (« Créer les clés d'un essai ») et `cargo build --release -p mx-node`,
dans deux terminaux :

```sh
python3 crates/mx-node/examples/echange.py target/release/mx-node essai/a/node.toml
python3 crates/mx-node/examples/echange.py target/release/mx-node essai/b/node.toml
```

- **Lire la sortie dans un fil à part.** Après 256 réponses non lues, le nœud ne lit plus l'entrée :
  un programme qui écrit sans lire finit par se bloquer, pas le nœud.
- **Ses propres écritures reviennent** en `data`.
- **À la relance, tout est redonné**, une ligne par nom, avec `replay` : reconnaître une valeur déjà
  vue par `entity` et `hlc`. Après un arrêt brutal, une `obs` non `flash` des 30 dernières secondes
  peut manquer au journal : elle ne revient que si un voisin la rend, sans `replay`.
- **Sans réponse avant une coupure**, refaire l'écriture sous le même nom. Pour un `state`, la
  reprise est plus récente : elle remplace aussi ce qu'un autre nœud a écrit sous ce nom entre-temps.
- **`blocked` ne porte pas l'`op`** : le programme ne peut pas reconnaître un avis déjà vu, que le
  nœud redit après un redémarrage.
- **Le journal ne se vide pas** : un nom neuf par alerte le fait grandir sans borne, sur disque et en
  mémoire (L-35 de `docs/LIMITES.md`). Avec beaucoup de noms, le démarrage prend aussi de la
  mémoire.

Limites :

- La fin de l'entrée, comme Ctrl+C et `SIGTERM`, arrête le nœud. Une sortie fermée par le programme
  aussi, mais seulement à la prochaine ligne à écrire.
- **Garder l'entrée ouverte.** Une écriture suivie aussitôt de la fin de l'entrée, avant que le lien
  soit ouvert (environ 1 s après `ready`), ne part pas tout de suite, alerte `flash` comprise,
  malgré `written` et `durable:true` : elle part à la relance. De même, une alerte perdue ne repart,
  3 s puis 8 s après (D-272), que si le nœud tourne encore.
- À la fin de l'entrée, tout ce qui a été envoyé avant elle est fait. Au `SIGTERM` ou à Ctrl+C, les
  lignes encore dans le tube, et celle lue pendant l'arrêt, restent sans réponse : les refaire sous
  le même nom. Après une panne du stockage, les demandes prises sont refusées `storage` ; les lignes
  encore dans le tube peuvent n'avoir aucune réponse.
- Une demande prise que l'arrêt n'a pas pu faire à temps est refusée `stopping` : la refaire à la
  relance. `internal` désigne une faute de mx.
- L'arrêt dure au plus 5 s pour les demandes prises, puis 5 s pour les lignes restantes, et 1 s de
  plus si la sortie d'erreur est bloquée : `docker stop` tue par défaut à 10 s (relever avec `-t`),
  systemd attend 90 s.
- `written` dit l'écriture acceptée ici, ni envoyée ni reçue ailleurs. `durable` est faux pour une
  `obs` non `flash`.
- Une écriture identique à la précédente, encore sans réponse, attend un pas.
- Sortie non lue : la dernière valeur de chaque nom, 16 Mio, puis une ligne `lost`.
- `state` : valeur simple seulement.

## Remettre à zéro un journal abîmé

Jamais automatique. Nœud arrêté :

```sh
mx-node reset-journal a/node.toml                # dit ce qui sera perdu, ne touche à rien, code 1
mx-node reset-journal a/node.toml --accept-loss  # remet à zéro
```

`--accept-loss` confirme que la perte est acceptée :

- le nœud perd les données que ses voisins n'ont pas ;
- **des révocations peuvent manquer**, voire toutes : seules les opérations `_mx` du théâtre,
  lisibles et à la signature valide, sont reprises ;
- **joindre un voisin avant d'écrire**.

L'ancien journal est gardé entier à côté, sous `<journal>.damaged-N`, et la commande affiche son
nom ; elle n'efface rien. Elle ne lit ni n'écrit le fichier d'époque : la clé partagée reste la
même. Si le fichier d'époque est lui aussi perdu ou abîmé, le démarrage le refuse encore : changer
de clé partagée puis `reset-epoch` (« Reprise »). En `external`, il n'y a pas d'époque et la
commande est la même.

Au démarrage suivant, une ligne `ATTENTION` redit l'avertissement, une fois.

Lancer la commande **sous le compte du nœud**. Sous un autre compte (root), le journal neuf et
`<journal>.lock` peuvent rester à ce compte et le nœud ne plus démarrer, et une commande finie en
refus, en échec ou en « journal sain » peut y laisser le verrou sans le dire : nœud arrêté, vérifier
leur propriétaire et les rendre au compte du nœud. Sous Unix, une remise à zéro réussie nomme ceux à
rendre, sans changer de propriétaire ni signaler un lien, un second nom ou un autre objet qu'un
fichier : ne rendre que des fichiers ordinaires à un seul nom.

Refus, code 1, sans toucher au journal : journal sain (ci-dessous) ; journal d'un autre théâtre,
d'un autre nœud ou de version inconnue ; base qui n'est pas un journal mx ; journal absent (rien
n'est créé) ; nœud en marche (« déjà ouvert ») ; sous Unix, `<journal>.lock` qui n'est pas un
fichier ordinaire (il est nommé : le mettre de côté).

**Journal sain.** Relancée après une coupure, la commande ne sait pas dire si la remise à zéro a
abouti : elle dit le journal sain, non touché, et qu'après une remise à zéro interrompue le prochain
démarrage affichera `ATTENTION`. Elle nomme le `<journal>.damaged-N` du plus grand `N`, s'il y en a,
qui peut venir d'une remise à zéro plus ancienne. Elle ne confirme pas l'avertissement.

Un disque qui refuse laisse à la place du journal l'ancien ou le neuf, complet : relancer la
commande. Un support sans liens physiques (FAT, exFAT) ne convient pas. Sur une erreur de lecture
du support, voir `docs/INTEGRATION.md` §10.
Si la sortie standard est un tube fermé, la commande rend le code 1 alors que la remise à zéro a pu
être faite ; fermée par `>&-`, elle rend 0 et le texte est perdu. Sur un journal très abîmé, une
ligne « panicked » peut s'afficher avant un succès (`docs/INTEGRATION.md` §10).

## Lire l'état

Toutes les 10 s, et quand l'état change (voisin entendu ou silencieux, connexion au serveur), au
plus une fois par seconde hors arrêt : un état qui dure moins d'une seconde peut ne pas paraître.

```text
mx-node : voisin 4f1f2233 : reçu il y a 3 s
mx-node : serveur TAK : connecté ; reçus 12, publiés 4
```

Une ligne par voisin, dans l'ordre du fichier de configuration, puis celle du serveur. Le voisin est
désigné par les 8 premiers chiffres de sa clé publique, le début de son `link.neighbor` ; quand deux
voisins ont les mêmes, le rang de son lien suit, « (lien 2) ». Les compteurs sont ceux de ce voisin,
jamais additionnés. Ils partent de zéro à chaque lancement, et ne disent rien de ce que le voisin ou
le serveur ont reçu.

À un voisin, cela fait environ 17 000 lignes par jour avec un serveur TAK, 8 600 sans ; chaque
voisin de plus en ajoute 8 600. Un état qui change sans cesse, ou la borne d'objets atteinte, en
donne davantage : à un voisin, 260 000 au plus (trois par seconde), et 86 400 de plus par voisin
supplémentaire. Si la sortie d'erreur va dans un fichier, prévoir sa rotation.

**Voisin.** « reçu il y a N s » ; « rien reçu depuis le démarrage » ; à partir de 90 s sans rien,
« silencieux depuis N s ». Un lien sain au calme reçoit une trame toutes les 30 s environ. En
`external`, tout datagramme venu de `link.remote` compte comme reçu, sans preuve de son auteur.
Au réveil d'une machine endormie, une ligne « silencieux » peut sortir avant la première trame : la
veille compte dans le silence.
Les compteurs du lien ne figurent que non nuls : mal formées, autre pair, clé inconnue (`key_id`
différent), ancienne époque, rejouées, sceau faux (clé partagée ou `link.neighbor` différents),
autre source (datagramme d'une autre adresse que `link.remote`), envois perdus, erreurs de
réception.

- **Voisin absent** ou injoignable : « silencieux », sans « sceau faux », « clé inconnue »,
  « ancienne époque » ni « autre source » neufs. Vérifier qu'il tourne, `link.listen`,
  `link.remote` et le pare-feu.
- **« autre source » en hausse** : des datagrammes arrivent d'une autre adresse que `link.remote`,
  et le voisin n'est peut-être pas absent : vérifier `link.remote` ici et `link.listen` chez lui.
- **« ancienne époque » en hausse** : il arrive des trames d'une époque antérieure à la dernière
  reçue. Ce sont des trames rejouées, ou le fichier d'époque du voisin a été restauré : dans ce cas,
  changer la clé partagée sur tous les nœuds qui la partagent, arrêtés, puis les relancer
  (« Changer la clé partagée »).
- **Mauvaise clé** : « silencieux » et « sceau faux » (ou « clé inconnue ») en hausse, puis
  « quelqu'un émet depuis link.remote : comparer link.key, key_id et link.neighbor des deux
  nœuds ».

**Serveur TAK** (avec une section `[tak]`). État : « connexion », « négociation TLS », « connecté »,
« attente » entre deux essais. Hors de « connecté », « dernière fin » dit pourquoi l'essai ou la
connexion précédente a pris fin ; `check` ne le voit pas, puisqu'il ne connecte rien. Un serveur
calme est coupé au bout de 5 minutes de silence puis repris : ce n'est pas une panne. « refusés »
compte ce que le nœud n'a pas pris du serveur (« autre UID » y compte aussi des publications du
nœud ou des relectures du journal), « non publiés » ce qu'il ne lui envoie pas, par
motif. « illisibles » (événement hors de la forme ou des bornes CoT, une latitude de 999 par
exemple) laisse la connexion ouverte ; « service TAK » (messages `t-x-…`), « pas plus récents » et
« venus de ce serveur » sont ordinaires. La ligne « refus d'objets neufs » dit que la borne de
1 024 objets est atteinte (Limites).

**Avis du nœud.** Ceux qui peuvent revenir à chaque pas sont dits au plus une fois par 10 s, par
cause, et par voisin pour un envoi en échec, avec le nombre de fois.

| Ligne | Que faire |
|---|---|
| « écriture refusée (nom) » | vérifier le droit de ce nœud sur ce nom (`mx-node rights` sur son fichier ; une révocation ou un retrait reçu d'un voisin ne s'y voit pas), le théâtre, l'heure |
| « écriture non confirmée (nom) » | le nœud s'arrête : vérifier la place libre et les droits du dossier du journal |
| « observations récemment écrites ici ou reçues » | panne du journal : des observations récentes, même affichées ou envoyées, peuvent y manquer ; hors celles nommées par « écriture non confirmée », les autres ne sont pas nommées |
| « horloge suspecte » | corriger l'heure (« Heure ») |
| « révocation sans effet » | la clé n'est PAS révoquée par cette opération : la faire signer par assez de clés d'administration déclarées dans le fichier des droits, ou le quota de révocations est dépassé |
| « opération de registre ignorée » | la clé visée est devenue clé d'administration |
| « trame d'un émetteur non déclaré » | ne sort pas avec `mx-node` : un datagramme d'une autre source est compté « autre source » (« Voisin ») |
| « trame non envoyée au voisin … » | vérifier le `link.remote` du lien de ce voisin, et le réseau |
| « lien fermé » | relancer `mx-node` |
| « erreur du moteur » | le nœud continue ; garder la ligne |

## Avant d'être plein

Rien ne borne le journal, et rien n'est purgé. Sous Linux, `run` lit au démarrage puis toutes les
10 s la place libre du disque qui porte le journal (celle d'un utilisateur ordinaire) et la mémoire
disponible de la machine (`/proc/meminfo`), et écrit un avis sur la sortie d'erreur. Il ne refuse,
n'efface et ne retarde rien. Hors Linux, il n'y a pas d'avis.

| Ligne | Écrite quand | Que faire |
|---|---|---|
| « AVIS disque » | la place libre passe sous le plus grand de 64 Mio et de la taille du journal | libérer de la place sur ce disque sans toucher au journal |
| « AVIS mémoire » | la mémoire disponible passe sous le plus grand de 128 Mio et d'un dixième de la mémoire totale | arrêter d'autres programmes, ou prévoir une machine avec plus de mémoire |
| « AVIS redémarrage » | 1 500 octets par opération dépassent la moitié de la mémoire totale | le prochain démarrage risque d'échouer : ne pas arrêter le nœud sans besoin, prévoir une machine avec plus de mémoire |

Chaque avis dit la valeur lue, le seuil, le nombre d'opérations et le journal. Il est redit toutes
les 60 s tant que le manque dure, et cesse quand la valeur repasse 10 % au-dessus du seuil (pour le
redémarrage : quand la moitié de la mémoire vaut 10 % de plus que le besoin estimé). Une lecture
impossible est dite une fois, et le nœud continue.

Les seuils sont fixes et **supposés**, à vérifier sur une vraie carte (machine visée : Raspberry Pi
de 1 Go) ; les 1 500 octets par opération sont mesurés sur PC, au pic de l'ouverture du journal.

**Ce que l'avis ne voit pas** : une limite de mémoire de conteneur ou de service (cgroup) ; des
inodes épuisés, ou un quota ; une carte SD en fin de vie ; une montée plus rapide que les 10 s entre
deux lectures. Personne n'est prévenu si personne ne lit la sortie d'erreur. L'absence d'avis ne
dit donc pas que le nœud a de quoi continuer.

## Commandes

```text
mx-node create <dossier> <théâtre> <cellule> [nombre]  crée un essai de 2 à 5 nœuds en chaîne
mx-node init <dossier>                         crée la clé de cette machine, qui n'en sort pas
mx-node rights <fichier des droits>            affiche les droits en clair
mx-node check <configuration>                  juge la configuration, sans rien connecter
mx-node check <configuration> --json           de même, comme `run --json` la jugera
mx-node reset-epoch <configuration> --new-key  recrée le fichier d'époque perdu ou abîmé
mx-node reset-journal <configuration> --accept-loss  remet à zéro un journal abîmé
mx-node run <configuration>                    lance le nœud (Linux seulement)
mx-node run <configuration> --json             de même, en mode texte (Linux seulement)
mx-node revoke <droits> <clé d'administration> <clé publique visée> <date UTC> <fichier> [--sign]
                                               montre l'exclusion d'une machine ; `--sign` l'écrit
mx-node --version                              affiche la version et le commit du programme
```

`--version` rend une ligne, comme `mx-node 0.0.1 (commit 0a18481403ef)`. Le commit est celui que
donne la variable `MX_COMMIT` à la compilation ; sans elle, la ligne dit « commit inconnu : compilé à
la main ».

`check` lit la clé partagée, mais ne prend aucune époque et n'ouvre ni socket ni journal.

Code de retour : 0 si tout va bien, 1 pour un refus (dit sur la sortie d'erreur), 2 pour une
commande inconnue. `revoke` sans `--sign` rend aussi 1, comme `reset-epoch` et `reset-journal` sans
leur confirmation.

## Créer les clés d'un essai

Sous Linux ou un autre Unix (ailleurs, la commande refuse) :

```sh
mx-node create essai t1 c1       # deux nœuds, `a` et `b`
mx-node create chaine t1 c1 5    # cinq nœuds, `a` à `e`
```

Théâtre et cellule : lettres minuscules, chiffres, `_` et `-`, 5 caractères au plus à eux deux.
`nombre` va de 2 à 5, 2 sans lui. Le dossier doit être vide ou absent : rien n'est écrasé. Si la
commande échoue en écrivant, supprimer le dossier et recommencer.

```text
essai/admin/anchor.key                          clé d'administration : à garder hors des nœuds
essai/a/{node.toml, identity.key, rights.toml, link.key}  à donner à la première machine
essai/b/{node.toml, identity.key, rights.toml, link.key}  à donner à la seconde
chaine/{admin, a, b, c, d, e}                   à cinq nœuds : de même, un dossier par nœud
```

La commande affiche la clé publique de chaque nœud, et `check` celle du nœud jugé. `link.key` et
`rights.toml` sont les mêmes dans tous les dossiers.

**En chaîne** : `a` est relié à `b`, `b` à `a` et `c`, et ainsi de suite jusqu'au dernier ; aucun
nœud n'est relié à un autre que ses voisins. Un nœud du milieu arrêté coupe la chaîne. Un bout a une
table `[link]`, un nœud du milieu deux tables `[[link]]`.

Les adresses créées sont en boucle locale, un port par bout de lien : entre `a` et `b`, 7400 côté `a`
et 7401 côté `b` ; entre `b` et `c`, 7402 et 7403 ; puis 7404 et 7405, 7406 et 7407. Sur plusieurs
machines, remplacer chaque `link.listen` et `link.remote`.

Copier chaque dossier en gardant les droits d'accès (`scp -rp`, `rsync -a`), sinon faire
`chmod 600 identity.key link.key` et `chmod go-w node.toml rights.toml`.

La clé d'administration signe les droits : qui la détient peut tout ouvrir. Aucun nœud ne la lit ;
la ranger ailleurs, hors ligne.

## Créer la clé d'une machine

Sous Linux ou un autre Unix (ailleurs, la commande refuse), sur la machine qui emploiera la clé :

```sh
mx-node init machine
```

```text
machine/identity.key  la clé secrète : elle ne quitte pas la machine
machine/identity.pub  la clé publique, à copier : 64 chiffres hexadécimaux et une fin de ligne
```

La commande affiche la clé publique entière. Après la copie d'`identity.pub`, comparer la clé
entière sur les deux écrans : un fichier remplacé en route se voit ainsi. Le dossier doit être vide
ou absent : rien n'est écrasé. Si la commande échoue en écrivant, recommencer dans un dossier neuf.

`init` n'écrit ni configuration, ni droits, ni clé partagée.

## Les fichiers

Les clés ne doivent être lisibles que par leur propriétaire (mode 0600 ou 0400) : sous Unix, une
clé que le groupe ou les autres peuvent lire ou modifier est refusée. Hors d'Unix, les droits
d'accès ne sont pas contrôlés. Le contenu d'un fichier de clé n'est jamais affiché ; un chemin
l'est, donc une clé collée à la place du chemin d'un fichier ressort dans le message.

Sont aussi refusés : une clé partagée de 32 octets identiques ; une clé partagée au même contenu que
l'identité du nœud (en refaire une avec `head -c 32 /dev/urandom > link.key`, sur tous) ; un
`link.neighbor` tout à zéro ; un `link.remote` où rien ne peut être envoyé au voisin (égal à
`link.listen`, adresse nulle, de diffusion ou de groupe, port 0). La boucle locale reste permise,
pour un essai sur une seule machine. La diffusion d'un sous-réseau n'est pas reconnue. N'est pas
reconnue non plus une adresse de cette machine dans `link.remote`, au port de `link.listen`, quand
celle-ci écoute sur `0.0.0.0` ou `[::]` (par exemple `0.0.0.0:7400` et `127.0.0.1:7400`) : le nœud
s'écrit à lui-même et n'entend pas le voisin, avec « sceau faux » en hausse en `aead_psk`, « reçu »
en `external`. Au démarrage et pour `reset-epoch`, un `<epoch_file>.lock` qui n'est pas un fichier
ordinaire est refusé.

Sous Unix, `node.toml` et `rights.toml` sont refusés si le groupe ou les autres peuvent les
modifier (`chmod go-w`) : qui les écrit choisit les droits du nœud. Les dossiers qui les portent ne
sont pas contrôlés.

| Fichier | Format |
|---|---|
| `identity.key` | 32 octets bruts : la graine Ed25519 du nœud |
| `identity.pub` | écrit par `init` : la clé publique, 64 chiffres hexadécimaux et une fin de ligne |
| `anchor.key` | 32 octets bruts : la graine Ed25519 d'administration |
| `link.key` | 32 octets bruts : la clé partagée des liens |
| `link.epoch` | une ligne, `mx-epoch 1 <n> <contrôle>` et une fin de ligne (ci-dessous) |
| `rights.toml` | ancre et opérations signées, ci-dessous |

### Droits

```toml
version = 1
theatre = "t1"
anchor = ["<64 chiffres hexadécimaux : clé publique d'administration>"]
operations = [
  "<hexadécimal d'une enveloppe canonique de forme 0 (docs/FORMAT.md)>",
]
```

`anchor` est la liste des clés publiques d'administration. Les droits sont portés par les
opérations : l'enrôlement de chaque clé de nœud, et son droit d'écrire sous un préfixe. Chaque
opération est signée par une clé d'`anchor` et admise au registre dans l'ordre du fichier ; son
contenu est celui de `docs/FORMAT.md` §9. L'hexadécimal est en minuscules.

Le fichier est refusé en entier, avec le rang de l'opération fautive, pour : une clé ou une table
inconnue, une `version` autre que 1, un théâtre ou une clé d'ancre inutilisables, une clé d'ancre
en double, aucune opération, une opération illisible, mal signée ou refusée par le registre, plus
de 1 Mio.

`check` ne juge que le nœud de la configuration : un fichier sans l'enrôlement ou le droit d'un
autre nœud est accepté, et les écritures de celui-ci sont alors refusées tant que ces opérations
ne sont pas arrivées par un voisin.

Au démarrage, `run` range au journal les opérations du fichier qu'il n'a pas, et le nœud les
**transmet à ses voisins** (D-277) ; un journal déjà garni les reçoit en plus de ses données. Une
machine neuve se fait ainsi connaître sans toucher au fichier des droits des autres : il reste à
déclarer le lien chez son voisin et à relancer celui-ci. Les propres droits de la machine neuve
suffisent dans son fichier : ses voisins lui transmettent ceux qu'ils ont au journal. Un fichier
réduit ne limite donc pas ce qu'elle lit. Exception : un voisin d'une version antérieure n'a pas
ses droits au journal, et la machine neuve ne voit alors pas ce que les autres écrivent ; lui
donner dans ce cas un fichier complet.

Une opération mise au journal **ne s'annule plus** en l'effaçant du fichier, et peut déjà être chez
les voisins (« Exclure une machine perdue »).

`create` donne à chaque nœud le droit sur `<cellule>/obs` et `<cellule>/state`. Un fichier de
droits déjà créé n'est pas modifié : il n'a pas le second, et un `state` y est refusé. Un voisin
qui n'a pas encore reçu ce droit, ni par son fichier ni par le réseau, écarte le `state` reçu sans
le dire.

## Exclure une machine perdue

Retirer une machine, ou une ligne, d'un fichier des droits **n'écarte pas** cette machine et ne
retire **aucun droit** : les nœuds les gardent au journal et se les transmettent.

En venant d'une version antérieure, avant la mise à jour, révoquer toute machine qu'on avait écartée
en l'omettant seulement du fichier. Signer la révocation avec une copie des droits où elle figure
encore (sans son enrôlement, `revoke` refuse de signer), puis, sous l'ancienne version, ajouter les
lignes au fichier des droits de chaque nœud et le relancer.

À faire hors des nœuds, là où est la clé d'administration, avec une copie du fichier des droits.
La date est la dernière dont les écritures de la machine restent acceptées : prendre celle du
dernier contact sûr.

```sh
mx-node revoke rights.toml admin/anchor.key <clé publique> 2026-12-20T10:00:00Z exclusion.toml
```

La clé publique est celle que `create` et `check` affichent. La date s'écrit en UTC,
`AAAA-MM-JJTHH:MM:SSZ`, au plus 5 minutes après l'heure de ce poste. Rien n'est écrit : la commande
montre la clé visée, la date, l'heure du poste, qui signe, le nombre de signatures et l'effet, lu
dans le registre des droits. **Lire l'effet**, puis relancer la même commande avec `--sign`.

Si la machine n'est pas exclue, ou si la date demandée n'est pas retenue, donner `exclusion.toml` à
un autre administrateur, qui lance la même commande avec sa clé, la même clé visée et exactement la
même date. `--sign` réécrit `exclusion.toml` en entier : ses commentaires sont perdus, et un
`exclusion.toml.new` déjà présent est remplacé. Quand une seule signature ne suffit pas :
`docs/INTEGRATION.md` §11, « Qui signe ».

Une fois la machine exclue à la date demandée :

1. compléter d'abord la copie des droits donnée à `revoke` avec les lignes `operations` de
   `exclusion.toml`, et lancer toute exclusion suivante avec cette copie complétée : sans elles, la
   commande ne voit pas les exclusions précédentes et peut annoncer une exclusion qui ne tiendra
   pas ;
2. ajouter ces lignes au fichier des droits d'**un seul** nœud en service, puis relancer ce nœud :
   un nœud en marche ne lit pas le fichier. Il les range au journal et les transmet aux autres, qui
   n'ont ni à être relancés ni à changer de fichier (D-277). Si la machine exclue reliait seule deux
   parties du réseau, comme au milieu d'une chaîne, faire de même sur un nœud de chaque côté.

Un nœud coupé des autres ne l'apprend qu'à son retour. Un fichier resté sans ces lignes sur un autre
nœud ne défait pas l'exclusion. `mx-node` n'affiche pas les exclusions reçues : dans le doute sur un
nœud, lui ajouter aussi les lignes et le relancer.

Pour retirer un seul droit sans exclure la machine : un **retrait** signé
(`mx_registry::acl_retraction`), qu'aucune commande de `mx-node` ne signe encore, ajouté et transmis
de la même façon. Révocation et retrait sont **définitifs** : un octroi plus récent ne rétablit pas
un droit retiré pour le même couple clé et préfixe.

Ce que l'exclusion ne fait pas :

- la machine **reçoit toujours** tant que son lien et la clé partagée ne changent pas ;
- qui détient sa clé peut dater ses écritures d'avant l'exclusion ;
- elle se présente comme une « révocation garantie hors partition simultanée ».

## Configuration

```toml
journal = "journal.redb"
rights = "rights.toml"

[matrix.node]
identity = "identity.key"

[matrix.transport]
frame_bytes = 1200

[cot]
cell = "c1"

[transport.encryption]                 # obligatoire
mode = "aead_psk"
key_file = "link.key"
key_id = 0
epoch_file = "link.epoch"

[link]                                 # obligatoire ; à plusieurs voisins, [[link]]
neighbor = "<64 chiffres hexadécimaux : clé publique du voisin>"
listen = "127.0.0.1:7400"
remote = "127.0.0.1:7401"

[tak]                                  # facultative
connection = "tak-a"
address = "tak.example:8089"
server_name = "tak.example"
authorities = "tak/ca.pem"
certificate = "tak/client.pem"
key = "tak/client.key"
presentation = "mx-a"
publish = true
```

Les chemins relatifs partent du dossier du fichier ; ils sont rendus absolus une fois, à la
lecture : un changement de dossier courant ensuite est sans effet. Une clé ou une table inconnue est
refusée.

| Réglage | Sens |
|---|---|
| `journal` | fichier du journal, dans un dossier existant ; ni créé ni lu par `check`. Ne pas créer de fichier vide à sa place |
| `rights` | fichier des droits ; le nœud doit y être enrôlé et, sans `--json`, pouvoir écrire sous `<cell>/obs/cot` |
| `matrix.node.identity` | clé du nœud |
| `matrix.transport.frame_bytes` | octets par trame, de 200 au budget du lien : 1207 en `aead_psk`, 1232 en `external`. Sans lui, ce budget |
| `matrix.transport.resend_min_ms` | plus court délai avant le renvoi d'une requête de réconciliation, de 100 à 120 000 ms. Sans lui, 500 |
| `matrix.transport.resend_max_backoff` | plafond de l'attente doublée, en multiple du délai mesuré, de 1 à 1 000. Sans lui, 4 |
| `cot.cell` | cellule des objets CoT ; le théâtre vient du fichier des droits |
| `transport.encryption.mode` | `aead_psk` ou `external`, sans défaut. `noise` est refusé : pas encore proposé par `mx-node` |
| `transport.encryption.key_file` | `aead_psk` : la clé partagée, la même sur tous les nœuds reliés |
| `transport.encryption.key_id` | `aead_psk` : numéro de cette clé, de 0 à 15, le même sur tous |
| `transport.encryption.epoch_file` | `aead_psk` : fichier d'époque, propre à ce nœud, dans un dossier existant ; son nom ne sert à rien d'autre (ci-dessous) |
| `transport.encryption.reason` | `external` : ce qui protège le lien, non vide |
| `link.neighbor` | clé publique du voisin ; celle de ce nœud est refusée |
| `link.listen` | adresse UDP `IP:port` où ce nœud reçoit |
| `link.remote` | adresse UDP du voisin, même famille (IPv4 ou IPv6) ; les datagrammes d'une autre source sont écartés |
| `tak.connection` | identifiant du serveur, 1 à 32 octets : le même pour tous les nœuds reliés à ce serveur, différent d'un serveur à l'autre (voir ci-dessous) |
| `tak.address` | `hôte:port` |
| `tak.server_name` | nom que porte le certificat du serveur |
| `tak.authorities` | autorités de certification en PEM, les seules crues |
| `tak.certificate`, `tak.key` | identité du client (mTLS), les deux ou aucun ; clé non chiffrée |
| `tak.presentation` | nom envoyé au serveur à la connexion, facultatif |
| `tak.publish` | envoie les objets de mx au serveur ; exige `presentation`. Faux par défaut |

`[transport.encryption]` est une table de `mx-node`, distincte de `[matrix.transport]` : elle ne
s'écrit pas sous `[matrix]`.

### Plusieurs voisins

`[link]` se répète en `[[link]]`, un par voisin, à la place de la table `[link]`. La clé partagée et
`epoch_file` restent uniques, dans `[transport.encryption]`.

```toml
[[link]]
neighbor = "<clé publique de b>"
listen = "0.0.0.0:7400"
remote = "10.0.0.2:7400"

[[link]]
neighbor = "<clé publique de c>"
listen = "0.0.0.0:7401"
remote = "10.0.0.3:7400"
```

**Un port d'écoute par voisin.** Avant toute connexion, une liste vide est refusée, puis, avec le
rang du lien : un voisin en double ; un `remote` en double ; un `remote` égal au `listen` d'un des
liens ; deux `listen` du même port sur la même adresse ou dont l'une est nulle (`0.0.0.0`, `[::]`),
le port 0 restant permis. Une IPv4 écrite en IPv6 (`::ffff:10.0.0.1`) compte comme son IPv4.

Un port d'écoute que le système refuse au démarrage arrête tout : le nœud ne part pas avec les
autres liens, et le message nomme le port. Un voisin absent, muet ou à la mauvaise clé n'empêche
pas les autres.

### Liens déclarés IP

`mx-node` déclare tous ses voisins en lien IP, sans réglage. Deux effets (D-195, D-260, D-269) :

- après un silence d'un voisin, sa première opération reçue relance l'échange avec lui, sans
  attendre l'échange périodique (30 s au plus) : silence d'au moins 3 s et d'au moins deux fois
  le plus grand de ses deux derniers écarts d'une seconde ou plus. Une trame qui ne peut pas encore
  être vérifiée ne compte pas. Le gain est plus faible sous pertes ; pour une seconde coupure proche
  de la première, la médiane est même plus lente que sans relance dans 10 cas sur 48 (exemple : 6,0 s
  sans, 18,1 s avec, pour un maximum plus bas ; `docs/RESULTATS.md`, `#670`). La requête renvoyée
  est celle d'avant : une alerte `Flash` écrite après elle, pendant la coupure, peut attendre
  l'échange périodique ;
- une alerte `Flash` reçue d'un voisin repart aussitôt vers les autres. `mx-node` n'en écrit pas
  lui-même : cela vaut pour celles d'un autre programme de la chaîne. Sur un maillage à boucles,
  ou un transport qui route déjà, cela fait des doublons.

## Chiffrement du lien

**`aead_psk`** chiffre chaque trame avec la clé partagée (`mx-crypto-link`). **`external`** laisse
passer les trames : `mx` ne chiffre rien, et un avertissement avec la raison sort sur la sortie
d'erreur à chaque ouverture du lien. Ni métrique ni console ne le signalent encore.

**Époque.** À chaque ouverture du lien, `aead_psk` augmente un numéro gardé dans `epoch_file`,
l'écrit durablement, puis seulement émet. **Une époque répétée sous la même clé fait perdre la
confidentialité.** Le premier démarrage crée le fichier. Ensuite, le démarrage est refusé si le
fichier est abîmé, ou absent alors que le journal existe ; et si un autre programme le tient. Un
journal qui est un lien symbolique sans cible est refusé à la lecture ; posé après, il compte comme
existant.

**Un seul `epoch_file` par identité et par clé partagée.** La clé de chiffrement d'un émetteur ne
dépend que de la clé partagée et de son identité : un second fichier d'époque sous la même identité
et la même clé (autre configuration, autre programme, même vers un autre voisin) répète les nonces,
et la confidentialité est perdue.

**Une seule clé pour tous les liens.** Les liens d'un nœud emploient la même clé partagée et le même
`epoch_file`, chacun avec ses propres époques : aucun réglage ne donne une clé par lien. Tout nœud
qui détient la clé peut lire les trames des autres liens, et en fabriquer au nom d'un autre nœud. Il
peut donc aussi couper le lien d'un autre nœud : ne donner la clé qu'à des nœuds de confiance. Les
opérations, elles, restent signées.

Le nœud écrit ou efface le journal et, en `aead_psk`, `epoch_file`, chacun avec ses compagnons
`.new` et `.lock` ; ceux d'un journal qui est un lien symbolique sont aussi à côté de sa cible.
`check`, `reset-epoch` et `reset-journal` refusent qu'un de ces fichiers :

- soit un autre d'entre eux, ou un autre fichier désigné par la configuration (identité, clé
  partagée, droits, fichiers TAK, ou la configuration elle-même) ;
- soit un lien symbolique sans cible ;
- soit écrit avec une barre finale, ou dans un dossier introuvable ;
- ne se résolve pas, lui ou son dossier (chemin réel trop long pour le système, accès refusé).

Les chemins sont comparés une fois résolus (`..`, liens symboliques, et liens durs sous Unix
seulement). Deux fichiers seulement lus peuvent être le même. **Ne sont pas vus**, pour un fichier
pas encore créé, deux noms qui ne diffèrent que par la casse sur un système de fichiers qui
l'ignore, et un même dossier monté à deux endroits ; ni un lien créé après la lecture. Les autres
fichiers de la machine ne sont pas contrôlés : ne pas désigner un fichier d'un autre nœud.

Ne pas supprimer `<epoch_file>.lock` : un second programme prendrait un verrou sur un fichier neuf
pendant que le premier tient l'ancien. Ne laisser ni au groupe ni aux autres le droit d'écrire dans
le dossier du fichier d'époque (`chmod go-w`) : qui l'écrit peut remplacer l'époque par une plus
ancienne. `mx-node` ne le contrôle pas. Hors d'Unix, la durabilité du renommage du fichier n'est pas
assurée : après une coupure de courant, une époque déjà employée peut revenir.

**Passer d'`external` à `aead_psk`** alors que le journal existe, sans fichier d'époque : le
démarrage est refusé. Avec une clé partagée neuve sur tous les nœuds, faire `reset-epoch`
(ci-dessous).

**Dernière époque** (4 294 967 295) : le démarrage est refusé (« époques épuisées »). Changer de clé
partagée sur tous les nœuds qui la partagent, **puis** supprimer le fichier d'époque (et lui seul),
que `reset-epoch` tient pour sain et ne réécrit pas. Ensuite, si le journal existe, faire
`reset-epoch` ; sinon le démarrage crée le fichier.

**Reprise.** Changer de clé partagée sur tous les nœuds qui la partagent, puis :

```sh
mx-node reset-epoch a/node.toml --new-key
```

`--new-key` confirme que la clé est neuve ; **mx-node ne peut pas le vérifier**. Rien n'est recréé
sans cette commande, et un fichier sain n'est pas réécrit. Le journal n'est pas touché.

**Journal, fichier d'époque et clé : garder les trois sur le même volume.** Un conteneur recréé sans
volume perd le journal et l'époque ; s'il garde `link.key`, l'époque repart à 0 sous la même clé et
la confidentialité est perdue : dans ce cas, faire une clé neuve sur tous les nœuds qui la partagent
AVANT de relancer.

Ce que `mx-node` **ne détecte pas** :

- une sauvegarde ou un instantané de machine virtuelle restauré ;
- le journal et le fichier d'époque effacés ou déplacés ensemble ;
- un volume qui n'est pas monté, quand il porte le journal et le fichier d'époque ;
- un second `epoch_file` sous la même identité et la même clé ;
- un nœud copié sur une seconde machine (même identité, même clé) ;
- un lien dur vers le fichier d'époque : il garde l'ancienne version dès l'écriture suivante, et un
  second programme réglé sur lui prend son propre verrou et répète des époques.

Dans tous ces cas, changer de clé partagée.

Autres limites du mode à clé partagée :

- `mx-node` ne propose pas la rotation de la clé ;
- après un redémarrage du récepteur, une ancienne trame peut être acceptée une seconde fois ;
- les copies de la clé faites par `mx-node` ne sont pas effacées de la mémoire ;
- l'adresse source d'un datagramme n'est pas authentifiée ; le sceau, lui, l'est ;
- **une mauvaise clé ne donne aucune erreur** : rien n'arrive, et seules les lignes d'état le
  montrent (« sceau faux »).

## Limites du journal

- Il n'est pas purgé : les objets d'état, les opérations de la cellule `_mx` et les observations
  dont le nom est toujours neuf (seule la dernière de chaque nom est gardée) s'y accumulent, sur
  disque et en mémoire, sans quota (L-35 de `docs/LIMITES.md`). Un disque plein arrête le nœud ;
  surveiller la place libre et la mémoire.
- Un journal remplacé par une ancienne copie, ou amputé d'opérations, n'est pas détecté au
  démarrage (L-36) : une révocation peut être oubliée et des horodatages réutilisés. Protéger le
  support.

## Serveur TAK

**`tak.connection`** dit de quel serveur vient un objet. Il est inscrit dans chaque observation
reçue de ce serveur et voyage avec elle jusqu'aux autres nœuds. À la publication, un objet qui
porte l'identifiant du serveur visé n'y est pas renvoyé, par ce nœud comme par un autre. D'où la
règle : deux serveurs qui partagent un identifiant ne reçoivent pas les objets l'un de l'autre, et
un serveur désigné par deux identifiants peut recevoir ses propres objets en double. Il
n'authentifie rien, et mx ne détecte pas un mauvais réglage.

`Config::from_toml` lit la même configuration depuis un texte, avec le dossier d'où partent les
chemins relatifs. À la différence de `Config::from_file`, qu'emploient les commandes, elle ne compare
aucun fichier au fichier de configuration : un `epoch_file` qui le désigne n'est pas refusé, et
`reset_epoch` l'écraserait ; un fichier de configuration nommé comme le `.new` du journal ou de
l'époque est effacé à l'ouverture. La configuration désigne toujours les clés et les droits par des
fichiers : les secrets restent hors d'elle.

Sources TAK : section « Serveurs » de la documentation de `mx-adapter-cot`.
