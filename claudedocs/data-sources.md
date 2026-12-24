# Data sources (verified 2026-12-11)

All endpoints are unofficial. Never log tokens. Never write to another app's credential store.
Redacted sample responses: `tests/fixtures/`.

## Claude
- First choice: Claude Code's status line (documented: https://code.claude.com/docs/en/statusline).
  `statusLine.command` = `usage-meter.exe --claude-statusline`. Claude Code runs it after each reply with JSON on stdin;
  for Pro/Max/Ultra it holds `rate_limits.five_hour` / `seven_day`: `used_percentage` (0-100), `resets_at` (unix s),
  present only after the session's first reply; a window is dropped once it resets. `providers/claude_statusline.rs`
  saves them to `%APPDATA%\usage-meter\claude-statusline.json` (a dropped window keeps its saved value, which reads
  as reset) and prints `<model> · 5h N% · 1w N% 남음`. No request is made, so it is never rate-limited.
- The widget uses that file while it is at most 15 min old; otherwise it asks the endpoint below.
- Token: `%USERPROFILE%\.claude\.credentials.json` → `claudeAiOauth.accessToken` (also `expiresAt` ms).
- `GET https://api.anthropic.com/api/oauth/usage`
  headers: `Authorization: Bearer <t>`, `anthropic-beta: oauth-2025-04-20`, `User-Agent: usage-meter/<ver>`
- `five_hour.utilization` / `seven_day.utilization` = **used %** (0-100). `resets_at` RFC 3339.
- Expired token → 401: report Error "Claude Code 로그인 필요" (Claude Code refreshes it itself when used).
- Rate limited → 429 (no `Retry-After`). Polling every 60 s kept it limited (default is now 180 s), so after a 429 the provider skips
  requests for 2 min, doubling per further 429 up to 30 min; a success resets it. The bar shows the last values dimmed.

## Codex
- Token: `%USERPROFILE%\.codex\auth.json` → `tokens.access_token`, `tokens.account_id`.
- `GET https://chatgpt.com/backend-api/wham/usage`
  headers: `Authorization: Bearer <t>`, `ChatGPT-Account-Id: <account_id>`, `User-Agent`, `Accept: application/json`
- `rate_limit.primary_window` (18000 s = 5h) / `secondary_window` (604800 s = 1w): `used_percent`, `reset_at` (unix s).
  Pick windows by `limit_window_seconds`, not by name.
- Fallback when HTTP fails: newest `%USERPROFILE%\.codex\sessions\YYYY\MM\DD\rollout-*.jsonl`, last line containing
  `"rate_limits"` → `payload.rate_limits.primary|secondary` (`used_percent`, `window_minutes`, `resets_at`). Status = Stale.

## agy (Antigravity CLI)
- Command: `agy usage --json` (official CLI; no token is read or sent by us). Output is one JSON object:
  `command.data.groups[]` with `name` ("Gemini Models" → `gemini`, "Claude and GPT models" → `claude-gpt`)
  and `buckets[]` with `window` ("5h" | "weekly"), `remaining_fraction` (0..1, **remaining**; omitted = 0),
  `reset_time` (RFC 3339; absent = not limited).
- Takes about 4–6 s per call on the dev machine. Run by `providers/hidden.rs` with a 30 s timeout:
  - on a desktop of its own that is never shown, so no window of agy or its children can appear
    (with only `CREATE_NO_WINDOW`, a window flashed now and then; agy starts an updater and MCP servers);
  - inside a kill-on-close job object, so nothing it started outlives the run;
  - with `AGY_CLI_DISABLE_AUTO_UPDATE=true` (also used by token-monitor) and a fresh empty temp folder as cwd;
  - only if Credential Manager holds `gemini:antigravity-unified` (seen since 2026-12-25) or the older
    `gemini:antigravity`; otherwise "agy 로그인 필요", so a signed-out agy
    never opens a browser to sign in.
- The widget shows the group chosen by `[agy] group` (default `gemini`; `claude-gpt` is the Claude and GPT group agy also offers): 5h bar = group's `5h`, 1w bar = its `weekly`.
- Failure (agy missing, timeout, unparsable output): last good values from `%APPDATA%\usage-meter\agy-cache.json`,
  shown `Stale` with `assume_reset(now)`; with no cache, an error. The cache keeps both groups, so changing `group` works offline.
- Verified 2026-12-14: `agy usage` renews an expired token itself (and writes it back to Credential Manager).
- Removed: the earlier `fetchAvailableModels` call with a spoofed User-Agent and the direct Credential Manager read
  (unofficial; terms-of-service risk).
- Local language-server (`~/.gemini/antigravity/daemon/hub_*.json`) exists only while the IDE runs — not used.

## Local session logs (usage analysis tab only)
Read only when the settings window's "사용량 분석" tab is opened or "새로고침" is pressed. Never by the widget.
Cache: `%APPDATA%\usage-meter\analytics-cache.json` (per-file records; a file is re-read only if size or mtime changed).
- Claude: `~/.claude/projects/**/*.jsonl`. `type == "assistant"` lines, `message.usage` (`input_tokens`, `output_tokens`,
  `cache_read_input_tokens`, `cache_creation_input_tokens`), `message.model`, `message.id`, `sessionId`, `cwd`, `timestamp`.
  A streamed call is logged once per chunk → deduplicated by `message.id`, keeping the copy with the most output tokens.
- Codex: `~/.codex/sessions/**/rollout-*.jsonl`. `session_meta` (id, cwd), `turn_context` (model),
  `event_msg` / `token_count` `info.last_token_usage`. `input_tokens` includes `cached_input_tokens` → subtracted.
  Events whose `total_token_usage.total_tokens` repeats are not new calls.
- Turns: `response_item` `message` with `role: "user"` starts a turn; text starting with `<` or `# AGENTS.md` is
  injected context and is skipped.
- Tools: `response_item` `function_call` (name, namespace, `arguments`) and `custom_tool_call` (name, `input`).
  They are attached to the next `token_count` record. These logs do not report failures, so no Codex call is marked failed.
- Turns: a `user` line with text (not `isMeta`, not a tool result) starts a new turn; its text is classified
  by keywords and only the resulting intent is kept.
- Tools: `assistant.message.content[]` `tool_use` blocks (`name`, and the first of `command`, `file_path`, `path`,
  `pattern`, `url`, cut to 80 chars). A `user` `tool_result` with `is_error: true` marks its call failed.
  Tool calls are counted once per call id, so a call logged in several streamed chunks is not counted twice.
- Not used: agy (no plain-text token log; SQLite/protobuf under `~/.gemini/antigravity`).
- Prices are estimates at API rates (`crates/analytics/src/pricing.rs`); cache-write price assumed 1.25× input.
- Verified against a Python re-implementation on the same snapshot: per-message Claude dedupe identical; Codex totals identical.

## Analysis rules (pure functions, `crates/analytics`)
- Activity (`classify.rs`): prompt keywords first (English whole words, Korean substrings), then the tools.
  Debugging keywords win; edits pick refactor/feature/testing/coding; shell commands containing `test`, `git `,
  `build`/`deploy` pick those; no tools → conversation; read-only tools → exploration.
- One-shot: a turn that edited files, had no failed tool call and did not edit the same file twice.
- Periods (`period.rs`): calendar presets start at local midnight; a day count is exact. The comparison window is
  the same length immediately before the period.
- Suggestions (`optimize.rs`): thresholds are constants at the top of the file. The premium-model saving is the
  cost difference against `claude-sonnet-5-5` for the same tokens, only for Opus and Fable calls in exploration,
  git, conversation and build turns.
- Money (`money.rs`): USD estimates × `usd_rate` from `[analytics]`. Export (`export.rs`) writes CSV or JSON;
  text cells that start with `= + - @` get a leading `'` so spreadsheets do not run them as formulas.

## Display mapping
| Service | top bar (5h) | bottom bar (1w) |
|---|---|---|
| Claude | five_hour | seven_day |
| Codex | window with 18000 s | window with 604800 s |
| agy | `5h` bucket of `[agy] group` | `weekly` bucket of `[agy] group` |
