# Skills Matt Pocock par agent

Les agents du projet n'ont pas l'outil Skill : ils **lisent** le `SKILL.md` indiqué (et les
fichiers qu'il cite dans son dossier) et le suivent. Les règles du dépôt priment sur une
skill en cas de conflit : CLAUDE.md, `docs/agents/issue-tracker.md`, `triage-labels.md`,
`domain.md` (une ADR est une entrée D-NNN de `docs/DECISIONS.md`), `rust.md`.

Racine des skills (la version peut changer ; prendre le dossier de version le plus récent) :
`~/.claude/plugins/cache/claude-plugins-official/mattpocock-skills/<version>/skills/`

| Agent | Skills à suivre |
|---|---|
| architecte | `engineering/domain-modeling` (glossaire, décisions) ; `productivity/grilling` (questions de `docs/questions/NN.md`) ; `engineering/improve-codebase-architecture` et `engineering/codebase-design` (revue toutes les 3 tranches) |
| planificateur | `engineering/to-spec` (PRD) ; `engineering/to-tickets` (issues verticales) ; `engineering/triage` (labels) ; `productivity/writing-for-agents` (issues lues par des agents) |
| dev-tdd | `engineering/tdd` (avec `tests.md` et `mocking.md`) ; `engineering/pr` (corps de PR) ; `engineering/diagnosing-bugs` si un test échoue sans cause évidente |
| relecteur | `engineering/code-review` : deux axes **Standards** et **Spec**, rapportés séparément, plus la base d'odeurs de Fowler, toujours en jugement. Sans sous-agents : les deux axes l'un après l'autre, sans les mélanger |
| simulation | `engineering/tdd` ; `engineering/diagnosing-bugs` (graine qui reproduit) |
| mesures | `engineering/research` pour les sources ; `engineering/diagnosing-bugs` pour une régression de performance |
| integrateur-hydris | `engineering/research` (vérification des hypothèses Q-2b) ; `engineering/tdd` ; `engineering/pr` |
