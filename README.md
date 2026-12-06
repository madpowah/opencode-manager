# OpenCode Manager

[![CI](https://github.com/madpowah/opencode-manager/actions/workflows/ci.yml/badge.svg)](https://github.com/madpowah/opencode-manager/actions/workflows/ci.yml)
[![Release](https://github.com/madpowah/opencode-manager/actions/workflows/release.yml/badge.svg)](https://github.com/madpowah/opencode-manager/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**English** · [Français](README.fr.md)

A **100% Rust** desktop dashboard (egui/eframe) to monitor and drive multiple
OpenCode sessions at the same time.

Each tracked session appears as a card with its live status, subagents, running
time and context-window usage. Click a card to open the session full-size,
read its history and live stream, and send new messages. You can stop following
a session at any time without interrupting it.

<p align="center">
  <img src="docs/screenshot-dashboard.png" width="900"
       alt="OpenCode Manager dashboard: local and remote SSH environments, session cards with status, subagents, context usage and cost">
</p>

## Features

- **Multi-session dashboard**: responsive card grid.
- **Live status**: running / inactive / failed / interrupted / retrying, with
  the current run duration.
- **Card color code**: amber = user action required, green = running, gray =
  inactive (border, tinted background and left stripe).
- **Urgency ordering**: sessions waiting for an action come first, then running
  sessions, then inactive ones.
- **Subagent action required**: the parent session also turns amber; the
  subagent is clickable in the side panel to open its session and answer the
  permission.
- **Subagents**: active and total counts, including nested subagents when their
  hierarchy is present in the recent catalog.
- **Context**: used tokens / model limit with a colored gauge.
- **Detail view**: message history, collapsible tool calls, collapsed reasoning,
  live response streaming.
- **Full Markdown rendering**: headings, lists, task lists, tables, quotes,
  links, images, syntax-highlighted code blocks and GFM alerts.
- **Real OpenCode CLI theme**: reads `cli.json` and applies the selected theme
  by default. A picker in **Settings** lets you choose among the 34 embedded
  themes and custom themes, or go back to the OpenCode theme. Applied
  immediately.
- **Interaction**: send prompts, interrupt execution, answer permission
  requests (`once`, `always`, `deny`).
- **Session creation**: directory chooser powered by the OpenCode API, model
  picker with the OpenCode default first.
- **Model switching**: click the model name in a session header or side panel.
- **Readable ordering**: action required, then running, then inactive; within
  the same status, the most recently used session comes first (including right
  after an execution finishes).
- **Renaming**: rename a session from its card (✏ icon) or the side panel; the
  title is saved in OpenCode and stays searchable.
- **Session picker**: search by title, directory, agent or ID; include or hide
  subagents.
- **Persistent tracking**: the tracked-session list survives restarts.
- **Automatic reconnection**: if the OpenCode service restarts, the app finds
  the new port and reconnects.
- **Multiple environments**: local and several SSH hosts are shown side by
  side in delimited sections, always local first. Each section has its own
  sessions, stats and **New** / **Follow** buttons.
- **Remote SSH connection**: manage a remote OpenCode service through an SSH
  tunnel, with **private key** or **password** authentication. An environment
  can be disconnected or left (removed from the dashboard).
- **Agent questions**: when OpenCode uses the `question` tool, the form appears
  directly in the session (single choice, multiple choice, free answer) with
  **Answer** and **Decline**. The card turns "action required" so the session
  is no longer blocked without feedback.
- **Desktop notifications and tray**: the app notifies you when a session
  needs an answer, a permission or finishes, and exposes a system-tray icon
  with the waiting count.
- **Per-session drafts**: each session keeps its own unsent message; switching
  sessions no longer leaks text into the wrong conversation.
- **Background tasks**: move a blocking tool or subagent to the background from
  an open session and keep the same conversation going.
- **OpenCode Go plan**: 5-hour, weekly and monthly remaining quotas, plus
  per-model estimated requests and comparison bars in the model picker.
- **Device pairing**: a **Pair** button runs `opencode pair --remote` and
  displays a scannable QR code for a phone or tablet.
- **French / English UI**: language switch in the **Settings** dialog, with
  more options to come.
- **Diagnostic mode**: `--probe` prints connection and API status without
  opening a window.

## Requirements

- Stable Rust (edition 2024, tested with rustc 1.99).
- OpenCode **V2** installed and started at least once, so the background
  service is available.
- Linux with X11 or Wayland (tested under WSLg). Rendering uses OpenGL
  (`glow`) and falls back to software rendering when needed.

## Run

```sh
cargo run --release
```

Or build then run:

```sh
cargo build --release
./target/release/opencode-manager
```

Headless diagnostic:

```sh
cargo run -- --probe
```

### Graphics troubleshooting (WSL / OpenGL drivers)

On WSLg, the hardware OpenGL driver is often unstable: `libEGL` warnings, black
window or the app closing when the window is resized. Since v0.3.0 the app
detects WSL and automatically uses:

- **software rendering** (`LIBGL_ALWAYS_SOFTWARE=1`);
- the **X11** backend (XWayland) instead of Wayland.

These defaults can be forced or overridden:

```sh
# Force software rendering
OPENCODE_MANAGER_GL=software cargo run --release

# Go back to hardware OpenGL
OPENCODE_MANAGER_GL=native cargo run --release

# Force X11 (WSL default)
OPENCODE_MANAGER_BACKEND=x11 cargo run --release

# Keep Wayland
OPENCODE_MANAGER_BACKEND=wayland cargo run --release
```

## Usage

### Follow an existing session

1. Click **Follow**.
2. Search for the session and click **Follow**.
3. Repeat for every session you want to monitor.
4. Click a card to open the session full-size.
5. Type a message and send it with **Send** or `Enter`. `Shift+Enter` inserts a new line.
6. `Esc` or **← Dashboard** returns to the grid.
7. The `×` on a card, or **× Stop following this session** in the side panel,
   stops tracking. The session keeps running in OpenCode.

### Create a session

1. Click **+ New** (or **+ New session** on the empty screen).
2. Type the working directory, or click **Browse…** to use the built-in
   directory browser (backed by the OpenCode API).
3. Pick a model: **OpenCode default** is offered first, followed by the
   searchable model list.
4. Click **Create session**. It is created through `POST /api/session`, added to
   the dashboard and opened directly.

The last used directory is remembered in the application config.

### Settings, language and remote connection

The **Settings** button in the top bar opens a dialog where you can:

- switch between **French** and **English** (applied immediately and persisted);
- manage **OpenCode environments**:
  - **Local**: always present, reads `~/.local/state/opencode/service.json`;
  - **Remote (SSH)**: add an environment with host, port, user,
    authentication with a private key (local path + passphrase) or password,
    optional remote `service.json` path.
- Each remote environment can be **disconnected** (tracked sessions remain and
  come back on reconnect) or **removed** (leave the environment: its
  connection closes and its tracked sessions disappear from the dashboard).
- Click **Add and connect** to open the SSH tunnel. The remote OpenCode
  service must be running and the SSH server must allow TCP forwarding
  (`AllowTcpForwarding`, enabled by default).

The app reads the remote `service.json` (over an SSH command, with an SFTP
fallback when command execution is restricted) to get the service port and
password, then creates a local tunnel `127.0.0.1:<port>` → `127.0.0.1:<remote port>`.
All features (chat, permissions, subagents, models, directory browser, SSE) go
through that tunnel.

The SSH host key is verified via `~/.ssh/known_hosts` with automatic first-use
recording (TOFU). The SSH password is stored in the local config file, protected
with `chmod 600`.

#### SSH troubleshooting

- **`Remote service.json not found`**: OpenCode is not running on the remote
  host, or the file is under another `HOME` / `XDG_STATE_HOME`. Check with:
  ```sh
  ssh user@host 'cat ~/.local/state/opencode/service.json'
  ```
  then set the exact path in **Remote service file**.
- **`Remote service.json is empty`**: the service is still starting or the file
  is empty.
- **`Connection refused`**: wrong host/port or no SSH server.
- **`Permission denied`**: wrong key, passphrase, password or user.

Each tracked session belongs to the environment where it was added (local or
SSH). The dashboard shows one section per environment: local first, then SSH
hosts in the order they were added. Session creation and the **Follow** picker
ask for the target environment; the **New** button of a section pre-fills it.

This dialog will host future options.

### Rename a session

Click the **✏** icon at the top right of a card, or **✏ Rename session** in the
side panel of an open session. Type the new title and confirm with **Enter** or
**Rename**. The title is saved in OpenCode (it also appears in the TUI) and the
last-used ordering is unchanged.

### Answer agent questions

When the agent uses the `question` tool, an amber panel appears above the
message box:

- each question shows its title, explanation and options;
- multiple-choice questions use checkboxes, single-choice ones use selection;
- the **Other answer…** field accepts a free-form answer;
- **Answer** submits all answers, **Decline** cancels the request so the agent
  continues without an answer.

If the question comes from a subagent, the parent session also shows as action
required; open the subagent from the right panel to answer it.

### OpenCode Go quotas and model estimates

Click **Plan** in an environment section to open the quota window. It shows,
for each environment, the remaining percentage on the **5-hour**, **weekly**
and **monthly** windows, the reset time, and a link to OpenCode Console.
The same three gauges are shown next to each environment name on the dashboard,
and in the right-hand panel of an open session, with a refresh button and the
last update time. Each gauge is shown on
its own line and displays the remaining percentage **and the time left before
the window resets** (for example `30d 18% · 1 d 02 h left`). Quotas refresh
automatically every minute and when entering a session.

For the local environment, the app first calls the public Go usage endpoint
with the OpenCode Go key found in `account.json` / `auth.json`, then falls back
to the local OpenCode API. This means a valid Go API key is enough; an expired
key is reported explicitly.

The model picker is grouped **by provider**. For `opencode-go`, models are
sorted by **descending request allowance** (the most requests first, unlimited
models at the top) and each row shows comparative **Go** and **Go Plus** bars
over 5 hours, with the approximate number remaining when usage is available.
The estimate table is embedded from <https://opencode.ai/go> (fetched
2026-12-02).

### Pair a phone or tablet

The **Pair** button in the top bar runs:

```sh
opencode pair --remote --yes
```

and displays the one-time connection link as a **QR code**. Scan it with a
phone or tablet to open the OpenCode web app.

- Links are single-use and expire after **5 minutes**; use **Regenerate** to
  create a new one.
- **Copy link** copies the remote URL.
- `--remote` exposes the server through **OpenTunnel** while the link is valid.
  The app shows a warning before generating it.
- Pairing uses the **local** OpenCode service of this machine.
- The `OPENCODE_BIN` environment variable can point to a non-standard OpenCode
  executable.

### Move a task to the background

In an open running session, click **Move to background** (side panel) or
**Background** (next to the send button). The app calls OpenCode's
`/api/session/{id}/background` endpoint, which moves active blocking tools such
as subagents to background observation. A green confirmation appears and the
agent can continue in the same prompt; the background work keeps running and
reports back later.

**Interrupt** remains available to stop the current execution instead.

### Notifications, tray and drafts

- **Settings** has toggles for desktop notifications and the system tray icon.
- Notifications are sent when a session moves to *action required* or finishes.
- Each session keeps its own draft; the card shows a **DRAFT** badge.
- On WSL or a session without a notification/tray host, the app keeps working
  and simply skips the notification.

### Change model

In an open session, click the model name:

- in the conversation header (underlined);
- or in the **Model** row of the side panel.

The picker opens with the current model marked `CURRENT`. The selection is
applied immediately through `POST /api/session/{id}/model`.

## How it works

The app does not start OpenCode: it connects to the **background service**
already used by the TUI.

1. It reads `~/.local/state/opencode/service.json` (or
   `$XDG_STATE_HOME/opencode/service.json`) to get the URL and password.
2. Authentication uses Basic Auth with the `opencode` user.
3. A Tokio engine polls:
   - `GET /api/session`: recent session catalog;
   - `GET /api/session/active`: running sessions;
   - `GET /api/session/{id}`: status, title, model, cumulative tokens;
   - `GET /api/session?parentID={id}`: subagents;
   - `GET /api/session/{id}/message`: history and latest context;
   - `GET /api/session/{id}/permission`: pending permissions;
   - `GET /api/model`: model context limits.
4. A `GET /api/event` SSE stream updates state in real time
   (`session.status`, `session.execution.*`, `session.text.delta`,
   `session.tool.*`, `permission.*`, etc.).
5. Actions use `POST /api/session/{id}/prompt`,
   `POST /api/session/{id}/interrupt` and
   `POST /api/session/{id}/permission/{requestID}/reply`.

### Context computation

The displayed context is based on the last completed assistant message:

```text
input + cache.read + cache.write + output
```

The limit comes from `limit.context` in `/api/model`. Context is refreshed less
often than status (about every 6 s) to limit requests.

### Subagents

Subagents are child sessions (`parentID`). The app walks the parent chain to
count nested subagents too. The counter shows `active / total`.

### Markdown rendering and CLI theme

The chat uses `egui_commonmark` (CommonMark + GFM) for full rendering:
headings, emphasis, nested lists, task lists, tables, quotes, clickable links,
images, syntax-highlighted code blocks and GitHub alerts (`[!NOTE]`,
`[!WARNING]`, etc.).

Appearance and Markdown colors are resolved from the real OpenCode CLI config:

1. read `$XDG_CONFIG_HOME/opencode/cli.json` (or
   `~/.config/opencode/cli.json`);
2. merge `OPENCODE_CLI_CONFIG_CONTENT` over it, as the CLI does;
3. read `theme.name` (default `opencode`) and `theme.mode`
   (`system`, `dark`, `light`);
4. prefer a custom theme in `.opencode/themes/<name>.json` (project), then
   `~/.config/opencode/themes/<name>.json` (global);
5. otherwise use one of the 34 embedded OpenCode themes (`opencode`,
   `tokyonight`, `catppuccin`, `gruvbox`, `dracula`, `nord`, `github`,
   `solarized`, etc.).

`system` mode uses the terminal background published by OpenCode in
`~/.local/state/opencode/latest/tui/system-theme.json` to choose light or dark.
Background, panels, borders, text, accents, links, code backgrounds and syntax
colors follow the resolved theme. Markdown headings use the text color
(limitation of the `egui_commonmark` renderer, which does not expose a color per
element type).

Markdown rendering applies the theme's `markdown.*` colors per element:
headings, bold, italic, inline code and blockquotes. This uses a small local
patch of `egui_commonmark_backend` (in `vendor/`). List bullets and horizontal
rules may still use egui defaults.

The theme follows the OpenCode CLI theme by default. In **Settings → Theme**
you can pick another theme among the embedded themes and the custom themes in
`~/.config/opencode/themes` or `.opencode/themes`. **Follow OpenCode** goes back
to the CLI theme. The **Reload** button rereads `cli.json` without restarting.

The choice is specific to OpenCode Manager; it does not modify the OpenCode CLI
configuration.

Remote sessions whose project directory was deleted (for example temporary
worker sessions under `/tmp`) can still be renamed: the app recreates the
directory over SSH for the duration of the rename, then removes it if it is
still empty.

The embedded themes (`assets/themes.json`) are OpenCode project assets (MIT).

## Configuration and environment variables

Tracked sessions, the last used directory and the UI language are stored in:

```text
~/.config/opencode-manager/config.json
```

Useful environment variables:

| Variable | Purpose |
| --- | --- |
| `OPENCODE_URL` | Override the service URL (e.g. `http://127.0.0.1:49374`). |
| `OPENCODE_PASSWORD` | Basic Auth password when `OPENCODE_URL` is set. |
| `OPENCODE_USERNAME` | Basic Auth user (default: `opencode`). |
| `OPENCODE_SERVICE_FILE` | Alternative path to `service.json`. |
| `OPENCODE_MANAGER_CONFIG_DIR` | Application config directory. |
| `OPENCODE_CLI_CONFIG_CONTENT` | Inline JSON merged over `cli.json` (theme, etc.). |
| `OPENCODE_MANAGER_GL` | `software` or `native`: force the OpenGL renderer. |
| `OPENCODE_MANAGER_BACKEND` | `x11` or `wayland`: force the graphics backend. |

The environment list (`local` + SSH with `host`, `port`, `user`,
authentication method), each tracked session's environment and the last opened
session per environment are saved in
the same file.

## Code structure

```text
src/
  main.rs      entry point, eframe window, --probe mode
  api.rs       OpenCode HTTP client + service discovery
  engine.rs    Tokio runtime, polling, SSE stream, commands
  theme.rs     OpenCode CLI theme and config resolution
  remote.rs    SSH connection, remote service discovery and TCP tunnel
  model.rs     data structures and display helpers
  state.rs     shared state between engine and UI
  config.rs    tracked sessions, directory and language persistence
  i18n.rs      French / English translations
  ui/mod.rs    dashboard, detail view, pickers, chat rendering
vendor/
  egui_commonmark_backend/  local patch for per-element Markdown colors
assets/
  themes.json  embedded OpenCode themes (34 themes)
```

The engine and UI communicate through:

- an `Arc<Mutex<Shared>>` for state (UI reads, engine writes);
- a `tokio::sync::mpsc` channel for commands from the UI to the engine.

## Known limitations

- Chat history is loaded in pages of 150 messages (the most recent ones).
- The session picker catalog contains the 500 most recent sessions; older
  sessions are not listed.
- Context is an estimate based on the last completed assistant message; during
  a turn the value can lag slightly.
- Generic forms (`/api/session/{id}/form`) are not rendered yet; only
  permissions are handled.
- File attachments, skills and slash commands are not exposed in the composer
  (text only).
- The directory browser lists directories but cannot create a new one.
- The model list is the global OpenCode service list; the default model itself
  is resolved by OpenCode for the chosen directory.
- Per-element Markdown colors (headings, `strong`, `emphasis`, quotes) are not
  all exposed by `egui_commonmark`; text, links, code backgrounds and syntax
  highlighting do follow the CLI theme.
- Remote Markdown images are loaded by egui's HTTP loader; local images use
  `file://` or a path resolved by egui.
- The app targets a local or remote (SSH) OpenCode service. It reads the local
  or remote password and only sends it to the configured service through the
  SSH tunnel.
- The SSH connection uses a private key or password. SSH agent, jump hosts and
  keyboard-interactive authentication are not supported yet. The SSH password
  is stored locally (file `chmod 600`).

## Roadmap

- System notifications when a tracked session finishes.
- Drag-and-drop card reordering.
- "Running only" filters and finished-session history.
- Interactive forms and slash command support.
- Embedded PTY terminal.

## License

MIT. The themes embedded in `assets/themes.json` come from the
[OpenCode](https://github.com/anomalyco/opencode) project (MIT).
