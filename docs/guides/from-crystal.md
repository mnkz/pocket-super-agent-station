# Migrating from Crystal

## Why now

Crystal was abandoned in February 2026 in favor of Nimbalyst, its successor (MIT, desktop and mobile). If you want to stay in the same family, Nimbalyst is the natural path. This page is for people who want a different tool.

## Concept mapping

Our notes do not describe Crystal's features in detail. The rows below are marked "to verify" where they rely on Crystal's own concepts.

| Crystal | Pocket Super Agent Station |
|---|---|
| Session per task (to verify) | Agent: one git worktree and one `psas/<name>-<id>` branch |
| Agent CLI in each session (to verify which ones) | Claude Code, Codex, Antigravity (agy) or Grok CLI, chosen per role profile |
| Session output (to verify) | Integrated terminal, buffered and replayed when you switch tabs |
| Diff view (to verify) | Diff of each worktree against its merge-base, untracked files included |
| Cost display: to verify | Tokens and cost per task, agent and project, read from the Claude Code and Codex logs |

What we add on top of worktrees: per-project caches, temp folder and ports, a disk view with cleanup, and an MCP orchestrator that can start other agents.

## What we do not have yet

- No mobile app (Nimbalyst has one).
- No OpenCode support (Nimbalyst lists Claude, Codex and OpenCode).
- Token and cost tracking for Antigravity and Grok CLI.
- Windows is the only platform tested so far.

## Steps

1. Merge or close the sessions still open in Crystal. Their branches stay in your repo; we do not import them.
2. Install Pocket Super Agent Station (installer or from source, see the [README](../../README.md#install)).
3. Add each repo as a project. Check that your agent CLIs appear as detected and logged in.
4. Review the built-in profiles (orchestrator, dev, reviewer, tester) and set the CLI and model you want for each.
5. Create one agent per task. Its terminal opens in a fresh worktree.
6. Follow progress in the activity graph and the usage panel. Merge the `psas/...` branch with git when the diff looks right.

Importing Crystal sessions or settings: not supported, and Crystal's data format is to verify.
