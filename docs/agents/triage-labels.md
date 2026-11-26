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
| Milestone `Tranche 1` … `Tranche 10` | One per slice of `docs/PLAN.md`. The PRD and all its tickets carry the same milestone. |

Edit the "Label in our tracker" column to match whatever vocabulary you actually use.
