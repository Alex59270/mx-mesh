# Domain Docs

How the engineering skills should consume this repo's domain documentation when exploring the codebase.

## Before exploring, read these

- **`GLOSSARY.md`** at the repo root.
- **`docs/DECISIONS.md`**: the decision journal (this repo's equivalent of ADRs). Read the entries that touch the area you're about to work in. Entries are numbered `D-NNN` and carry a status: **proposée**, **acceptée**, or **remplacée par D-xxx**.

If any of these files don't exist, **proceed silently**. Don't flag their absence; don't suggest creating them upfront. The `/domain-modeling` skill (reached via `/grill-with-docs` and `/improve-codebase-architecture`) creates them lazily when terms or decisions actually get resolved.

## File structure

Single-context repo:

```
/
├── GLOSSARY.md
├── docs/
│   ├── DECISIONS.md      ← decision journal (D-001, D-002, …)
│   ├── ARCHITECTURE.md
│   └── PLAN.md
└── crates/
```

## Recording a decision

Wherever a skill says "write an ADR", append a new entry to `docs/DECISIONS.md` instead of creating a file under `docs/adr/`. Use the next free number and the journal's existing format (in French):

```markdown
## D-NNN : <titre court>

- **Statut** : proposée
- **Contexte** : …
- **Décision** : …
- **Alternative écartée** : …
- **Conséquences** : …
```

A superseded entry stays in place; set its status to **remplacée par D-xxx**.

## Use the glossary's vocabulary

When your output names a domain concept (in an issue title, a refactor proposal, a hypothesis, a test name), use the term as defined in `GLOSSARY.md`. Don't drift to synonyms the glossary explicitly avoids.

If the concept you need isn't in the glossary yet, that's a signal: either you're inventing language the project doesn't use (reconsider) or there's a real gap (note it for `/domain-modeling`).

## Flag decision conflicts

If your output contradicts an existing decision, surface it explicitly rather than silently overriding:

> _Contradicts D-002 (cœur sans IO), but worth reopening because…_
