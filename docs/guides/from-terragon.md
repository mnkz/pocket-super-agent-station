# Migrating from Terragon

## Why now

Terragon shut down (closure notice dated 2026-01-16).

## Concept mapping

Our notes only record the closure. How Terragon worked (cloud or local, which agents, how tasks were tracked) is to verify, so the mapping below starts from common concepts.

| Terragon | Pocket Super Agent Station |
|---|---|
| Background agent per task (to verify) | Agent running in its own git worktree, on your machine |
| Agent used (to verify) | Claude Code, Codex, Antigravity (agy) or Grok CLI, chosen per role profile |
| Task status (to verify) | Activity graph with live status, and system notifications when an agent finishes, waits or consumes abnormally |
| Result review (to verify) | Diff of each worktree against its merge-base |
| Pull request output (to verify) | Not yet: you merge or push the `psas/...` branch with git |

## What we do not have yet

- No cloud execution. Everything runs locally; remote execution is out of scope for V1.
- No pull request creation from the app.
- No trigger from a GitHub issue (out of scope for V1).
- Windows is the only platform tested so far.

## Steps

1. Recover any branches or pull requests Terragon left on your repos. Nothing can be imported from Terragon.
2. Install Pocket Super Agent Station (installer or from source, see the [README](../../README.md#install)).
3. Install and log in to at least one agent CLI. The app detects it.
4. Add your repo as a project and create an agent per task, or describe the work in the chat and let the orchestrator start agents.
5. Watch the usage panel: tokens and cost come from the local logs of Claude Code and Codex.
6. Review each diff, then merge the branch with git.
