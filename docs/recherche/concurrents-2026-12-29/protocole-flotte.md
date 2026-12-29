# Essai flotte : mx, Zenoh, NATS et MQTT, trois participants dont un perdu

**Protocole figé le 2026-12-29, avant tout essai. Résultats à venir.** La question et les critères
ne changent plus une fois le premier passage fait.

## Questions

1. Quand un drone disparaît, ce qu'il avait confié à un autre arrive-t-il au poste, tous sont-ils
   d'accord, et peut-on écarter un participant compromis ?
2. Après 10 min de coupure, qui rend la trace du drone, sans retarder sa position courante ?

Précision : chez mx, « écarter » et « exclusion » portent sur ce que le participant écrit. La
révocation ne l'empêche pas de recevoir les données, et l'essai ne mesure pas sa lecture.

« Un outil existant suffit » est un résultat aussi valable qu'un autre.

## Montage

A (drone, perdu en route), C (drone relais), B (poste, tient la clé d'administration). Trois
conteneurs, un réseau chacun, un routeur au milieu ; A–B, A–C et B–C reliés.

| Instant | Événement (cas 1) |
|---|---|
| 0 à 60 s | tous reliés |
| 60 s | B coupé de A et C, paquets jetés sans prévenir |
| 180 s | A détruit (`docker kill`), disque compris, jamais relancé |
| 200 s, 220 s | C puis B écrivent l'information partagée |
| 360 s | B retrouve C |
| 540 s | fin, relevé de l'état de B et de C |

Charge identique : A, B et C publient chacun une position de 40 o à 10 Hz et une alerte de 40 o
toutes les 10 s, chaque alerte sous son propre nom.

## Cas

Au plus **3 passages par cas** ; 5 seulement si les trois divergent.

| Cas | Différence avec le cas 1 | mx | Zenoh | NATS | MQTT |
|---|---|---|---|---|---|
| 0. Témoin | ni coupure ni perte ; s'il échoue, l'outil s'arrête là | 1 | 1 | 1 | 1 |
| 1. Source perdue | – | 3 | 3 | 3 | 3 |
| 2. Relais redémarré | C tué à 300 s, relancé à 305 s, même disque | 3 | 3 | 3 | 3 |
| 3. Pertes | 10 % jetés au hasard, deux sens, tout le temps | 3 | 3 | – | – |
| 4a. Compromis | de 120 à 180 s, A écrit 20 fausses alertes et une fausse valeur partagée ; à 240 s, B exclut A ; C n'écrit la valeur partagée qu'à 420 s | 3 | 3 | lecture | lecture |
| 4b. Piège | comme 4a, mais C écrit à 200 s par-dessus la fausse valeur | 3 | 3 | – | – |
| 4c. Nettoyage à la main | comme 4a, plus : à 420 s, B efface tout ce qui porte le nom de A | – | 3 | – | – |
| 5. Trace | A coupé de B et C pendant 10 min puis revient ; 5 min d'observation | 3 | 3 | 3 | 3 |
| 5r. Trace, A redémarré | comme 5, A relancé au milieu de la coupure | 1 | 1 | 1 | 1 |

Ordre : 0, 1 et 5 d'abord, puis 2, 3 et 4. Tous les résultats sont donnés ; aucun p99 sur si peu.

Par lecture, sans passage (cas 4) : la suppression dans un flux NATS d'origine ne serait pas
recopiée par [`source` ou `mirror`](https://docs.nats.io/nats-concepts/jetstream/source_and_mirror)
(à confirmer : la page relue ne le dit pas explicitement) ; aucun retrait des messages déjà livrés
n'a été trouvé dans la documentation de Mosquitto (non vérifié).

## Mesures, à chaque passage

1. Alertes de A que C détenait à 180 s, et combien sont chez B à la fin ; de même pour C et B.
2. Délai entre 360 s et la dernière de ces alertes chez B, relevé par lecture de l'état chaque
   seconde.
3. À 540 s : B et C ont-ils les mêmes noms et valeurs (positions de B et C exclues) ?
4. Cas 4 : fausses valeurs encore lisibles ; alertes honnêtes de A d'avant 120 s encore là ; valeur
   partagée finale.
5. Octets passés par le routeur (total et de 360 à 540 s), octets écrits sur disque, temps de
   processeur. Médiane, pire cas, journaux gardés. Tout en temps réel, rien de simulé.
6. Cas 5 : positions rendues sur positions émises, délai pour tout avoir, âge de la position
   courante chez B chaque seconde, octets, taille du journal avant et après un tour d'anneau.

## Critères

| Critère | Réussi si |
|---|---|
| Relais | 100 % des alertes détenues par C à 180 s sont chez B, à chaque passage des cas 1 à 3 |
| Délai | la dernière arrive en 30 s au plus (cas 1 et 2), 60 s au plus (cas 3) |
| Accord | B et C identiques à la fin, à chaque passage des cas 1 à 3 |
| Exclusion | cas 4a et 4b : aucune fausse valeur chez B ni C, toutes les écritures honnêtes gardées |
| Trace (cas 5) | au moins 99 % des positions rendues ; position courante jamais retardée de plus de 5 s ; journal qui ne grandit plus après un tour d'anneau ; en 5r, 5 s de positions perdues au plus |
| Coût | octets comparés ; écart jugé réel au-delà de 20 % entre médianes |

## Ce qui donnerait tort à mx

- Zenoh tient relais, délai et accord : mx ne peut pas se distinguer sur la convergence ni le
  relais. Restent l'auteur signé et l'exclusion.
- Zenoh tient aussi l'exclusion, ou le nettoyage à la main (4c) suffit : pour cette flotte, mx
  n'apporte rien et Zenoh est le bon conseil.
- mx rate un critère que Zenoh tient, ou envoie nettement plus d'octets pour le même résultat.
- 4a échoue chez mx : l'argument de la révocation tombe.
- NATS ou MQTT tient les cas 1, 2 et 5 : « enregistrer et renvoyer » suffit à qui ne craint ni
  désaccord ni participant piraté.
- mx rate un des seuils de la trace : ne pas promettre la trace.

**Ce qui donnerait raison à mx** : en 4a, Zenoh garde ou propage les fausses valeurs et mx les
retire sans rien perdre d'honnête.

**Attendu, écrit d'avance (peut être faux)** : cas 1 à 3 tenus par les deux, Zenoh plus vite ; 4a
tenu par mx seul ; 4b raté par mx, défaut connu `#521` (L-32) ; 4c efface aussi les alertes
honnêtes de A ; NATS et MQTT rendent tout en 1 et 5 mais laissent B et C en désaccord ; en 5, mx
rend la trace mais écrit beaucoup plus sur disque.

## Ce que l'essai ne dira pas

Vraie radio, vrai drone, vidéo sur le lien, plus de trois participants, horloges fausses, coupure
de courant, intégration ROS 2, MOCHA. `docker kill` ne vide pas le cache du système. mx force
l'écriture sur disque à chaque opération, NATS toutes les 2 min par défaut, Mosquitto à intervalle
réglé, RocksDB non vérifié : le coût disque se compare avec cette réserve.

## Réglages prévus

**Zenoh 1.10.2** : image `eclipse/zenoh:1.10.2` et `zenoh-backend-rocksdb` de même version, un
`zenohd` en mode routeur par participant. Bloc identique sur les trois :

```json5
plugins: { storage_manager: {
  volumes: { rocksdb: {} },
  storages: { flotte: {
    key_expr: "flotte/**", strip_prefix: "flotte",
    volume: { id: "rocksdb", dir: "flotte", create_db: true },
    replication: { interval: 10, sub_intervals: 5, hot: 6, warm: 30, propagation_delay: 250 },
  } },
} }
```

Noms `flotte/<auteur>/position`, `flotte/<auteur>/alerte/<n>`, `flotte/partage`. Découverte coupée,
TCP avec TLS mutuel, un certificat par participant, contrôle d'accès dès le départ sans bloquer les
échanges entre stockages. Exclusion : chez B, règle qui refuse le certificat de A puis redémarrage
de `zenohd`, puis de même chez C à 370 s. 4c : `delete` de `flotte/A/**` depuis B.

**mx** : un seul commit pour toute la série (`8c782971` ou plus récent), noté ; ne pas attendre
`#521`. `mx-node` ne convient pas : un petit programme jetable sur la façade `matrix`, hors dépôt :
trois nœuds, `neighbor_over(voisin, LinkKind::Ip)`, journal `redb`, un lien UDP chiffré par voisin,
trames de 1 200 o ; positions en `obs` `Routine`, alertes en `obs` `Flash`, valeur partagée en
`state` ; exclusion par révocation de la clé de A à l'horizon de 120 s ; boucle toutes les 20 ms.

**NATS JetStream** : version notée, un serveur par participant, chacun son `domain`, reliés en
[nœuds feuilles](https://docs.nats.io/running-a-nats-service/configuration/leafnodes/jetstream_leafnodes)
(pas de grappe à trois, qui exige une majorité). C réunit A et C dans un flux que B recopie, ce qui
lui permet de relayer A ; B écarte les doublons.

**MQTT, Mosquitto** : un courtier par participant, ponts en QoS 1, MQTT 5, `cleansession false`
([documentation](https://mosquitto.org/man/mosquitto-conf-5.html)), `max_queued_messages` à 20 000,
persistance active avec `autosave_interval` à 1 s, `restart_timeout` à 5 s.

## Recette de la trace en segments : **pas encore essayée**

Sans toucher au moteur ni au format : la position courante reste une `obs` par drone. La trace part
en segments de 5 s, une `obs` par segment, sous un nom numéroté (par exemple
`/t/c/obs/trace/a-017`), positions en écarts, le tout dans une trame de 1 200 o. Anneau de 240
noms, soit 20 min : un nom réutilisé remplace l'ancien segment. Numéro de tour et heure de début
dans le contenu ; au redémarrage, A relit son dernier numéro dans le journal. À surveiller : plus de
64 noms neufs d'un coup (`INTEGRATION.md` §4), le coût d'écriture (`#544`), la trace qui passerait
devant la position courante. Zenoh reçoit les mêmes segments ; NATS et MQTT envoient chaque
position, leur usage normal.

## Loyauté

Programme et réglages figés avant le premier passage compté. Un passage n'est écarté que pour une
panne du banc prouvée, et il est gardé. Si Zenoh échoue à un critère, chercher d'abord une erreur de
réglage dans sa documentation, l'écrire, puis refaire. Même effort pour chaque outil. Un défaut du
programme jetable n'est pas un défaut de mx : témoin et test à trois nœuds en boucle locale d'abord.
