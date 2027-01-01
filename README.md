# mx : synchronisation et confiance pour réseaux maillés dégradés

Prototype de recherche ouvert au déploiement (Apache 2.0) sur la robustesse des réseaux maillés :
synchroniser des données signées entre nœuds mobiles sur des liens dégradés, pour des
communications civiles (sécurité civile et secours hors couverture, robotique d'inspection longue
endurance, maritime et capteurs isolés ; D-124, D-136). Journal d'opérations signé en DAG, CRDT,
priorités `Flash` > `Immediate` > `Routine`, réconciliation après partition. Cœur sans
entrées-sorties, indépendant du transport (UDP, Zenoh, radio), de l'application hôte (CoT/TAK,
HYDRIS) et du stockage.

Périmètre d'usage : [ARCHITECTURE.md §1](docs/ARCHITECTURE.md#1-objet-et-périmètre) (la classe
`order` est réservée et rejetée).

**Nouveau sur le projet ? Commencez par [UNDERSTANDING.md](UNDERSTANDING.md)** (en anglais) : le sujet, les
technologies et un parcours de lecture.

## Essayer en 5 minutes

Deux nœuds sur une seule machine, dans deux terminaux, qui s'échangent chacun une observation toutes
les 2 s. **Cet exemple n'a ni chiffrement ni droits d'écriture** : les trames sont lisibles sur le
fil, les clés sont écrites dans le code source, et les deux nœuds qu'elles enrôlent peuvent écrire
sous tous les noms (`AllowAll`). Rien n'est gardé sur disque. Pour un vrai nœud, voir
[`mx-node`](crates/mx-node/README.md).

Prérequis (essayé sous Linux seulement) : `git`, un éditeur de liens C (`build-essential` sous
Debian ou Ubuntu) et [`rustup`](https://rustup.rs), qui installe la version de Rust fixée par
`rust-toolchain.toml`. Les ports UDP 47001 et 47002 de la boucle locale doivent être libres.

Premier terminal :

```sh
git clone https://github.com/Alex59270/mx-mesh
cd mx-mesh
cargo run -p mx-transport-udp --example deux_noeuds -- a
```

Second terminal, dans le même dossier `mx-mesh` :

```sh
cargo run -p mx-transport-udp --example deux_noeuds -- b
```

Chaque terminal compile au besoin, puis affiche une ligne d'accueil et, toutes les 2 s, la valeur
reçue de l'autre. Lancez `b` moins de 30 s après la ligne d'accueil de `a` : au-delà, le premier
terminal peut rester muet jusqu'à 9 s après le départ de `b`, puis commencer à `b 4`, par exemple.
Premier terminal, extrait d'un démarrage rapproché :

```text
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 23.88s
     Running `target/debug/examples/deux_noeuds a`
nœud a sur 127.0.0.1:47001, voisin 127.0.0.1:47002 ; Ctrl+C pour arrêter
publié /t1/c42/obs/track/b = b 1
publié /t1/c42/obs/track/b = b 2
```

Second terminal :

```text
nœud b sur 127.0.0.1:47002, voisin 127.0.0.1:47001 ; Ctrl+C pour arrêter
publié /t1/c42/obs/track/a = a 1
publié /t1/c42/obs/track/a = a 2
```

Mesuré le 2027-01-01 (Linux x86_64, 8 cœurs, déjà chargés par d'autres compilations), Rust déjà
installé et cache de Cargo vide : 4 s pour le clone, 24 s du premier `cargo run` à la ligne
d'accueil, dépendances téléchargées et compilées comprises, et la première valeur reçue 30 s après
le début du clone. L'installation de Rust n'est pas comprise.

### Couper un nœud, le relancer

1. Dans le second terminal, Ctrl+C : le premier n'affiche plus rien, et continue d'écrire.
2. Relancez `b` avec la même commande. Il affiche en quelques secondes la valeur courante de `a`,
   avec le rang qu'elle a atteint pendant la coupure (`a 9`, par exemple) ; les valeurs
   intermédiaires d'une observation ne sont pas rejouées.
3. Le premier terminal peut rester jusqu'à 9 s environ sans afficher de nouveau `b` : les
   écritures de `b` ne partent pas pendant ce temps. Son compteur repart de zéro, faute de disque,
   et l'affichage reprend donc à `b 4` ou autour.
4. Coupez puis relancez `a` : il affiche la valeur courante de `b`.

Pour deux machines, et pour ce que fait le lien, voir
[`mx-transport-udp`](crates/mx-transport-udp/README.md). Pour intégrer mx à un système, voir le
[guide d'intégration](docs/INTEGRATION.md).

## Documentation

| Document | Contenu |
|---|---|
| [docs/CHOISIR-MX.md](docs/CHOISIR-MX.md) | Pour décider vite : ce que mx fait ou non, et quand prendre autre chose |
| [docs/QUESTIONS.md](docs/QUESTIONS.md) | Questions qu'un utilisateur peut poser, réponses courtes |
| [docs/FORMAT.md](docs/FORMAT.md) | Spécification normative du format sur le fil v1 (octet par octet) |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Architecture hexagonale, modèle de données, ports et flux |
| [docs/INTEGRATION.md](docs/INTEGRATION.md) | Guide d'intégration, configuration et prérequis de déploiement |
| [docs/DECISIONS.md](docs/DECISIONS.md) | Journal des décisions d'architecture (`D-NNN`) |
| [docs/PLAN.md](docs/PLAN.md) | Découpage par tranches, choix de crates et suivi des risques |
| [GLOSSARY.md](GLOSSARY.md) | Vocabulaire exact du projet |
| [docs/RESULTATS.md](docs/RESULTATS.md) | Mesures rejouables (surcoût, classe 0, rattrapage, scénarios simulés) |
| [docs/SECURITE.md](docs/SECURITE.md) | Menaces, hypothèses de confiance et prérequis |
| [SECURITY.md](SECURITY.md) | Signaler une faille, en privé |
| [docs/LIMITES.md](docs/LIMITES.md) | Limites connues (`L-1` à `L-44`), veille et audit |

## Crates implémentés

- [`mx-core`](crates/mx-core/README.md) : types du domaine, validation, HLC, encodage CBOR canonique, formes compressées et trait `Resolver`.
- [`mx-ports`](crates/mx-ports/README.md) : traits de l'architecture hexagonale (contrat figé).
- [`mx-crypto`](crates/mx-crypto/README.md) : SHA-256, signature Ed25519 et vérification stricte, arbre de Merkle, formes compressées et `NameDictionary`.
- [`mx-registry`](crates/mx-registry/README.md) : registre de clés par théâtre (enrôlements, révocations, horizon et empreintes).
- `mx-sched` : ordonnanceur à priorité stricte, réserve `Routine` et trames composites.
- `mx-custody` : garde des écritures `state` par des gardiens, accusés signés et réémission.
- `mx-sync` : réconciliation par plages après une coupure.
- `mx-metrics` : compteurs du nœud.
- `matrix` : façade d'assemblage d'un nœud (partielle : boucle pilotée par l'hôte, transport fourni par lui).
- `mx-dag` : journal d'opérations (insertion causale par entité, têtes, parents manquants).
- `mx-crdt` : fusion convergente (dernière valeur pour `obs`, CRDT pour `state`).
- `mx-engine` : moteur du nœud sans entrées-sorties, machine à états événements vers actions.
- `mx-store-mem` : implémentation en mémoire du port `Store`, pour les tests et la simulation.
- `mx-store-redb` : implémentation persistante du port `Store` sur `redb`.
- [`mx-transport-udp`](crates/mx-transport-udp/README.md) : port `Transport` sur UDP, une socket par lien ; il ne chiffre pas.
- [`mx-transport-zenoh`](crates/mx-transport-zenoh/README.md) : port `Transport` sur Zenoh en UDP, TCP ou QUIC, une session par lien.
- [`mx-crypto-link`](crates/mx-crypto-link/README.md) : chiffrement de lien à clé partagée, ou protection déclarée assurée ailleurs ; aucun mode actif par défaut ; `noise` (`NoiseLink`) est livré, sans essai sur radio ni sur petite carte.
- `mx-adapter-cot` : adaptateur Cursor-on-Target, client TLS d'un serveur TAK.
- [`mx-node`](crates/mx-node/README.md) : programme d'un nœud relié à un serveur TAK ou, en mode texte, à un programme.
- `mx-transport-sim` : liaison simulée à sens unique, latence et perte paramétrables.
- `mx-sim` : simulation déterministe à temps virtuel et graine unique (hors cœur).
- [`xtask`](xtask/README.md) : outil de développement (règle de dépendance, lints du cœur, hygiène).

`mx-adapter-hydris` et `mx-fec` sont encore des squelettes ([carte des crates](docs/course/README.md#crate-map)).
Hors workspace : [`tools/mx-console`](tools/mx-console/README.md), console qui relit un scénario simulé
dans un navigateur.

[Démonstration](demo/README.md) : cinq nœuds en chaîne sous Docker Compose, lancés et vérifiés par un script.

## CI locale

CI locale (formatage, clippy, tests, documentation), la même que sur GitHub :

```sh
sh scripts/ci.sh                  # ou, sous Windows : powershell -File scripts/ci.ps1
sh scripts/ci-zenoh.sh            # mx-transport-zenoh, exclu de la commande ci-dessus
```
