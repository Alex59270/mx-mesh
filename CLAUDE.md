## Orchestration

La session principale est l'orchestrateur. Elle suit la méthode de Matt Pocock (plugin
`mattpocock-skills`) : elle lance les skills et les agents, contrôle et prépare la fusion.
Elle ne code pas les issues elle-même et ne fusionne jamais. Les règles du dépôt
(ce fichier et `docs/agents/*.md`) priment sur une skill en cas de conflit.

### Cycle d'une tranche

1. **Cadrage, en session, avec l'utilisateur** : `/grill-with-docs` sur la tranche de
   `docs/PLAN.md` (dialogue ; `domain-modeling` met à jour `GLOSSARY.md` et ajoute les
   décisions D-NNN à `docs/DECISIONS.md`, voir `docs/agents/domain.md`). Tout agent peut
   lancer ces skills, mais les décisions sont à l'utilisateur : chaque question lui est
   posée en réponses cliquables (`AskUserQuestion`, réponse recommandée en premier), et
   aucun agent ne tranche un cadrage seul. Un sous-agent, qui n'a pas `AskUserQuestion`,
   s'arrête et remonte ses questions à l'orchestrateur, qui les pose.
2. **Spec et tickets, en session** : `/to-spec` (le PRD est l'issue parente) puis
   `/to-tickets` (sous-issues verticales, relations « blocked by », jalon `Tranche N`),
   selon `docs/agents/issue-tracker.md` et `docs/agents/triage-labels.md`.
3. **dev-tdd** : une instance par issue, un worktree par issue. Les issues liées par
   « blocked by » forment une **chaîne** sur une branche d'intégration `chaine/<n°>` (D-186) :
   une PR par issue vers cette branche, CI verte, sans relecture individuelle. L'orchestrateur
   annonce la chaîne une seule fois ; une fois validée, les issues s'enchaînent. Parallélisme
   seulement entre issues indépendantes : sur des crates différentes, ou sur un même crate
   uniquement si elles touchent des modules distincts **et** qu'aucune ne modifie un constructeur,
   une signature ou un défaut partagé (la seconde PR est rebasée et revérifiée en CI après la
   fusion de la première, D-178). Au maximum 3 instances sur la machine de calcul et 2 sur le
   poste de travail, et une seule vérification lourde (ci.sh complet, mutation, mesure) à la fois
   sur chaque machine (D-257).
4. **simulation** : scénarios `mx-sim` de la tranche ; tout bug = nouvelle issue avec sa
   graine.
5. **Relecture** : l'orchestrateur, qui n'a pas codé la chaîne, lance la skill `code-review`
   sur la branche d'intégration, point fixe `origin/main`, avec un modèle distinct de l'auteur
   (D-178). Aucun relecteur n'est lancé, delta compris, avant que
   `sh scripts/attendre-ci.sh <PR> <sha>` sorte à 0, `mutants` compris : une tête rouge retourne à
   dev-tdd sans relecture. Un seul relecteur couvre Standards (`docs/agents/rust.md`, CLAUDE.md, D-NNN,
   GLOSSARY) et Spec (les issues de la chaîne) ; les deux sous-agents `relecteur-standards` et
   `relecteur-spec`, de contexte neuf et rapportés séparément, restent pour une chaîne sensible
   (format, crypto, D-NNN, règles). Tout relecteur lance lui-même `check-hygiene` et `check-docs`
   sur la tête relue, delta compris : l'orchestrateur le demande dans son prompt. Ce prompt,
   avec ou sans fiche, donne aussi à lire `docs/agents/relecture.md` : force du modèle, essai ciblé,
   preuve, suivi (D-233). L'axe Spec vérifie le tableau Tests de chaque PR de la chaîne
   (`.github/pull_request_template.md`) : un critère sans ligne, sans test réel ou dont
   le rouge n'est ni prouvé ni justifié est bloquant. Verdict : APPROUVÉ (aucun bloquant ni
   important), ou les remarques classées bloquant / important / mineur ; les mineurs sont notés
   dans la PR, sans nouveau tour. Le verdict est posté sur la PR vers `main` avec le SHA relu :
   « code-review : APPROUVÉ @<sha> » suivi de « vérifié : N critères, N tests » et de la
   ligne « relecture : … » (D-233), le détail seulement s'il y a des remarques
   (D-109, D-186) ; pas de fusion sans lui. Puis contrôle `git -C <arbre relu> status --porcelain` (voir Contrôles).
6. **Correction** : retour à 3 avec les remarques bloquantes et importantes, puis nouvelle
   relecture du seul delta (point fixe : le dernier commit relu).
7. **mesures** : si la tranche annonce une mesure, mise à jour de `docs/RESULTATS.md`
   (ligne de base vs méthode, plusieurs graines, médiane et p99).
8. **Fusion par l'utilisateur seul** : l'orchestrateur annonce la PR de la chaîne « prête à
   fusionner » (APPROUVÉ, CI verte, branche à jour sur `main`) et s'arrête ; l'utilisateur fusionne.
   Ensuite l'orchestrateur vérifie tests et clippy sur `main`, archive les résultats du worktree
   (`sh scripts/archiver-worktree.sh <worktree> <dossier hors du worktree>`) et le supprime. Pour attendre une CI :
   `sh scripts/attendre-ci.sh <PR> [sha]`.
9. **Fin de tranche** : `cargo mutants` complet sur les crates du cœur (`sh scripts/mutants-full.sh`,
   `docs/agents/rust.md` §5 ; chaque PR a déjà passé `cargo mutants --in-diff` en CI), chaque mutant survivant
   devient une issue ou est justifié ; `/retro` ; mise à jour de la vulgarisation par
   l'orchestrateur (`UNDERSTANDING.md` : état des tranches et idées clés ; `docs/course/` :
   carte des crates et chapitre de chaque technologie livrée ; jamais dans le code, voir
   `docs/agents/rust.md` §1) ; puis résumé en
   5 lignes (fait, reste, chiffres, risques, décision à valider ; « reste » = ce que la
   tranche n'a pas fait de son PRD, D-070) et **ARRÊT** jusqu'à validation par
   l'utilisateur.

Toutes les 3 tranches **réalisées** (pas en numéros, D-052 ; ordre d'exécution dans
`docs/PLAN.md` §1) : `/improve-codebase-architecture` (nouvelles décisions + issues de
refactor) et liste des menaces à jour, reportée dans `docs/SECURITE.md` (D-064).

`docs/LIMITES.md` recense les limites connues (L-1 à L-41), la veille et l'audit : à lire au
cadrage de chaque tranche, et à tenir à jour quand une limite est décidée ou écartée.

`docs/recherche/reflexion-post-t3.md` rassemble la réflexion stratégique et technique de fin de
tranche 3 (proposition de valeur, urgences code T3, paliers de trames, architecture T4/T5,
classes matérielles, concurrence et séquencement) : **à lire et à re-challenger avec
l'utilisateur** lors de la revue d'architecture post-T3 (`/improve-codebase-architecture`) et
des cadrages `/grill-with-docs` des tranches 4, 5, 6 et suivantes (il ne décide rien seul ;
chaque point retenu devient une décision `D-NNN` dans `docs/DECISIONS.md`).

`docs/recherche/etude-faisabilite-t4/README.md` (2026-12-15) évalue les propositions P01 à P20
d'une synthèse externe et liste les constats de code et les arbitrages pour T4, T5, T6 et T8 :
**à lire avec le précédent** aux mêmes cadrages ; il ne décide rien non plus.

`docs/recherche/audit-bottlenecks-2026-12-26/README.md` (2026-12-26) regroupe l'audit complet des
bottlenecks restants (post-T6a, débat multi-modèles) en quatre fiches ciblées par tranche
(`t6b-sync-garde-sim.md`, `t7a-store-redb-purge.md`, `t8-transports-crypto-link.md`,
`t9a-gel-format-v1-et-t11.md`) : **lire la fiche de la tranche** avant chaque cadrage
`/grill-with-docs` (T6b, T7a, T9a / pré-gel `format-v1.0` et T11) et à l'implémentation/relecture
de T8 (cadrage acté dans D-196 à D-199) ; il ne décide rien seul.

`docs/questions/` est l'archive des cadrages faits avant l'adoption de `/grill-with-docs` ;
il n'est plus alimenté.

### Contrôles

Les interdictions irréversibles (`gh pr merge`, `gh api .../merge`, `git push` vers `main`,
écriture sous `docs/adr/`) sont bloquées mécaniquement par `xtask guard-hook` (D-099),
branché en `PreToolUse` côté Claude Code (Bash, PowerShell, Write, Edit :
`.claude/settings.json`, qui garde aussi `permissions.deny`) et côté Gemini/Antigravity
(`.agents/hooks.json`). Les agents non-Claude lisent `AGENTS.md`, qui reprend ce fichier.
Porte brouillon / prêt de `gh pr create` et `gh pr ready` : optionnelle, `XTASK_GATE=1` (D-100).
L'orchestrateur contrôle en outre après chaque passage :

- **Après la relecture** : `git -C <arbre relu> status --porcelain` doit être vide ;
  l'orchestrateur donne l'arbre relu dans le prompt de chaque relecteur, qui refuse de conclure
  sans lui (D-111 : texte des fiches `.claude/agents/relecteur-*.md`, vérifié par `check-docs`).
  Sinon, annule les modifications et signale-le à l'utilisateur.
- **Agents à skills préchargées** (`skills:` de leur fichier) : un agent qui signale une
  skill absente est arrêté, et la configuration corrigée avant de relancer.
- Si une autre dérive se répète, propose d'étendre le hook `PreToolUse`.

### Règles

- Ne passe jamais de paramètre `model` en lançant un agent : utilise celui de son fichier.
  Deux exceptions : le relecteur, dans les cas de `docs/agents/relecture.md` (D-233), et
  `dev-tdd` pendant l'essai de D-237, sur les seuls tickets tirés au sort pour Opus.
- **Relecture croisée multi-modèles permanente (D-178, amendée par D-186)** : la relecture de
  chaque chaîne est faite par un fournisseur ou modèle distinct de celui qui a écrit la PR ;
  les deux axes indépendants de `code-review` (`relecteur-standards` et `relecteur-spec`) ne
  sont exigés que pour une chaîne sensible, un seul relecteur suffit sinon (D-109 et D-122
  restent intacts). Le relecteur est **au moins aussi fort** que l'auteur, et tout bloquant ou
  important porte une preuve (D-233). Ne change pas ce choix
  sans l'accord de l'utilisateur.
- Un agent bloqué (ambiguïté, choix imposé mauvais) remonte à l'orchestrateur ; il ne
  contourne pas.
- Aucune issue n'est fusionnée sans APPROUVÉ de la relecture `code-review` et tests verts.
- Seul l'utilisateur fusionne. Ni l'orchestrateur ni aucun agent ne fusionne une pull
  request ni ne pousse sur `main` (`gh pr merge` est refusé par `.claude/settings.json`).
- Un agent ne prend jamais un ticket qui a un bloqueur ouvert (relation « blocked by »
  native de GitHub ; voir `docs/agents/issue-tracker.md`).
- Périmètre d'usage : `docs/ARCHITECTURE.md` §1 (D-124) ; la classe `order` (« ordre »,
  D-010, D-011) reste vide et rejetée.
- À partir de la tranche qui introduit `mx-adapter-hydris`, tout travail sur ce crate ou sur
  le code HYDRIS passe exclusivement par **integrateur-hydris**, qui commence par vérifier
  les hypothèses de Q-2b.

## Agent skills

### Issue tracker

Issues are tracked in this repo's GitHub Issues, via the `gh` CLI. The PRD of a slice is the parent issue, each ticket is a native sub-issue of it, dependencies are native "blocked by" relations, and every issue of a slice carries the `Tranche N` milestone. See `docs/agents/issue-tracker.md`.

### Triage labels

Default vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`, plus `blocked` (mirror of an open "blocked by" relation) and domain labels `area:mesh`, `area:repo`, `area:agents` (at least one per issue, complementary to milestones). See `docs/agents/triage-labels.md`.

### Rust

Règles d'écriture (commentaires, pas de panique dans le cœur, types, lints, fuzzing,
mutation) : `docs/agents/rust.md`. Elles s'imposent à `dev-tdd` et à l'axe Standards de
`code-review`.

### Handoff

Passation de l'orchestrateur (skill `handoff`) : elle liste, pour chaque worker Orca en cours,
son run, sa tâche, son dispatch, son worktree et la commande pour relire sa boîte. Voir
`docs/agents/handoff.md`.

### Domain docs

Single-context: one `GLOSSARY.md` at the root, decisions in `docs/DECISIONS.md`. See `docs/agents/domain.md`.

### Skills par rôle

- Cadrage et pilotage : `grill-with-docs`, `to-spec`, `to-tickets`, `triage`,
  `improve-codebase-architecture`, `retro`, `handoff`. Le plugin les réserve au lancement
  manuel. Leur copie dans `.claude/skills/` (`scripts/sync-skills.sh`, à relancer après une
  mise à jour du plugin) les ouvre à tout agent. Les décisions restent à l'utilisateur, en
  questions cliquables.
- Orchestrateur : `code-review` (relecture), `orchestre` (conseil d'étape, D-100),
  `domain-modeling` et `grilling` au besoin.
- Agents, par le champ `skills:` de leur fichier : `dev-tdd` (tdd, pr, diagnosing-bugs),
  `simulation` (tdd, diagnosing-bugs), `mesures` (diagnosing-bugs), `integrateur-hydris`
  (research, tdd, pr).
