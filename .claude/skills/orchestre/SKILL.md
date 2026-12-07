---
name: orchestre
description: Conduit une PR de brouillon à prête. À charger quand une PR de dev-tdd attend sa relecture, ou avant `gh pr ready`.
---

`cargo run -p xtask -- status` fait foi : 4 lignes (branche, niveau, tampons, suite). Il remplace
tout autre contrôle d'état ; relance-le après chaque étape. D-099 donne le pourquoi.

Lis la ligne `suite` et exécute cette seule étape. Un seul skill est chargé à la fois.

| `suite` | Étape |
|---|---|
| `sh scripts/ci.sh` | La PR retourne à dev-tdd : la relecture vient après une CI verte. |
| `stamp-review …` | Lance `code-review` avec le relecteur du gabarit (ci-dessous). |
| `gh pr ready` | Lance `gh pr ready` sans argument, depuis le worktree de la PR. |

Verdict APPROUVÉ : pose le tampon, `cargo run -p xtask -- stamp-review --author <modèle de
l'auteur> --reviewer <modèle du relecteur> --tier <niveau de status>`, puis relis `status`.
Remarques bloquantes ou importantes : retour à dev-tdd, puis reprise à la CI.

Le gabarit de `relecteur :` choisit la paire d'agents ; en `med` et `high`, elle diffère de l'auteur.

| Gabarit | Paire de relecteurs |
|---|---|
| rapide (`low` seulement) | `relecteur-standards` et `relecteur-spec` (sonnet) |
| équilibré ≠ auteur, fort | `relecteur-standards-fort` et `relecteur-spec-fort` (opus) |

Auteur dev-tdd sur sonnet, en `med` comme en `high` : relecteurs forts, donc `--reviewer opus`.
