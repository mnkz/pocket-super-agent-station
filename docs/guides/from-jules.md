# Migrating from Jules

## Why now

Jules, Google's cloud coding agent, closes on 2026-12-31.

## Concept mapping

| Jules | Pocket Super Agent Station |
|---|---|
| Cloud agent | Agent CLIs on your machine (Claude Code, Codex, Antigravity (agy), Grok CLI), each in its own git worktree |
| CLI `--parallel` | Several agents per project (1 to 4), each with its own worktree, terminal and ports |
| Critic | Built-in "reviewer" role profile, run as a separate agent. Automatic cross-review between CLIs is planned (milestone M7). |
| Memory (to verify how it works) | The instruction files the CLIs already read (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`). Profiles add instructions through native flags. |
| Task tracking | Activity graph, chat with an orchestrator agent, system notifications |

If you want to stay with Google models, Antigravity (`agy`, which replaced Gemini CLI) is detected and can be launched. Its token usage is not read yet.

## What we do not have yet

- No cloud execution. Everything runs locally.
- No auto-fix of CI failures.
- No scheduled tasks and no trigger from a GitHub issue (out of scope for V1).
- No shared memory across CLIs beyond the instruction files.
- Windows is the only platform tested so far.

## Steps

1. Before 2026-12-31, merge or close your open Jules tasks and keep any pull requests it created. Export options for Jules data: to verify.
2. Install Pocket Super Agent Station (installer or from source, see the [README](../../README.md#install)).
3. Install and log in to at least one agent CLI. The app shows it in the status bar.
4. Add your repo as a project. Set the maximum number of agents.
5. Open the chat and describe the work. The orchestrator starts agents through the station's MCP server (Claude Code and Codex as orchestrators).
6. Start a "reviewer" agent on the finished branch to replace the critic step.
7. Review the diffs and merge the `psas/...` branches with git.
