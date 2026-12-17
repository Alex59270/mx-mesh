# Issue tracker: GitHub

Issues and specs for this repo live as GitHub issues in `Alex59270/mx-mesh`. Use the `gh`
CLI (2.103+) for all operations. Infer the repo from `git remote -v`; `gh` does this
automatically when run inside a clone.

## Structure : PRD, tickets, dépendances

These four rules are mandatory. They override any skill default.

1. **The PRD is the parent issue.** A slice (« tranche ») gets one PRD issue: problem,
   expected behaviour, out of scope, measurable acceptance criteria, measurement to
   produce. It carries the `Tranche N` milestone and no triage label of its own except
   `needs-triage` while being written.
2. **Each ticket is a native sub-issue of its PRD.** Never a task list, never a
   `Part of #n` line instead of the native link. Every ticket carries the same
   `Tranche N` milestone as its PRD.
3. **Dependencies use GitHub's native "blocked by" relations.** Never a `Blocked by:`
   line in the body as the source of truth. The `blocked` label mirrors the relation for
   visibility: set it when a ticket gets an open blocker, remove it when its last blocker
   closes. If the label and the relation disagree, the relation wins.
4. **An agent never takes a ticket that has an open blocker.** Before claiming, check
   `issue_dependencies_summary.blocked_by` (see **Check blockers**); if it is greater
   than 0, pick another ticket or stop and report. This holds even if the ticket is
   labelled `ready-for-agent`.

## Commands

- **Create a PRD (parent)**:
  `gh issue create --title "PRD tranche N : <titre>" --milestone "Tranche N" --label needs-triage --label area:<mesh|repo|agents> --body-file <file>`
- **Create a ticket (sub-issue)**:
  `gh issue create --parent <prd> --milestone "Tranche N" --label needs-triage --label area:<mesh|repo|agents> --title "..." --body-file <file>`.
  To attach an existing issue: `gh issue edit <prd> --add-sub-issue <n>`.
- **Add a dependency**: `gh issue edit <ticket> --add-blocked-by <blocker>` (several:
  `--add-blocked-by 12,13`), then `gh issue edit <ticket> --add-label blocked` if a
  blocker is open. Remove: `--remove-blocked-by <blocker>`.
- **Check blockers** (open blockers only, the live gate):
  `gh api repos/{owner}/{repo}/issues/<n> --jq .issue_dependencies_summary.blocked_by`.
  List them: `gh api repos/{owner}/{repo}/issues/<n>/dependencies/blocked_by --jq '.[] | {number, state, title}'`.
- **List a PRD's tickets**: `gh api repos/{owner}/{repo}/issues/<prd>/sub_issues --jq '.[] | {number, state, title, labels: [.labels[].name]}'`.
- **Read an issue**: `gh issue view <number> --json number,title,body,labels,milestone,comments`.
- **List issues of a slice**: `gh issue list --milestone "Tranche N" --state open --json number,title,labels`.
- **Comment**: `gh issue comment <number> --body "..."`.
- **Apply / remove labels**: `gh issue edit <number> --add-label "..."` / `--remove-label "..."`.
- **Close**: `gh issue close <number> --comment "..."`. When a blocker closes, remove the
  `blocked` label from every ticket it was the last open blocker of.

## Taking a ticket (agent)

1. The ticket is labelled `ready-for-agent`.
2. Before any write, claim the ticket with `cargo run -p xtask -- claim <n>`. It verifies
   that the issue is open, has no open blocker (`issue_dependencies_summary.blocked_by == 0`,
   rule 4), has no assignee other than `@me`, and is not referenced by an open pull request
   (`Closes #n`, `Fixes #n`, `Resolves #n`, or `Refs #n`), then assigns it to `@me`.
   If the command refuses (exit code 1), stop immediately and report the refusal.
   At session start, the `SessionStart` hook runs `cargo run -p xtask -- session-check`: it only warns (never blocks, exit code 0) when the worktree is dirty or another agent session is active in it (`orca agent list`, silent if `orca` is missing).
3. Work in its own branch or worktree; finish by opening a pull request that references
   the ticket (`Closes #<n>`). **Never merge it**: only the user merges, after the
   reviewer's APPROUVÉ and green tests (CLAUDE.md).

## Pull requests as a triage surface

**PRs as a request surface: no.** _(Set to `yes` if this repo treats external PRs as feature requests; `/triage` reads this flag.)_

When set to `yes`, PRs run through the same labels and states as issues, using the `gh pr` equivalents:

- **Read a PR**: `gh pr view <number> --comments` and `gh pr diff <number>` for the diff.
- **List external PRs for triage**: `gh api --paginate 'repos/{owner}/{repo}/pulls?state=open' --jq '.[] | select(.author_association | IN("OWNER","MEMBER","COLLABORATOR") | not) | {number, title, author: .user.login, author_association, labels: [.labels[].name]}'`.
- **Comment / label / close**: `gh pr comment`, `gh pr edit --add-label`/`--remove-label`, `gh pr close`.

GitHub shares one number space across issues and PRs, so a bare `#42` may be either: resolve with `gh pr view 42` and fall back to `gh issue view 42`.

## When a skill says "publish to the issue tracker"

Create a GitHub issue, following **Structure** above (PRD as parent, tickets as
sub-issues, milestone `Tranche N`).

## When a skill says "fetch the relevant ticket"

Read it as in **Read an issue** above, and **Check blockers**.

## Wayfinding operations

Used by `/wayfinder`. The **map** plays the role of the PRD: a single parent issue with
**child** tickets as native sub-issues. The rules of **Structure** apply unchanged.

- **Map**: a single issue labelled `wayfinder:map`, holding the Notes / Decisions-so-far / Fog body. `gh issue create --label wayfinder:map --milestone "Tranche N"`.
- **Child ticket**: a native sub-issue of the map (`gh issue create --parent <map>`). Labels: `wayfinder:<type>` (`research`/`prototype`/`grilling`/`task`). Once claimed, the ticket is assigned to the driving dev.
- **Blocking**: native "blocked by" relations only (`gh issue edit <child> --add-blocked-by <blocker>`), mirrored by the `blocked` label. A ticket is unblocked when every blocker is closed.
- **Frontier query**: list the map's open sub-issues, drop any with an open blocker (`issue_dependencies_summary.blocked_by > 0`) or an assignee; first in map order wins.
- **Claim**: `gh issue edit <n> --add-assignee @me`, the session's first write.
- **Resolve**: `gh issue comment <n> --body "<answer>"`, then `gh issue close <n>`, then append a context pointer (gist + link) to the map's Decisions-so-far.
