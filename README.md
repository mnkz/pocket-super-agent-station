<p align="center">
  <img src="docs/media/banner.png" alt="Pocket Super Agent Station" width="100%">
</p>

<p align="center">
  <img src="docs/media/logo.svg" alt="" width="72" height="72">
</p>

<h1 align="center">Pocket Super Agent Station</h1>

<p align="center"><strong>Run the coding-agent CLIs you already use, in parallel, on all your projects, and see what each task costs.</strong></p>

<p align="center"><a href="README.fr.md">Version française</a></p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-7b2ff7?style=flat-square&labelColor=0a0612" alt="License: MIT"></a>
  <a href="https://github.com/mnkz/pocket-super-agent-station/releases"><img src="https://img.shields.io/github/v/release/mnkz/pocket-super-agent-station?include_prereleases&style=flat-square&labelColor=0a0612&color=ff2e88" alt="Release"></a>
  <img src="https://img.shields.io/badge/platform-Windows-ffb000?style=flat-square&labelColor=0a0612" alt="Platform: Windows">
</p>

<p align="center">
  <img src="docs/media/demo.gif" alt="Demo: creating agents, graph, history, cost in %" width="880">
</p>

> Provisional name. Pre-alpha: no release binaries yet. Build from source.

A light desktop app (Tauri 2, Rust core, React UI). It drives Claude Code, Codex, Antigravity (`agy`) and Grok CLI. Each agent works in its own git worktree, inside a project "station" with its own caches, temp folder and ports.

## Screenshots (demo data)

<table>
<tr>
<td width="50%"><img src="docs/media/shot-graph.png" alt="Activity graph: who works on what, cost as % of quota"><br><sub>Activity graph: who works on what, cost as % of quota</sub></td>
<td width="50%"><img src="docs/media/shot-mission.png" alt="Mission control: every agent, one question waiting"><br><sub>Mission control: every agent, one question waiting</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/media/shot-history.png" alt="History: every agent of a project, even deleted ones"><br><sub>History: every agent of a project, even deleted ones</sub></td>
<td width="50%"><img src="docs/media/shot-terminals.png" alt="Integrated terminals, one per agent"><br><sub>Integrated terminals, one per agent</sub></td>
</tr>
</table>

## Why

- Parallel agents scatter dependencies, multi-GB caches, temp files and ports across your machine. Worktrees isolate the code, not the environment.
- Quotas run out and you do not know where they went.
- Each CLI has its own flags and habits. You rebuild your workflow for every project.
- Native Windows support is rare in this category. Several tools require macOS or tmux.

## What works today

Everything below is implemented and tested end to end on Windows. Known gaps are listed in [docs/STATE.md](docs/STATE.md) (in French).

| Area | What it does |
|---|---|
| Projects | Add a folder or repo. Settings per project, including the maximum number of agents (1 to 4). Data in a local SQLite file. |
| CLI detection | Finds `claude`, `codex`, `agy` (Antigravity) and `grok` on the PATH, with version and login status. Status bar at the bottom of the window. |
| Agents and worktrees | Each agent gets a git worktree and a `psas/<name>-<id>` branch. Its terminal opens in that worktree. |
| Terminals | Several integrated terminals (PTY + xterm.js). Output is buffered and replayed when you switch tabs. |
| Activity graph and diffs | Live view of who works on what. Diff of each worktree against its merge-base, untracked files included. |
| Tokens, cost and quotas | Reads the local logs of Claude Code and Codex: tokens and cost per task, agent and project, plus quota gauges. Antigravity and Grok CLI logs are not read yet. |
| Notifications | System notification when an agent finishes, seems to wait for input, or consumes abnormally. |
| Isolated stations | Each terminal gets its own `TEMP`, npm/pnpm/yarn, pip/uv, Hugging Face, Torch and XDG caches (isolated or shared, per family), and a block of ports (`PORT`, `PSAS_PORTS`). |
| Disk and cleanup | Disk usage per project. Cleanup plan with confirmation, limited to the app's own folders, including orphaned worktrees and stations. |
| Role profiles | Built-in orchestrator, dev, reviewer and tester profiles. A profile sets the CLI, model, permission mode and instructions, through each CLI's native flags. Installed skills are listed (read only). |
| MCP orchestrator | A local MCP server (HTTP on 127.0.0.1, one token per orchestrator, scoped to its project). Tools: `spawn_agent`, `list_agents`, `get_status`, `read_result`, `send_input`, `stop_agent` and more. Injected automatically for Claude Code and Codex. |
| Chat | Talk to the orchestrator. It answers through MCP (`post_message`, `ask_user`). Agent start, finish and failure appear in the thread. |
| Dashboard | Tokens per CLI over 7 or 30 days, commits, top projects, quotas and disk. |
| Benchmark | Fixed tasks run with the raw CLI (`baseline`) and with the station's levers (`optimized`). Compares tokens, time and success rate. Markdown export. |
| Trust screens | The "trust this folder" screen of each CLI is detected and handled per project. Input is held until the CLI is ready. |
| Task completion | Agents launched automatically call `task_done`, then their session closes. Hand-launched agents are never closed. |
| History | Every agent of a project, even deleted ones, grouped by request, with duration, result and cost. |
| Terminals column | Open terminals that are not agents: state, detected local port, last line (secrets masked). |
| Quota-based costs | Claude Code sessions launched by the app report the real 5 h and weekly quota %, so costs show as % of quota as well as $. |
| Effort and context per profile | A profile sets the reasoning effort and a minimal context (`--strict-mcp-config`, built-in tools only), by default by task level. |
| Languages | English and French interface. |

## Measured, not promised

Every token-saving claim must pass the built-in benchmark first. Latest real runs (Claude Code, 7 tasks, success criteria checked automatically, 133 real runs in total):

- Reference (CLI as is): $0.254 per task.
- Minimal context alone: **-65% to -67%**, no failure.
- Default setting (minimal context, effort and model by task level): **$0.020 per task, -92%, 14/14**.
- Limits: small tasks, binary criteria, a single CLI measured (Claude Code). An earlier run with one repetition showed no saving; it is kept in the benchmark file.

<p align="center"><img src="docs/media/shot-bench.png" alt="Benchmark view: cost per task, reference against the default setting (demo data)" width="100%"><br><sub>Benchmark view: cost per task, reference against the default setting (demo data)</sub></p>

Report: [docs/REPORT-2026-12.md](docs/REPORT-2026-12.md). Full numbers and limits: [docs/BENCH.md](docs/BENCH.md) (in French).

## How it saves tokens

- **Minimal context.** The CLI's base context (global MCP servers, unused tools, dynamic prompt sections) is re-read on every turn. Agents start without it, with skills kept. About -65%.
- **Level of the task.** Light tasks go to Haiku with low effort, standard ones to Sonnet with medium effort, heavy ones to Opus. With minimal context: -92%.
- **End of task.** Agents launched automatically call `task_done` and their session closes.

Today this applies to Claude Code agents; Codex, agy and grok have no equivalent yet. Details and limits: [docs/REPORT-2026-12.md](docs/REPORT-2026-12.md).

## How it compares

Facts come from our market notes of 2026-12-11 ([docs/IDEES-TOP1.md](docs/IDEES-TOP1.md), in French). "To verify" means our notes do not cover it. Corrections are welcome.

| Tool | Form | Windows | Agent CLIs | Cost in $ | Environment isolation | Where it is ahead of us |
|---|---|---|---|---|---|---|
| **This project** | Desktop (Tauri), pre-alpha | Yes (only platform tested) | Claude Code, Codex, Antigravity (agy), Grok CLI | Claude Code and Codex, from local logs | Caches, temp, ports, env vars per station. No process sandbox. | — |
| **Orca** | Desktop + mobile, Electron, MIT | Yes (also macOS, Linux) | 10+ | No (tracks quotas and reset time) | No | More CLIs, SSH, built-in browser, mobile app, Slack/Linear/GitHub bots |
| **Conductor** | Desktop, closed source | No (macOS only) | To verify | No | Ports only (`CONDUCTOR_PORT`) | Setup script per workspace, comments on the diff |
| **Claude Squad** | Terminal UI, AGPL | Requires tmux | Claude, Codex, Gemini, Aider, Amp | No | To verify | Very light, Aider and Amp support |
| **opcode** | Desktop (Tauri), AGPL | To verify | Claude Code only | Yes, real-time API cost by model, project and period | To verify | Finer cost breakdown for Claude Code |
| **Emdash Classic** | Desktop, Apache-2.0 | Yes (also macOS, Linux) | 9 detected | Announced for its cloud version only | To verify | SSH/SFTP with keychain, more CLIs. Now in maintenance mode. |

## Install

### From source (Windows)

Prerequisites:
- [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for Windows (Microsoft C++ Build Tools, WebView2).
- Rust stable, 1.85 or newer (the crate uses edition 2024).
- Node.js and pnpm 9 (`corepack enable` picks the pinned version).
- Git, on the PATH (worktrees use the git CLI).
- At least one agent CLI installed and logged in: Claude Code, Codex, Antigravity (agy) or Grok CLI.

```sh
git clone <this-repo-url>
cd pocket-super-agent-station
pnpm install
pnpm tauri dev
```

Debug builds include a fake CLI, so you can try the benchmark without spending quota.

### One line (Windows, per-user, no admin rights)

```powershell
irm https://raw.githubusercontent.com/mnkz/pocket-super-agent-station/main/scripts/install.ps1 | iex
```

The script ([scripts/install.ps1](scripts/install.ps1)) downloads the latest NSIS installer from the GitHub release, checks its SHA-256 against the `SHA256SUMS` file published in the release, then installs it for the current user. Read it before piping it into `iex`. The installer has no Authenticode certificate, so Windows SmartScreen may warn on first install ("More info", then "Run anyway").

### Package managers

- winget and Scoop: manifest templates are in [packaging/](packaging/); not published yet.

### Updates

Settings > About > "Check for updates". Updates are signed and verified before install. Off by default: no check at startup unless you turn on "Check for updates at startup".

## Benchmark page

The measured benchmark ([docs/BENCH.md](docs/BENCH.md)) can be published as a static page: `pnpm bench:site` writes `site/index.html` (self-contained, aggregate numbers only). The manual `pages.yml` workflow publishes it on GitHub Pages. Release steps for maintainers: [docs/RELEASE.md](docs/RELEASE.md) (in French).

## Roadmap

Next milestones: token savings (M6), review and merge (M7), orchestration (M8), UX (M9), security (M10), ecosystem (M11), growth (M12). Details: [docs/ROADMAP.md](docs/ROADMAP.md) (in French).

## Migration guides

Some tools in this category have shut down or stopped. If you used one, these one-page guides map its concepts to ours and list what is still missing here.

- [From Vibe Kanban](docs/guides/from-vibe-kanban.md)
- [From Crystal](docs/guides/from-crystal.md)
- [From Terragon](docs/guides/from-terragon.md)
- [From Jules](docs/guides/from-jules.md)

## Privacy

- Everything runs on your machine. The app has no telemetry. Its only network features are the skills library and the update check, both opt-in (the skills library is off by default; the update check runs only when you click "Check for updates" or turn on the startup check, off by default): they send requests to GitHub only (api.github.com, raw.githubusercontent.com, github.com releases), with no account and no personal data. Its only listener is the local MCP server on 127.0.0.1. Only the agent CLIs talk to their providers, as they do without us.
- The logs of Claude Code and Codex are read only to count tokens and compute cost. They are never modified or sent anywhere.
- The MCP server listens on 127.0.0.1 only, requires a token, and rejects non-local origins.
- Data (projects, agents, usage, chat, benchmark results) lives in a SQLite file in the app data folder.

## Contributing

The project is young. Issues, bug reports and corrections to the comparison table are welcome.

- Business logic lives in Rust (`src-tauri/`). The React UI (`src/`) only displays.
- UI text goes in the i18n files (English and French), never hard-coded.
- TypeScript is strict, no `any`.
- Before a pull request: `pnpm lint`, `pnpm build`, then in `src-tauri/`: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`. The CI workflow is manual for now, so run these locally.
- Plan and milestones: [docs/PRD.md](docs/PRD.md). Current state: [docs/STATE.md](docs/STATE.md). Both in French.

## License

License: [MIT](LICENSE).
