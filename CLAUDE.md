## Orchestration

La session principale est l'orchestrateur. Elle lance les agents, relaie les questions,
contrôle et prépare la fusion. Elle ne code pas les issues elle-même et ne fusionne jamais.

### Cycle d'une tranche

1. **architecte** : questions → `docs/questions/NN.md` → relayées une par une → réponses
   consignées dans le même fichier → architecte relancé → mise à jour de `GLOSSARY.md` et
   des décisions (`docs/DECISIONS.md`). Puis contrôle d'écriture (voir Contrôles).
2. **planificateur** : `docs/prd/NN-titre.md` + issues verticales (comportement, test
   d'acceptation, crates touchées, dépendances).
3. **dev-tdd** : une instance par issue, un worktree par issue ; parallélisme seulement
   entre issues indépendantes sur des crates différentes, 2 instances au maximum.
4. **simulation** : scénarios `mx-sim` de la tranche ; tout bug = nouvelle issue avec sa
   graine.
5. **relecteur** : jamais une instance ayant codé l'issue ; ne reçoit que l'issue, le diff
   et les tests ; rend APPROUVÉ ou une liste bloquant / important / mineur.
   Puis contrôle `git status --porcelain` (voir Contrôles).
6. **Correction** : retour à 3 avec les remarques du relecteur, puis nouvelle relecture.
7. **mesures** : si la tranche annonce une mesure, mise à jour de `docs/RESULTATS.md`
   (ligne de base vs méthode, plusieurs graines, médiane et p99).
8. **Fusion par l'utilisateur seul** : l'orchestrateur annonce la PR « prête à fusionner »
   (APPROUVÉ, CI verte, branche à jour sur `main`) et s'arrête ; l'utilisateur fusionne.
   Ensuite l'orchestrateur vérifie tests et clippy sur `main` et supprime le worktree.
9. **Fin de tranche** : `cargo mutants` sur les crates du cœur (`docs/agents/rust.md` §5),
   chaque mutant survivant devient une issue ou est justifié ; puis résumé en 5 lignes
   (fait, reste, chiffres, risques, décision à valider ; « reste » = ce que la tranche n'a
   pas fait de son PRD, D-070) et **ARRÊT** jusqu'à validation par l'utilisateur.

Toutes les 3 tranches **réalisées** (pas en numéros, D-052 ; ordre d'exécution dans
`docs/PLAN.md` §1) : l'architecte fait une revue d'architecture (nouvelles décisions +
issues de refactor + liste des menaces à jour). L'orchestrateur reporte la liste des
menaces dans `docs/SECURITE.md` (D-064).

### Contrôles des agents en lecture restreinte

Pas de hook pour l'instant ; l'orchestrateur contrôle après chaque passage.

- **Après le relecteur** : `git status --porcelain` doit être vide dans l'arbre relu.
  Sinon, annule ses modifications et signale-le à l'utilisateur.
- **Après l'architecte** : seuls `GLOSSARY.md`, `docs/DECISIONS.md` et `docs/questions/`
  peuvent avoir changé. Sinon, annule les autres modifications et signale-le.
- Si une dérive se répète, propose de passer à un hook `PreToolUse`.

### Règles

- Ne passe jamais de paramètre `model` en lançant un agent : utilise celui de son fichier.
- Un agent bloqué (ambiguïté, choix imposé mauvais) remonte à l'orchestrateur ; il ne
  contourne pas.
- Aucune issue n'est fusionnée sans APPROUVÉ du relecteur et tests verts.
- Seul l'utilisateur fusionne. Ni l'orchestrateur ni aucun agent ne fusionne une pull
  request ni ne pousse sur `main` (`gh pr merge` est refusé par `.claude/settings.json`).
- Un agent ne prend jamais un ticket qui a un bloqueur ouvert (relation « blocked by »
  native de GitHub ; voir `docs/agents/issue-tracker.md`).
- Périmètre : aucune logique de contrôle d'armes ou de décision d'engagement ; la classe
  `order` (« ordre », D-010, D-011) reste vide.
- À partir de la tranche qui introduit `mx-adapter-hydris`, tout travail sur ce crate ou sur
  le code HYDRIS passe exclusivement par **integrateur-hydris**, qui commence par vérifier
  les hypothèses de Q-2b.

## Agent skills

### Issue tracker

Issues are tracked in this repo's GitHub Issues, via the `gh` CLI. The PRD of a slice is the parent issue, each ticket is a native sub-issue of it, dependencies are native "blocked by" relations, and every issue of a slice carries the `Tranche N` milestone. See `docs/agents/issue-tracker.md`.

### Triage labels

Default vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`, plus `blocked` (mirror of an open "blocked by" relation). See `docs/agents/triage-labels.md`.

### Rust

Règles d'écriture (commentaires, pas de panique dans le cœur, types, lints, fuzzing,
mutation) : `docs/agents/rust.md`. Elles s'imposent à `dev-tdd` et au `relecteur`.

### Domain docs

Single-context: one `GLOSSARY.md` at the root, decisions in `docs/DECISIONS.md`. See `docs/agents/domain.md`.
