# Data sources (verified 2026-12-11)

All endpoints are unofficial. Never log tokens. Never write to another app's credential store.
Redacted sample responses: `tests/fixtures/`.

## Claude
- Token: `%USERPROFILE%\.claude\.credentials.json` → `claudeAiOauth.accessToken` (also `expiresAt` ms).
- `GET https://api.anthropic.com/api/oauth/usage`
  headers: `Authorization: Bearer <t>`, `anthropic-beta: oauth-2025-04-20`, `User-Agent: usage-meter/<ver>`
- `five_hour.utilization` / `seven_day.utilization` = **used %** (0-100). `resets_at` RFC 3339.
- Expired token → 401: report Error "Claude Code 로그인 필요" (Claude Code refreshes it itself when used).

## Codex
- Token: `%USERPROFILE%\.codex\auth.json` → `tokens.access_token`, `tokens.account_id`.
- `GET https://chatgpt.com/backend-api/wham/usage`
  headers: `Authorization: Bearer <t>`, `ChatGPT-Account-Id: <account_id>`, `User-Agent`, `Accept: application/json`
- `rate_limit.primary_window` (18000 s = 5h) / `secondary_window` (604800 s = 1w): `used_percent`, `reset_at` (unix s).
  Pick windows by `limit_window_seconds`, not by name.
- Fallback when HTTP fails: newest `%USERPROFILE%\.codex\sessions\YYYY\MM\DD\rollout-*.jsonl`, last line containing
  `"rate_limits"` → `payload.rate_limits.primary|secondary` (`used_percent`, `window_minutes`, `resets_at`). Status = Stale.

## agy (Antigravity CLI)
- Token: Windows Credential Manager, generic credential target `gemini:antigravity`, UTF-8 JSON blob
  `{"token":{"access_token","refresh_token","expiry"(RFC3339),"expires_in"},...}`. Read with `CredReadW` only.
- `POST https://daily-cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels`, body `{}`
  headers: `Authorization: Bearer <t>`, `Content-Type: application/json`,
  **`User-Agent: antigravity/1.5.27 windows/amd64`** (other UAs → 403).
- Response: `models.<id>.quotaInfo.remainingFraction` (0..1, **remaining**) + `resetTime` (RFC 3339; absent = no limit),
  `defaultAgentModelId`, `tieredModelIds.pro[0]`.
- Observed: Claude-family models reset within ~5h; Gemini family resets in days (weekly-like).
- Access token lasts ~1h; agy refreshes it only while running. We do **not** refresh it ourselves
  (would require agy's embedded OAuth client secret). When expired (401 or `expiry` past):
  return the last good snapshot with `Stale`, applying `UsageWindow::assume_reset(now)` so passed reset times show 100%.
  Persist the last good agy snapshot to `%APPDATA%\usage-meter\agy-cache.json` so it survives restarts.
- Local language-server (`~/.gemini/antigravity/daemon/hub_*.json`) exists only while the IDE runs — not used.

## Display mapping
| Service | top bar (5h) | bottom bar (1w) |
|---|---|---|
| Claude | five_hour | seven_day |
| Codex | window with 18000 s | window with 604800 s |
| agy | `agy.model` (default `defaultAgentModelId`) | `agy.week_model` (default `tieredModelIds.pro[0]`, "none" → '—') |
