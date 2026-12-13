# Architecture

Pocket Super Agent Station is a Tauri 2 desktop app. The Rust core does the work; the React UI only displays state and sends commands. Everything runs on the user's machine.

- [Overview](#overview)
- [Life of an agent](#life-of-an-agent)
- [The orchestrator and MCP delegation](#the-orchestrator-and-mcp-delegation)
- [Where the code lives](#where-the-code-lives)

## Overview

```mermaid
flowchart LR
    subgraph UI["React UI (webview)"]
        V["Views<br/>graph, mission control, history,<br/>terminals, bench, settings"]
    end
    subgraph Core["Rust core (src-tauri)"]
        CMD["Tauri commands and events"]
        PTY["PTY sessions<br/>one per agent and per terminal"]
        WT["Worktrees and stations<br/>git worktree, caches, temp, ports"]
        SRV["Local server on 127.0.0.1<br/>MCP, OTLP receiver, statusLine relay"]
        DB[("SQLite")]
        AD["Adapters<br/>TOML, one per CLI"]
    end
    subgraph CLIS["Agent CLIs"]
        C1["Claude Code"]
        C2["Codex"]
        C3["Antigravity agy"]
        C4["Grok CLI"]
    end
    V <-->|"invoke and events"| CMD
    CMD --> PTY
    CMD --> WT
    CMD --> DB
    CMD --> AD
    AD -->|"flags, trust screen, logs"| PTY
    PTY <-->|"stdin and stdout"| CLIS
    WT -->|"working directory and env"| PTY
    CLIS -->|"MCP calls"| SRV
    CLIS -->|"metrics, quota"| SRV
    SRV --> DB
    CLIS -.->|"local logs, read only"| DB
```

- **UI to core.** The UI calls Tauri commands (`invoke`) and listens to events (sessions changed, bench progress, alerts). Business logic is never in the UI. UI text lives in the i18n files (English and French).
- **PTY sessions.** Each agent and each plain terminal is a pseudo-terminal owned by the core (`portable-pty`). Output is buffered and replayed when the UI reattaches, so switching tabs loses nothing. xterm.js renders it.
- **Worktrees and stations.** Each agent works in its own git worktree on a `psas/<name>-<id>` branch. A project station adds a private `TEMP`, package-manager and model caches (isolated or shared per family), and a block of ports, injected as environment variables into every terminal. Variables that hold the CLIs' own login are never touched.
- **Local server.** One small HTTP server bound to `127.0.0.1` only. It serves the MCP endpoint (one token per orchestrator, scoped to its project and to its role), the OTLP/HTTP receiver for live cost (metrics only, never prompts), and receives the quota relay: Claude Code sessions started by the app run a tiny `--statusline` relay that forwards only the real 5 hour and weekly quota percentages.
- **SQLite.** One local file holds projects, agents, history, usage events, chat, task graph and benchmark results.
- **Adapters.** Each CLI is a TOML file in `src-tauri/adapters/` (`claude`, `codex`, `agy`, `grok`) plus user adapters in the data folder. It declares the command, detection of login, permission flags, model and effort flags, headless mode, trust screen patterns and which log parser to use. See [ADAPTERS.md](ADAPTERS.md).
- **Usage and cost.** Token counts come from the CLIs' local logs (read only, never modified or sent). OTLP gives the live view for Claude Code. The statusLine relay gives the real quota percentage.

## Life of an agent

```mermaid
flowchart TD
    A["Create agent<br/>profile, CLI, model, brief"] --> B["Git worktree and branch<br/>station env and ports"]
    B --> C["PTY starts the CLI<br/>flags from the adapter"]
    C --> D{"Trust screen?"}
    D -- "yes" --> E["Detected from adapter patterns<br/>accepted, input held until ready"]
    D -- "no" --> F
    E --> F["Brief delivered"]
    F --> G["Working<br/>status, tokens, cost, diff, alerts"]
    G -->|"asks a question"| Q["ask_user<br/>answer from chat or notification"]
    Q --> G
    G --> H["task_done through MCP<br/>session closes"]
    H --> I["Review<br/>diff, comments, reviewer agent,<br/>conflict check"]
    I -->|"changes requested"| G
    I -->|"approved"| J["Merge into the base branch"]
    J --> K["Cleanup<br/>worktree removed, history kept"]
```

- **Creation.** An agent is a row in SQLite plus a worktree. Its profile (orchestrator, dev, reviewer, tester, or custom) sets the CLI, model (`auto` follows the tier routing), permission mode, instructions, minimal context and effort, all through the CLI's native flags.
- **Trust screen.** A new worktree makes most CLIs ask "do you trust this folder". A small state machine reads the start of the output, recognizes the screen from the adapter's patterns, sends the keys to accept, and holds the app's own input (brief, chat) until the CLI is ready. It never writes to the CLI's own config.
- **Work.** The core tracks the agent state, reads the usage logs for tokens and cost, computes the diff against the merge base, and raises alerts: finished, waiting for input, abnormal consumption, early conflict with another agent, hard budget reached.
- **Completion.** Agents launched automatically call `task_done` over MCP, then their session closes. Hand-launched agents are never closed. After a crash or restart, interrupted sessions can be resumed with each CLI's native resume.
- **Review and merge.** The diff can be commented line by line, and the comments go back to the agent as instructions. A reviewer agent, possibly on another CLI, can review the diff and call `submit_review`. A conflict check runs before the merge, which is a git merge of the agent branch into the base branch.

## The orchestrator and MCP delegation

```mermaid
flowchart TD
    U["You<br/>chat or task graph"] --> O["Orchestrator agent<br/>any supported CLI"]
    O <-->|"MCP over HTTP, 127.0.0.1<br/>bearer token, role rights"| S["MCP server in the core"]
    S -->|"spawn_agent"| W["Worktree and PTY"]
    W --> D1["Dev agent<br/>Claude Code"]
    W --> D2["Dev agent<br/>Codex"]
    W --> D3["Reviewer<br/>agy or Grok"]
    D1 -->|"task_done"| S
    D2 -->|"task_done"| S
    D3 -->|"submit_review"| S
    S -->|"read_result, get_status"| O
    O -->|"post_message, ask_user"| U
```

- **Tools.** The orchestrator gets `spawn_agent`, `list_agents`, `list_profiles`, `get_status`, `read_result`, `send_input`, `stop_agent`, `post_message`, `ask_user` and `propose_lesson`. Workers get `task_done`; reviewers get `submit_review`. Rights depend on the role of the profile that owns the token.
- **Injection.** The MCP config is injected automatically for Claude Code and Codex. With the minimal-context setting, only the station's own MCP server stays active.
- **Delegation.** The orchestrator briefs each worker with a closed task: goal, files, end criterion, verification command. It picks the CLI and, through the tier routing, the model and effort. Each worker has its own worktree, so parallel workers cannot overwrite each other.
- **Higher-level modes** built on the same pieces:
  - **Task graph:** a PRD split into tasks with dependencies (spec-kit or Task Master format) starts one agent per task as soon as its dependencies are done.
  - **Best-of-N:** the same task runs on several CLIs in parallel, you compare the results and keep the best branch.
  - **Cross review:** one CLI reviews the diff of another.
  - **Night mode:** a queue of graph tasks starts at the next quota reset, within a budget and an end time, with a report at the end.
- **You stay in the loop.** The orchestrator reports through the chat thread. Questions that need a human go through `ask_user`, answered from the chat, Mission control or a notification.

## Where the code lives

| Area | Location |
|---|---|
| Rust core | `src-tauri/src/` (`agents.rs`, `terminal.rs`, `git.rs`, `station.rs`, `mcp/`, `otel.rs`, `statusline.rs`, `usage/`, `adapters.rs`, `routing.rs`, `lean.rs`, `bench/`) |
| Built-in CLI adapters | `src-tauri/adapters/*.toml` |
| React UI | `src/` (`components/`, `hooks/`, `i18n/`) |
| Benchmark | `src-tauri/src/bench/`, method in [BENCH.md](BENCH.md) |
| Security | `secrets.rs` (vault in the system credential manager), `secretscan.rs`, `audit.rs`, autonomy presets in `profiles.rs` |
