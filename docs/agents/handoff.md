# Passation de l'orchestrateur

Complète la skill `handoff` (`.claude/skills/handoff/`), copie du plugin que
`scripts/sync-skills.sh` réécrit : la consigne vit ici, jamais dans la skill (D-111). La
skill est la méthode générale ; ce fichier fixe ce que la passation de l'orchestrateur doit
contenir en plus.

## Workers Orca en cours

Une session qui reprend n'hérite pas du run Orca de l'ancienne : sans lui, elle ne peut pas
lire la boîte d'un worker (`orca orchestration inbox` exige un run lié), donc pas son
`worker_done`. La passation liste **chaque worker Orca en cours**, une ligne par worker, avec :

| Champ | Contenu |
| ----- | ------- |
| run | identifiant du run Orca qui a lancé le worker |
| tâche | l'issue ou la PR confiée (`#N`) et l'agent (`dev-tdd`, `simulation`, ...) |
| dispatch | identifiant du dispatch |
| worktree | chemin absolu du worktree imposé au worker |
| boîte | la commande pour relire sa boîte : `orca orchestration inbox` avec le run |

Écrire la commande complète, avec le run renseigné, pour que la nouvelle session la copie
telle quelle. Aucun worker en cours : le dire (« aucun worker Orca en cours »), ne pas omettre
la section.

Un worker terminé dont le `worker_done` n'a pas été lu reste « en cours » pour la passation.
