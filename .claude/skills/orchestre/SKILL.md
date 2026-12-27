---
name: orchestre
description: Conseille l'orchestrateur sur l'étape suivante d'une PR en cours de relecture. À charger quand une PR de dev-tdd attend sa relecture.
---

`cargo run -p xtask -- status` donne la prochaine étape : 4 lignes (branche, niveau, tampons,
suite). Relance-le après chaque étape. Un seul skill est chargé à la fois.

| `suite` | Étape |
|---|---|
| `sh scripts/ci.sh` | La PR retourne à dev-tdd : la relecture vient après une CI verte, `mutants` compris (`sh scripts/attendre-ci.sh <PR> <sha>`). |
| `stamp-review …` | Lance `code-review` avec `relecteur-standards` et `relecteur-spec`, selon D-233 : modèle au moins aussi fort que l'auteur, essai ciblé si le sujet est important. |
| `gh pr ready` | Fin de relecture : annonce la PR prête à fusionner. |

Remarques bloquantes ou importantes : retour à dev-tdd, puis reprise à la CI.

`stamp-review` et la porte brouillon / prêt sont optionnels : `XTASK_GATE=1`, dans
l'environnement du hook, les active (D-100). Sans elle, `gh pr create` et `gh pr ready` passent.
Tampon après APPROUVÉ : `cargo run -p xtask -- stamp-review --author <modèle de l'auteur>
--reviewer <modèle du relecteur> --tier <niveau de status>`.

Sur demande de l'utilisateur, une PR med ou high peut aussi être relue par un worker Orca
Gemini (skill orchestration) à partir de `cargo run -p xtask -- review-pack` ; l'orchestrateur
pose alors `stamp-review --reviewer gemini-<modèle>`.
