# Instructions pour les agents (Gemini / GPT / autres)

Ce fichier complète `CLAUDE.md` (source unique des règles d'orchestration et du cycle de tranche) pour les agents qui chargent `AGENTS.md` automatiquement. En cas de divergence, `CLAUDE.md` et `docs/agents/*.md` font foi.

@[CLAUDE.md](./CLAUDE.md)

## Correspondances hors Claude Code

- **Fiches de rôles** : les rôles `dev-tdd`, `simulation`, `mesures` et `integrateur-hydris` sont définis dans `.claude/agents/*.md`. Avant de déléguer un rôle à un sous-agent, lis la fiche correspondante et transmets ses contraintes (périmètre de crates, critères d'arrêt, gabarit de PR).
- **Sous-agents et worktrees** : utilise les sous-agents en lecture seule pour la recherche/relecture (ex. `research` pour les deux axes indépendants de `code-review`) et un workspace isolé par issue pour l'implémentation (`self` avec `Workspace: "share"` ou `"branch"`, au plus 2 en parallèle sur des crates disjoints).
- **CI locale obligatoire avant PR** : exécute `sh scripts/ci.sh` (Linux/macOS) ou `powershell -File scripts/ci.ps1` (Windows). Tout avertissement Clippy, rustdoc ou violation `xtask` est bloquant.
- **Garde-fous d'exécution** : `.agents/hooks.json` appelle `xtask guard-hook` en `PreToolUse` pour bloquer mécaniquement `gh pr merge`, `gh api .../merge`, tout `git push` ciblant `main`, et toute écriture sous `docs/adr/` (les décisions vont dans `docs/DECISIONS.md`). Il garde aussi `gh pr create` (brouillon, CI tamponnée, label `risk:*`) et `gh pr ready` (relecture tamponnée) : voir `.claude/skills/orchestre/SKILL.md` et D-099.
