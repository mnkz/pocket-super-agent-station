<p align="center">
  <img src="docs/media/banner.png" alt="Pocket Super Agent Station" width="100%">
</p>

<p align="center">
  <img src="docs/media/logo.svg" alt="" width="72" height="72">
</p>

<h1 align="center">Pocket Super Agent Station</h1>

<p align="center"><strong>Orchestrate Claude Code, Codex, Antigravity and Grok from one desktop app: each agent isolated, every token measured, 92% less cost per task on our benchmark.</strong></p>

<p align="center"><a href="README.fr.md">Version française</a></p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-7b2ff7?style=flat-square&labelColor=0a0612" alt="License: MIT"></a>
  <a href="https://github.com/mnkz/pocket-super-agent-station/releases"><img src="https://img.shields.io/github/v/release/mnkz/pocket-super-agent-station?include_prereleases&style=flat-square&labelColor=0a0612&color=ff2e88" alt="Release"></a>
  <img src="https://img.shields.io/badge/platform-Windows-ffb000?style=flat-square&labelColor=0a0612" alt="Platform: Windows">
</p>

<p align="center">
  <img src="docs/media/demo.gif" alt="Demo: creating agents, graph, history, cost in %" width="880">
</p>

A light desktop app (Tauri 2, Rust core, React UI), native on Windows. It drives Claude Code, Codex, Antigravity (`agy`) and Grok CLI. Each agent works in its own git worktree, inside a project "station" with its own caches, temp folder and ports. Architecture: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). All the docs: [docs/README.md](docs/README.md).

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

## Under the hood

<img src="docs/media/under-the-hood.png" alt="Under the hood: you, the app window, the Rust core, the local MCP server, per-project stations and per-agent worktrees, the real CLIs" width="100%">

- You talk to the app window; a Rust core launches the real CLIs in pseudo-terminals, each agent in its own git worktree on a `psas/` branch.
- Each project has a station: package and model caches (isolated, shared or off), temp folder and ports. Agents of a project share the repository, the database and the quota; worktree, branch, ports and session stay private.
- A local server on `127.0.0.1` receives the agents' MCP calls, the live cost and the quota. Secrets stay in the system vault. More in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Why it's different

- **Token savings, measured and on by default.** Agents start with a minimal context, and with an effort and a model chosen from the level of the task. On our benchmark (7 tasks, 133 real runs on Claude Code) this cuts the cost per task by 92%, with every success criterion still met. See [Benchmark](#benchmark).
- **One orchestrator, several CLIs.** An orchestrator agent delegates work to Claude Code, Codex, Antigravity and Grok through a local MCP server. On top of that: cross review between CLIs, best-of-N on several CLIs, a task graph imported from a PRD, and a night mode that starts at the next quota reset.
- **Every agent isolated.** Its own git worktree and its own station: caches, temp folder, dependencies and ports are kept apart, so parallel agents neither collide nor fill your disk.
- **Cost as a share of your real quota, not in dollars.** Sessions launched by the app report the real 5 hour and weekly quota use of your plan. The percentage comes first, the dollar estimate next to it.
- **You see everything.** Live activity graph, a history of every request and every agent (deleted ones too), integrated terminals, mission control.
- **Secure and local.** Secrets are masked in terminals and kept in the system credential vault, skills and MCP servers are audited before install, autonomy presets set what an agent may do, and no data leaves your machine.

## What works today

Everything below is implemented and tested end to end on Windows. Known gaps are listed in the [roadmap](docs/ROADMAP.md).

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
| Benchmark | Fixed tasks run with the raw CLI and with each lever of the station (minimal context, effort, model routing, short prompt). Compares cost, tokens, time and success rate. Markdown export. |
| Trust screens | The "trust this folder" screen of each CLI is detected and handled per project. Input is held until the CLI is ready. |
| Task completion | Agents launched automatically call `task_done`, then their session closes. Hand-launched agents are never closed. |
| History | Every agent of a project, even deleted ones, grouped by request, with duration, result and cost. |
| Terminals column | Open terminals that are not agents: state, detected local port, last line (secrets masked). |
| Quota-based costs | Claude Code sessions launched by the app report the real 5 h and weekly quota %, so costs show as % of quota as well as $. |
| Effort and context per profile | A profile sets the reasoning effort and a minimal context (`--strict-mcp-config`, built-in tools only), by default by task level. |
| Languages | English and French interface. |

## Benchmark

Every token-saving claim must pass the built-in benchmark first. It copies a fixed test repository for each run, launches the CLI in headless mode with the flags of each variant (read from declarative TOML adapters), collects tokens and cost, then checks success automatically. Rust core, Tauri 2, SQLite.

```mermaid
flowchart TD
    A["Task suite<br/>7 tasks, fixture repository"] --> B["Matrix<br/>CLI × variant × repetition"]
    B --> C["Fresh copy of the repository<br/>for each run"]
    C --> D["CLI launched in headless mode<br/>variant flags from the TOML adapter"]
    D --> E["Tokens collected<br/>CLI JSON output, else local logs"]
    E --> F["Automatic success criterion<br/>tests, text search, mutations"]
    F --> G[("SQLite")]
    G --> H["Statistics<br/>mean, deviation, cost"]
    H --> I["Benchmark view in the app"]
    H --> J["Public page"]
```

Latest real runs (Claude Code, 7 tasks, 133 real runs in total):

- Reference (CLI as is): $0.254 per task.
- Minimal context alone: **-65% to -67%**, no failure.
- Default setting (minimal context, effort and model by task level): **$0.020 per task, -92%, 14/14**.
- Independent suite (ponytail, 19 tasks): **-81%**, 19/19, same success. Ponytail evaluated, not adopted: it helps a raw CLI (-31%) but adds nothing on top of our settings.
- Real tickets (SWE-bench Verified, 8 `requests` tickets): **-75%**, 8/8, same success (see below).
- Limits: small tasks, binary criteria, a single CLI measured (Claude Code). An earlier run with one repetition showed no saving; it is kept in the benchmark file.

<p align="center"><img src="docs/media/shot-bench.png" alt="Benchmark view: cost per task, reference against the default setting (demo data)" width="100%"><br><sub>Benchmark view: cost per task, reference against the default setting (demo data)</sub></p>

**What is SWE-bench?** It is the reference benchmark for coding agents. Its Verified version holds 500 real GitHub tickets from well-known open source projects, each reviewed by hand to remove ambiguous ones. The agent gets the bug description and the code as it was at the time. The official harness then applies its fix in Docker and runs the tests written by the maintainers: a ticket counts as resolved only if the tests that failed now pass and nothing else breaks. It matters because it is independent: we did not write it.

Result: on 8 `requests` tickets, the default setting costs $0.062 per ticket against $0.244 for the raw CLI (**-75%**), 8/8 resolved in both cases. Caveat: 8 tickets out of 500, and the grading was adapted (a local httpbin replaces the real one, 4 tests needing real HTTPS removed). Compare our settings with each other, not with a leaderboard score.

The answer in one chart, a table of settings, method (pipeline, the 7 tasks), full numbers and limits: [docs/BENCH.md](docs/BENCH.md) (in French). Report: [docs/reports/2026-12-en.md](docs/reports/2026-12-en.md).

## How it saves tokens

- **Minimal context.** The CLI's base context (global MCP servers, unused tools, dynamic prompt sections) is re-read on every turn. Agents start without it, with skills kept. About -65%.
- **Level of the task.** Light tasks go to Haiku with low effort, standard ones to Sonnet with medium effort, heavy ones to Opus. With minimal context: -92%.
- **End of task.** Agents launched automatically call `task_done` and their session closes.

Today this applies to Claude Code agents; Codex, agy and grok have no equivalent yet. Details and limits: [docs/reports/2026-12-en.md](docs/reports/2026-12-en.md).

## How it compares

Facts come from our market notes of 2026-12-11. "To verify" means our notes do not cover it. Corrections are welcome.

| Tool | Form | Windows | Agent CLIs | Cost in $ | Environment isolation | Where it is ahead of us |
|---|---|---|---|---|---|---|
| **This project** | Desktop (Tauri) | Yes (only platform tested) | Claude Code, Codex, Antigravity (agy), Grok CLI | Claude Code and Codex, from local logs | Caches, temp, ports, env vars per station. No process sandbox. | — |
| **Orca** | Desktop + mobile, Electron, MIT | Yes (also macOS, Linux) | 10+ | No (tracks quotas and reset time) | No | More CLIs, SSH, built-in browser, mobile app, Slack/Linear/GitHub bots |
| **Conductor** | Desktop, closed source | No (macOS only) | To verify | No | Ports only (`CONDUCTOR_PORT`) | Setup script per workspace, comments on the diff |
| **Claude Squad** | Terminal UI, AGPL | Requires tmux | Claude, Codex, Gemini, Aider, Amp | No | To verify | Very light, Aider and Amp support |
| **opcode** | Desktop (Tauri), AGPL | To verify | Claude Code only | Yes, real-time API cost by model, project and period | To verify | Finer cost breakdown for Claude Code |
| **Emdash Classic** | Desktop, Apache-2.0 | Yes (also macOS, Linux) | 9 detected | Announced for its cloud version only | To verify | SSH/SFTP with keychain, more CLIs. Now in maintenance mode. |

## Install

### Windows installer (per-user, no admin rights)

Download the installer (`*-setup.exe`) from the [latest release](https://github.com/mnkz/pocket-super-agent-station/releases/latest), or run one line in PowerShell:

```powershell
irm https://raw.githubusercontent.com/mnkz/pocket-super-agent-station/main/scripts/install.ps1 | iex
```

The script ([scripts/install.ps1](scripts/install.ps1)) downloads the latest NSIS installer from the GitHub release, checks its SHA-256 against the `SHA256SUMS` file published in the release, then installs it for the current user. Read it before piping it into `iex`. The installer has no Authenticode certificate, so Windows SmartScreen may warn on first install ("More info", then "Run anyway").

You also need at least one agent CLI installed and logged in (Claude Code, Codex, Antigravity or Grok CLI) and Git on the PATH.

### From source (Windows)

Prerequisites:
- [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for Windows (Microsoft C++ Build Tools, WebView2).
- Rust stable, 1.85 or newer (the crate uses edition 2024).
- Node.js and pnpm 9 (`corepack enable` picks the pinned version).
- Git, on the PATH (worktrees use the git CLI).
- At least one agent CLI installed and logged in: Claude Code, Codex, Antigravity (agy) or Grok CLI.

```sh
git clone https://github.com/mnkz/pocket-super-agent-station.git
cd pocket-super-agent-station
pnpm install
pnpm tauri dev
```

Debug builds include a fake CLI, so you can try the benchmark without spending quota.

### Package managers

- winget and Scoop: manifest templates are in [packaging/](packaging/); not published yet.

### Updates

Settings > About > "Check for updates". Updates are signed and verified before install. Off by default: no check at startup unless you turn on "Check for updates at startup".

## Benchmark page

The measured benchmark ([docs/BENCH.md](docs/BENCH.md)) can be published as a static page: `pnpm bench:site` writes `site/index.html` (self-contained, aggregate numbers only). The manual `pages.yml` workflow publishes it on GitHub Pages. Release steps for maintainers: [docs/RELEASE.md](docs/RELEASE.md) (in French).

## Roadmap

Milestones M0 to M14 are done (see [docs/ROADMAP.md](docs/ROADMAP.md), in French). Next: benchmark runs on Codex, agy and Grok, the same savings for those CLIs, winget and Scoop packages, macOS and Linux builds.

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

## License

License: [MIT](LICENSE).
