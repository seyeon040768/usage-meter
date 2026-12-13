<div align="center">

<img src="docs/images/logo.png" alt="Usage Meter logo" width="96">

# Usage Meter

**See how much of your Claude, Codex and Antigravity (agy) quota is left — right on the Windows 11 taskbar.**

![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?logo=windows11&logoColor=white)
![Rust 2024](https://img.shields.io/badge/Rust-2024_edition-CE422B?logo=rust&logoColor=white)
![gpui](https://img.shields.io/badge/UI-gpui_0.3-6E56CF)
![Installer](https://img.shields.io/badge/installer-Inno_Setup_6-264B99)

[Install](#install) · [Usage](#usage) · [Configuration](#configuration) · [Data sources](#data-sources) · [Troubleshooting](#troubleshooting) · [Development](#development)

<img src="docs/images/taskbar.png" alt="Usage Meter on the Windows 11 taskbar showing Claude, Codex and agy quotas" width="446">

</div>

Usage Meter is a small widget that docks onto the Windows 11 taskbar. For each service it shows how much of the
**5-hour (5h)** and **weekly (1w)** limits remains, as a bar and a percentage, and turns red when you drop below a
threshold (10% by default). No CLI to open, no dashboard to visit: the numbers are always in the corner of your eye.

## Features

- **Three services at a glance**: Claude Code, OpenAI Codex and Antigravity CLI (agy), each with its 5h and 1w window
- **Low-quota warning**: bar and number switch to the warning color below `warn_threshold`
- **Feels native**: fits inside the 48 px taskbar (about 324×44), follows the taskbar's light/dark theme, hides behind fullscreen apps
- **Degrades gracefully**: when a fetch fails, Codex falls back to its local session logs and agy keeps its last good value, both shown dimmed
- **Live configuration**: change settings in the settings app or in `config.toml` and the widget updates without restarting
- **Lightweight resident**: tray icon menu, single instance, optional start with Windows

## Install

### Using the installer (recommended)

1. Run `usage-meter-setup-<version>.exe`. To build it yourself, see [Building the installer](#building-the-installer).
2. Choose whether to **Start with Windows** and whether to **Create a desktop shortcut**, then install.
3. Leave **Launch Usage Meter** checked on the last page and the widget appears on the taskbar.

<img src="docs/images/installer.png" alt="Installer: Select Additional Tasks page" width="598">

- Installs per user into `%LOCALAPPDATA%\Programs\Usage Meter`. **No administrator rights needed.**
- Adds Start menu shortcuts for `Usage Meter` (the widget) and `Usage Meter Settings` (the settings app).
- Running instances are closed automatically before an install or upgrade. To update, run a newer installer over the old one.
- Unattended install: `usage-meter-setup-0.1.0.exe /VERYSILENT /TASKS=autostart`
- The installer is available in English and Korean.

> [!TIP]
> Uninstall from **Settings › Apps › Installed apps › Usage Meter**. This also removes the autostart entry.
> The uninstaller asks whether to delete your settings and cache in `%APPDATA%\usage-meter` (default: keep them).

### Prerequisites

Usage Meter only **reads** the credentials each CLI has already stored. Sign in once with the CLI of every service you want to see:

| Service | What it needs |
|---|---|
| Claude | Signed-in Claude Code (`%USERPROFILE%\.claude\.credentials.json`) |
| Codex | Signed-in Codex CLI (`%USERPROFILE%\.codex\auth.json`) |
| agy | Antigravity CLI installed and signed in (Usage Meter runs `agy usage --json`) |

Services you don't use can be turned off in the settings.

## Usage

### Reading the widget

Each service has a block: its icon on the left, the `5h` bar on top and the `1w` bar below.
In the screenshot at the top, Claude's 5h window (2%) and agy's 1w window (2%) are below the threshold and shown in red,
while Codex (45% / 76%) and agy's 5h window (100%) are in their normal colors.

| State | Shown as |
|---|---|
| Normal | Bar in the service color plus the remaining percentage |
| Low | Remaining below `warn_threshold`: bar and number in the warning color (red by default) |
| Stale | Latest fetch failed, last known value shown with a dimmed icon |
| No data | `—` |

- Top bar (5h): Claude `five_hour`, Codex's 18000-second window, agy's 5h window of `agy.group`.
- Bottom bar (1w): Claude `seven_day`, Codex's 604800-second window, agy's weekly window of `agy.group`.
- A window whose reset time has passed counts as 100%.

### Tray menu

Right-click the Usage Meter icon in the notification area. Menu labels are in Korean:

| Item | Action |
|---|---|
| 설정… (Settings…) | Opens the settings app, or the config file if the app is missing. |
| 지금 새로고침 (Refresh now) | Fetches all services immediately. |
| 설정 파일 열기 (Open config file) | Opens `%APPDATA%\usage-meter\config.toml`. |
| Windows 시작 시 실행 (Start with Windows) | Toggles autostart (HKCU Run key). Same setting as the installer option. |
| 종료 (Quit) | Closes the widget and the tray icon. |

## Configuration

### Settings app

Open it from the tray (**설정…**) or the Start menu (**Usage Meter Settings**). Every option can be edited here;
**저장 (Save)** applies the changes to the running widget immediately. The app's interface is in Korean.

<img src="docs/images/settings.png" alt="Usage Meter settings app" width="562">

> [!NOTE]
> agy's quota comes from `agy usage --json`, which takes about 5 seconds per call. Usage Meter runs it on every agy refresh (default every 3 minutes) on a hidden desktop, so no window appears.

#### Usage analysis tab

The settings app has a second tab, **사용량 분석** (usage analysis). It reads the local session logs of
Claude Code (`~/.claude/projects`) and Codex (`~/.codex/sessions`) and shows:

- **Overview**: tokens and estimated cost for the chosen period, compared with the period of the same length before it;
  daily totals, time-of-day and weekday distribution, and projects.
- **Activity**: each turn is labelled as debugging, feature work, testing, git, exploration, and so on, from the
  prompt's keywords and the tools it used. The one-shot share is the part of edited turns that finished without a
  failed tool call or a repeated edit to the same file.
- **Tools**: tool calls, MCP servers and shell commands (first word), with failure counts.
- **Models**: side-by-side cost, cache hit rate and one-shot share per model.
- **Suggestions**: patterns that look like waste (repeated reads of one file, low cache hits, the most expensive
  models on simple turns, failure loops, very large contexts). Only the premium-model rule states a saving in money.
- **Sessions**: the most recent sessions.

Periods are Today, This week, This month, 7/30/90 days, and All time. **CSV export** and **JSON export** write the
current view to the Downloads folder.

The scan runs only when this tab is opened or **새로고침** is pressed; the widget itself never reads these logs.
Results are cached in `%APPDATA%\usage-meter\analytics-cache.json`, so later scans re-read only changed files.
Costs are estimates at API prices, not subscription charges. Classification and suggestions are heuristics.
agy is not included. Set the display currency and the rate you type in under `[analytics]` in `config.toml`
(`currency = "KRW"`, `usd_rate = 1380.0`); no exchange rate is fetched.

### Claude usage from Claude Code's status line

The Claude usage endpoint rate-limits frequent polling (HTTP 429). Claude Code already receives the same 5-hour and
weekly figures with every reply and passes them to its [status line](https://code.claude.com/docs/en/statusline)
command. Set Usage Meter as that command in `~/.claude/settings.json`:

```json
{
  "statusLine": {
    "type": "command",
    "command": "\"C:/Users/<you>/AppData/Local/Programs/Usage Meter/usage-meter.exe\" --claude-statusline"
  }
}
```

It saves the figures for the widget and shows `<model> · 5h N% · 1w N% 남음` under the Claude Code prompt. While
Claude Code is in use the widget makes no Claude requests; after 15 minutes without a reply it asks the endpoint again.
Usage from claude.ai or another computer appears once that happens. Only Pro, Max and Ultra plans include the figures.

### Config file

Location: `%APPDATA%\usage-meter\config.toml`. On first run a default file is created with a comment for every key.

- Saving the file reloads it after about 300 ms.
- Out-of-range values are clamped to the nearest allowed value.
- A file that fails to parse falls back to defaults at startup; while running, the **last valid config is kept**.

<details>
<summary><b>All configuration keys</b></summary>

#### Top level

| Key | Default | Description |
|---|---|---|
| `warn_threshold` | `10.0` | Remaining percentage below which the warning color is used. `0`–`100`. |
| `services` | `["claude", "codex", "agy"]` | Services to show, left to right. Leave one out to hide it. Duplicates are ignored. |
| `autostart` | `false` | Start with Windows. Same setting as the tray item. |

Changing `[refresh]`, `services` or `[agy]` triggers an immediate refresh.

#### `[refresh]`

| Key | Default | Description |
|---|---|---|
| `claude` | `180` | Seconds between Claude fetches. Minimum `30`. Polling every minute gets rate-limited (429). |
| `codex` | `180` | Seconds between Codex fetches. Minimum `30`. |
| `agy` | `180` | Seconds between agy fetches. Minimum `30`. Each one runs `agy usage` (about 5 s). |

#### `[appearance]`

| Key | Default | Description |
|---|---|---|
| `theme` | `"auto"` | `"auto"` follows the taskbar; `"light"` / `"dark"` force a theme. |
| `claude_color` | `"#D97757"` | Claude bar color (`#RRGGBB`; invalid values fall back to the default). |
| `codex_color` | `"#10A37F"` | Codex bar color. |
| `agy_color` | `"#4285F4"` | agy bar color. |
| `warn_color` | `"#E5484D"` | Warning color. |
| `scale` | `1.0` | Extra scale on top of Windows display scaling. `0.75`–`1.5`. |
| `show_window_labels` | `true` | Show the "5h" / "1w" labels next to the bars. |

#### `[placement]`

| Key | Default | Description |
|---|---|---|
| `offset_x` | `8` | Gap in logical pixels between the widget's right edge and the notification area. Increase it to move the widget left if it overlaps taskbar buttons. |
| `hide_on_fullscreen` | `true` | Hide while a fullscreen app is in the foreground. |

#### `[agy]`

| Key | Default | Description |
|---|---|---|
| `group` | `"gemini"` | Quota group for both bars: `"gemini"` (Gemini models) or `"claude-gpt"` (Claude and GPT models, which agy also offers). Each group has its own 5h and weekly limits. |

</details>

## Data sources

> [!WARNING]
> Claude and Codex use **unofficial, undocumented endpoints**. They can change or stop working without notice.

Credentials are read only. Tokens are never logged and never written to another app's credential store.

| Service | Credentials | Endpoint | On failure |
|---|---|---|---|
| Claude | Claude Code's status line (see below), else `.claude\.credentials.json` (`claudeAiOauth.accessToken`) | `api.anthropic.com/api/oauth/usage`, only when the status line data is over 15 minutes old | Shows an error; on 401, "Claude Code 로그인 필요" (sign-in required); on 429, waits 2 → 30 minutes before asking again. |
| Codex | `.codex\auth.json` (`tokens.access_token`, `tokens.account_id`) | `chatgpt.com/backend-api/wham/usage` | Reads the newest rollout log in `.codex\sessions\` and marks it stale. |
| agy | None: runs the official `agy usage --json` command | — | Shows the last good value from `agy-cache.json`, dimmed. |

## Troubleshooting

| Symptom | Fix |
|---|---|
| Widget is not visible | It hides behind fullscreen apps (`hide_on_fullscreen`). Try adjusting `offset_x`. On unusual taskbar layouts it may behave like a regular popup window (log: "overlay styling unavailable"). |
| Widget overlaps taskbar buttons | Increase `offset_x` to move it left. |
| Config changes have no effect | Make sure you are editing the file opened by the tray's **설정 파일 열기**. A TOML syntax error is ignored until you fix it, then it applies automatically. |
| Claude shows "로그인 필요" | Run Claude Code once to refresh its token. |
| Codex is stale | Run the Codex CLI to refresh its session. |
| agy is dimmed | agy could not be run or answered. Check that `agy` is on PATH and signed in, then refresh. |
| A second launch exits immediately | Single-instance guard. Quit the running instance from the tray first. |
| Deleted config file is not recreated | It is not recreated while running; the next launch writes a fresh default. |

## Development

### Project layout

```
usage-meter/
├─ src/                  Widget (usage-meter.exe)
│  ├─ providers/         Claude, Codex and agy usage fetchers
│  ├─ platform/          Taskbar overlay, theme, autostart, single instance
│  ├─ ui/                Bars and tooltip rendering (gpui)
│  └─ tray.rs            Tray icon and menu
├─ crates/core/          Shared config and model (usage-meter-core)
├─ crates/analytics/     Session-log token analysis for the settings app (usage-meter-analytics)
├─ crates/settings/      Settings app (usage-meter-settings.exe, gpui-kit)
├─ installer/            Inno Setup script
├─ scripts/              Installer build, icon generation
└─ assets/               Service icons (SVG), app icon (app.ico)
```

### Build

The Rust toolchain is pinned in `rust-toolchain.toml` (1.100.1); `rustup` installs it on the first build.

```powershell
cargo build --release --workspace   # target\release\usage-meter.exe and usage-meter-settings.exe
cargo test --workspace
```

Keep both executables in the same folder so the tray's **설정…** item can find the settings app.
Release builds have no console window; use a debug build (`cargo run`) to see logs.

### Building the installer

Requires [Inno Setup 6](https://jrsoftware.org/isinfo.php).

```powershell
winget install JRSoftware.InnoSetup
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
# -> dist\usage-meter-setup-<version>.exe
```

The script builds the release binaries and compiles `installer\usage-meter.iss` with the version from `Cargo.toml`.
Pass `-SkipBuild` if the binaries are already built. After changing the app icon, regenerate `assets\app.ico`
with `python scripts\make-icon.py` (requires Pillow).

The installer applies the autostart choice by running `usage-meter.exe --set-autostart on|off`, which updates both
`autostart` in `config.toml` and the Run key, then exits without a UI. Writing only the Run key would not stick: the widget
syncs the Run key to the config file on startup.

### Environment variables

| Variable | Description |
|---|---|
| `USAGE_METER_LOG` | `tracing` filter. Default `usage_meter=info`, e.g. `usage_meter=debug`. |
| `USAGE_METER_DEMO=1` | Debug builds only. Shows fixed sample data without credentials or network. |

```powershell
$env:USAGE_METER_DEMO = "1"; $env:USAGE_METER_LOG = "usage_meter=debug"
cargo run
```
