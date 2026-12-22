# Triage Labels

The skills speak in terms of five canonical triage roles. This file maps those roles to the actual label strings used in this repo's issue tracker.

| Label in mattpocock/skills | Label in our tracker | Meaning                                  |
| -------------------------- | -------------------- | ---------------------------------------- |
| `needs-triage`             | `needs-triage`       | Maintainer needs to evaluate this issue  |
| `needs-info`               | `needs-info`         | Waiting on reporter for more information |
| `ready-for-agent`          | `ready-for-agent`    | Fully specified, ready for an AFK agent  |
| `ready-for-human`          | `ready-for-human`    | Requires human implementation            |
| `wontfix`                  | `wontfix`            | Will not be actioned                     |

When a skill mentions a role (e.g. "apply the AFK-ready triage label"), use the corresponding label string from this table.

## Repo-specific labels and milestones

| Label / milestone | Meaning |
| ----------------- | ------- |
| `blocked` | The ticket has at least one open "blocked by" relation. Mirror of the native relation, which is the source of truth (`docs/agents/issue-tracker.md`). An agent never takes a ticket with an open blocker, whatever its labels. |
| `bug` | Defect, including a failing `mx-sim` seed (the seed goes in the body). |
| `enhancement` | New behaviour. |
| `area:mesh` | Domaine d'une issue : technique projet `mx` (protocole, crates, specs, tests/fuzz ciblés, mesures, outils de simu/démo comme `#144`). |
| `area:repo` | Domaine d'une issue : bonnes pratiques et hygiène du dépôt (CI, lints, qualité, `xtask` hors agents, discipline documentaire D-111). |
| `area:agents` | Domaine d'une issue : orchestration des agents (hooks `guard-hook`, skills, workflow de relecture, coordination multi-agents, D-099). |
| `risk:low` | Niveau de risque d'une PR : uniquement des fichiers sous `docs/`, hors `DECISIONS.md` et `ARCHITECTURE.md`. Soumise à la relecture croisée multi-modèles (D-178). |
| `risk:med` | Niveau de risque d'une PR : tout le reste (crates hors cœur, `xtask/`, `scripts/`, tests, `.claude/agents/`). Information : la règle « relecteur ≠ auteur » ne s'applique qu'avec `XTASK_GATE=1`. |
| `risk:high` | Niveau de risque d'une PR : crate du cœur, configuration (`Cargo.toml` racine, hooks, CI, `clippy.toml`, `deny.toml`), `DECISIONS.md`, `ARCHITECTURE.md`, ou plus de 400 lignes. Information : la règle « relecteur ≠ auteur » ne s'applique qu'avec `XTASK_GATE=1`. |
| Milestone `Tranche 1` … `Tranche 10` | One per slice of `docs/PLAN.md`. The PRD and all its tickets carry the same milestone. |

Toute issue (PRD parent ou ticket) porte au moins un label `area:*` : un seul par défaut, cumul
autorisé lorsqu'un ticket touche réellement deux domaines (par exemple `#37`, `#71`, `#147`,
`#165`). Les labels `area:*` complètent les jalons (`Tranche N` et `Outillage`) sans les
remplacer ; cette règle est documentaire (suivie par l'orchestrateur, `/to-tickets` et
`/triage`, sans blocage `guard-hook`).

Exactement un label `risk:*` par PR : `cargo run -p xtask -- status` donne le niveau, et
`guard-hook` ne refuse `gh pr create` sans ce label qu'avec `XTASK_GATE=1`. Les niveaux sont calculés par
`xtask`, jamais choisis à la main ; `set-tier` ne fait que les monter.

Edit the "Label in our tracker" column to match whatever vocabulary you actually use.
