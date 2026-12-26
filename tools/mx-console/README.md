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

## Tester

```sh
cargo test --manifest-path tools/mx-console/Cargo.toml
```

Les tests de la page lancent un Chrome ou un Edge sans fenêtre déjà installé.
`MX_NAVIGATEUR=<chemin>` en choisit un autre ; `MX_SANS_NAVIGATEUR=1` les écarte (ils passent
alors sans rien vérifier).
