# mx-console

Console d'observation : relit dans un navigateur l'exécution d'un scénario de `mx-sim`. Outil de
développement, hors du workspace et de la solution livrée
([D-136](../../docs/DECISIONS.md)).

## Lancer

```sh
cargo run --release --manifest-path tools/mx-console/Cargo.toml
```

Puis ouvrir l'adresse affichée (`http://127.0.0.1:8448/`). L'écoute est toujours sur
`127.0.0.1`.

| Option | Effet |
|---|---|
| `--port <n>` | port (8448 par défaut ; 0 : choisi par le système) |
| `--scenarios <dossier>` | dossier lu au démarrage (par défaut `crates/mx-sim/scenarios` du dépôt compilé) |
| `--exit-on-stdin-close` | s'arrête quand l'entrée standard se ferme, même pendant un calcul |

Routes : `/` (la page), `/scenarios` (liste JSON), `/trace?scenario=<nom>&graine=<n>` (trace
NDJSON, format décrit par la rustdoc de `mx_sim::scenario::trace`). Un seul calcul à la fois,
16 connexions au plus : au-delà, réponse 503.

## Lire la page

- L'adresse `/?scenario=<nom>&graine=<n>&t=<secondes>&periode=accord&theme=<clair|sombre>` ouvre
  directement un instant et se partage. `periode` et `theme` sont facultatifs.
- « Période » : toute la durée (défaut), ou jusqu'à l'accord, qui s'arrête un peu après
  `reunion_ms + t_converge_ms` et refait les intervalles de trafic sur cette période. Sans accord
  des nœuds, le choix est désactivé.
- Carte : un lien coupé est en tirets et porte « coupé » ; les valeurs de trafic sont celles de
  l'intervalle écrit au-dessus, comme dans le tableau.
- Courbes : opérations manquantes par nœud, puis octets acceptés par lien et par sens, avec les
  trames perdues (✕) et refusées (▲). Les bandes grises sont les coupures : toutes sur le
  graphique du retard, celles de son seul lien sur un graphique de trafic. Une bande trop étroite
  pour nommer son lien n'a pas d'étiquette : survoler la donne. Cliquer place le curseur ;
  survoler donne les valeurs.

## Sur un hôte distant

```sh
sh scripts/console.sh [branche]   # `main` par défaut
```

Depuis Git Bash ou un shell Linux : compile la branche **poussée** sur l'hôte SSH, lance la console
sur son `127.0.0.1`, ouvre un tunnel et la page. Ctrl-C arrête tout. Si le réseau coupe, l'hôte
s'arrête seul après 30 s sans signe de vie, et le script local le dit.

L'hôte doit avoir Linux, `git`, `cargo` (dans le `PATH` ou `~/.cargo/bin`) et `flock`. Le script
n'y écrit que dans `~/mx-console-copie`, clonée au premier lancement, et dans les caches de
`cargo`. S'il y trouve des fichiers ou des commits locaux, il s'arrête sans rien écraser. Une
seule console à la fois par copie.

| Variable | Effet |
|---|---|
| `MX_CONSOLE_HOST` | alias ou nom SSH de l'hôte (`dell` par défaut) |
| `MX_CONSOLE_PORT` | port local (8448 par défaut) ; le port distant est choisi par l'hôte |
| `MX_CONSOLE_DELAI` | secondes sans signe de vie avant l'arrêt (30) |
| `MX_CONSOLE_ATTENTE` | secondes d'attente de la première réponse par le tunnel (30) |
| `MX_CONSOLE_SANS_PAGE` | `1` : affiche l'adresse sans ouvrir le navigateur |

Le script ouvre deux connexions SSH : avec une authentification par mot de passe, il est demandé
deux fois.

## Tester

```sh
cargo test --manifest-path tools/mx-console/Cargo.toml
```

Les tests de la page lancent un Chrome ou un Edge sans fenêtre déjà installé.
`MX_NAVIGATEUR=<chemin>` en choisit un autre ; `MX_SANS_NAVIGATEUR=1` les écarte (ils passent
alors sans rien vérifier).
