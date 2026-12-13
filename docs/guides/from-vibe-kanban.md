# Migrating from Vibe Kanban

## Why now

Bloop, the company behind Vibe Kanban, shut down on 2026-04-10. The Vibe Kanban README announces that the project is "sunsetting", and its cloud service is cut. The local app is Apache-2.0 and runs with `npx`.

## Concept mapping

| Vibe Kanban | Pocket Super Agent Station |
|---|---|
| Workspace (one branch per task) | Agent: one git worktree and one `psas/<name>-<id>` branch |
| Terminal per workspace | Integrated terminal opened in the agent's worktree |
| Dev server per workspace | Station ports: each agent gets `PORT` and `PSAS_PORTS` in its terminal. You start the dev server yourself. |
| Kanban board | Activity graph (agents and their status) and chat with an orchestrator agent |
| Diff review | Diff of each worktree against its merge-base |
| Coding agent choice | Role profiles (CLI, model, permissions, instructions) for Claude Code, Codex, Antigravity (agy) or Grok CLI. Other agents supported by Vibe Kanban: to verify. |

## What we do not have yet

- No Kanban board and no task columns.
- No pull request creation from the app.
- No inline comments on the diff sent back to the agent (planned, milestone M7).
- No assisted merge of worktrees (to verify on our roadmap).
- No live preview of the app per worktree (planned, M7).
- Windows is the only platform tested so far.

## Steps

1. Finish or merge the tasks still open in Vibe Kanban. Its branches stay in your repo; we do not import them.
2. Install Pocket Super Agent Station (installer or from source, see the [README](../../README.md#install)).
3. Add your repo as a project. Check that your agent CLIs appear as detected and logged in.
4. Set the maximum number of agents for the project (1 to 4) and choose the cache mode per family (isolated or shared).
5. Create one agent per task, with a profile. Its terminal opens in a fresh worktree.
6. If your dev server reads `PORT`, it will use the station's port. Otherwise pass `PORT` yourself.
7. Review each diff in the app, then merge the `psas/...` branch with git as usual.

Data export from Vibe Kanban (tasks, history): to verify.
