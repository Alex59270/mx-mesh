# Domain Docs

How the engineering skills should consume this repo's domain documentation when exploring the codebase.

## Before exploring, read these

- **`GLOSSARY.md`** at the repo root: search it for each domain term of your issue or diff; do not
  read it whole.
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
- **On y revient si** : …
```

From D-237 on, every new entry ends with **On y revient si**: one or two observable facts (a measurement,
a number of cases, a delivered slice) that would reopen the choice, never « if needed ». An amending entry
says it for what it amends; older entries are not rewritten.
D-238 and D-239, accepted before this rule reached `main`, are exempt.

A superseded entry stays in place. In the same commit as the new decision, update only the old entry's status line: **remplacée par D-xxx**, **amendée par D-xxx** or **complétée par D-xxx**; never rewrite its body (D-112). Every entry from D-079 on carries a date in its status line.

## Use the glossary's vocabulary

When your output names a domain concept (in an issue title, a refactor proposal, a hypothesis, a test name), use the term as defined in `GLOSSARY.md`. Don't drift to synonyms the glossary explicitly avoids.

If the concept you need isn't in the glossary yet, that's a signal: either you're inventing language the project doesn't use (reconsider) or there's a real gap (note it for `/domain-modeling`).

## Nommage

- Un nom dit ce que le code fait vraiment ; un écart avec son comportement ou avec `GLOSSARY.md`
  est une remarque de relecture. Préfixes de fonctions : `docs/agents/rust.md` §3.
- Un nouveau concept du domaine entre au glossaire avant de nommer un type, module ou ticket.
- Test : une phrase qui dit le comportement attendu, pas le moyen (`rejects_expired_frame`).
- Branche : `type/N-sujet` (`feat/368-clockfault`) ; chaîne : `chaine/<n°>` (D-186).
- Commit et titre de PR : `type(portée): résumé (#N)` (`fix(mx-sim): borne la file (#12)`).
  La portée est un crate, ou un domaine si aucun crate n'est touché (`ci`, `decisions`).
- Types : `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `ci`, `chore`.
- Sans issue, le numéro est omis. Le commit de fusion garde sa forme.

## Flag decision conflicts

If your output contradicts an existing decision, surface it explicitly rather than silently overriding:

> _Contradicts D-002 (cœur sans IO), but worth reopening because…_

## Une source unique par fait (D-111)

Chaque fait vit dans un seul document ; les autres y renvoient, sans le recopier.

| Fait | Source |
|---|---|
| Le fil : champs, formes, tailles, décodage | `docs/FORMAT.md` |
| Ports et traits | rustdoc de `mx-ports` |
| Liste des crates (existe / prévu, tranche N), règles de dépendance | `docs/ARCHITECTURE.md` §4.1 |
| Vocabulaire (sans nom de crate) | `GLOSSARY.md` |
| Choix | `docs/DECISIONS.md` |
| État des tranches | `UNDERSTANDING.md` |

Pas d'en-tête de statut ailleurs. Une décision qui change un fait ne modifie que sa source.

- Un `README.md` de crate est une orientation courte : rôle, place dans l'hexagone, liens vers
  ces sources ; ni carte des modules, ni liste de types, ni invariants.
- `docs/course/` (vulgarisation) peut reformuler, mais chaque chapitre renvoie à sa source et ne
  donne aucun chiffre de format sans lien.
