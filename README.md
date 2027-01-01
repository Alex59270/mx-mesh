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
| [docs/LIMITES.md](docs/LIMITES.md) | Limites connues (`L-1` à `L-43`), veille et audit |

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
