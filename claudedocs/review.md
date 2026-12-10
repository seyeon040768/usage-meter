# Code review — src/ (2026-12-11)

Scope: all of `src/`, checked against `claudedocs/data-sources.md`. Static read only: the app was not run and no tests were executed.

**Summary:** No crashes, unsound `unsafe`, token leaks or blocking network I/O on the UI thread were found. There are two real functional bugs (1 and 2). Items 3 to 9 are lower-severity correctness or UX issues.

---

## 1. [High] Autostart toggled from the tray is undone on the next launch
- **Where:** `src/main.rs:155-159` (tray toggle), `src/main.rs:51-55` (startup sync), `src/main.rs:170-177` (reload sync)
- **Scenario:** The default config has `autostart = false`. The user ticks "Windows 시작 시 실행" in the tray, which writes the Run key, but `config.toml` and `self.config.autostart` stay `false`. At the next login the app starts from the Run key, `main` sees `config.autostart (false) != is_enabled() (true)` and deletes the Run key. Autostart therefore works exactly once. The reverse also happens: unticking in the tray while the config says `true` re-enables it at the next start.
- **Fix:** Pick one source of truth. Either (a) have the tray toggle write `autostart = <on>` into `config.toml`, which hot-reload then applies, or (b) drop the startup and reload syncing and treat the registry as the truth, removing `autostart` from the config. With (a), also set `self.config.autostart = on` right away so a reload that arrives before the write cannot flip it back.

## 2. [Medium] `appearance.theme = "light"` / `"dark"` has no effect
- **Where:** `src/main.rs:59`, `src/main.rs:183-187`. `ThemeMode` is not read anywhere outside `config.rs` (grep).
- **Scenario:** The user sets `theme = "dark"` on a light taskbar, as the default config's comments say they can. The widget still follows `SystemUsesLightTheme`.
- **Fix:** Add a `fn effective_dark(cfg: &Config) -> bool { match cfg.appearance.theme { Auto => !taskbar_is_light(), Light => false, Dark => true } }`. Use it at startup and in `tick()`, and recompute it when a config reload changes `theme`.

## 3. [Medium] A single transient failure blanks Claude (and Codex when there are no session logs)
- **Where:** `src/providers/claude.rs:554`, `src/providers/codex.rs:582`, `src/ui/mod.rs:75-77`
- **Scenario:** One fetch hits a timeout or a 5xx. `ClaudeProvider` returns `UsageSnapshot::error` with no windows, and `set_snapshot` overwrites the last good data. Both bars show "—" until the next successful fetch, at least 30 s later. agy keeps showing its cached values, so the three services behave differently. A Claude 401 is specified as Error, but network errors are not.
- **Fix:** In `UsageWidget::set_snapshot` (or in the poller), when the new snapshot is `Error` with no windows and the previous one had windows, keep the previous windows (with `assume_reset(now)`) and set `Stale { reason }`. Keep 401 / "로그인 필요" as a hard Error if that is intended.

## 4. [Low-Med] The agy cache ignores which model it was taken from, so the wrong numbers can appear after a model change
- **Where:** `src/providers/agy.rs:172-177` (`CacheDto`), `src/providers/agy.rs:228-247` (`cached`)
- **Scenario:** While agy's token is expired (the usual state when agy is not running), the user sets `agy.model = "gemini-…"`. A config change forces a refetch, `cached()` returns the old default model's 5h values, and the bar shows them under the new setting. Likewise, changing `week_model` from `"none"` back to `""` shows "—" until a live fetch, because the cache saved `week: None`.
- **Fix:** Store the resolved model ids (`five_hour_id`, `week_id`) in `CacheDto`. In `cached()`, drop a window whose stored id differs from what the current config resolves to: an empty `model` means "any default", and `"none"` drops the week window. A simpler alternative is to cache every model's quota, keyed by id, plus the server's default and pro ids, and resolve from that.

## 5. [Low] An empty or half-written config during save is applied as all-defaults, including `autostart = false`
- **Where:** `src/config.rs:266-269`, `src/config.rs:294-302`; reload handling in `src/main.rs:170-178`
- **Scenario:** Every struct is `#[serde(default)]`, so `""` or a truncated prefix such as `refresh_secs = 60\n` parses successfully. A writer that truncates and then writes more than 300 ms later (a sync tool, a slow network drive, or the user clearing the file) yields `Config::default()`. That resets `services` and colors and calls `autostart::set_enabled(false)`. The `// Keep the last good settings while the user is mid-edit` path only covers parse errors.
- **Fix:** Skip reloads whose text is empty or whitespace-only. Also consider not letting reload *disable* autostart unless the key `autostart` is present in the file (deserialize into a `toml::Table` first, or use `Option<bool>`).

## 6. [Low] Without the overlay, the window is never resized after a reload changes `scale` or `services`
- **Where:** `src/main.rs:189-191` (resize happens only inside `overlay.update`), `src/ui/mod.rs:64-68`
- **Scenario:** `Overlay::attach` returns `None`, which the code already treats as a supported fallback. The user changes `scale = 1.5` or adds a service. The gpui window keeps its initial size, so the blocks are clipped.
- **Fix:** When `overlay` is `None` and `widget_size` changed, call `window.resize(size)` through `handle.update`.

## 7. [Low] The Codex log fallback can choose an older snapshot over a newer one
- **Where:** `src/providers/codex.rs:604-617`
- **Scenario:** Files are sorted by mtime only *within* a day directory, and days are walked newest first. A session started yesterday and resumed today (its file stays in yesterday's folder, as the comment says) holds newer `rate_limits` than any file in today's folder. If today's folder has any rollout with limits, the older data wins.
- **Fix:** Collect rollout files from the last N day directories (for example 7), sort them all by mtime descending, then take `MAX_LOGS`.

## 8. [Low] The tooltip window can stay on screen after the widget hides
- **Where:** `src/platform/taskbar.rs:561-570` (`SW_HIDE`), `src/ui/mod.rs:289-291` (hover exit is detected only in `render`)
- **Scenario:** The user hovers a block, the tooltip opens (`HWND_TOPMOST`), and a fullscreen app or auto-hide hides the widget. A hidden window gets no hover-change redraw, so `set_hovered(None)` never runs and the topmost tooltip stays over the fullscreen app until the widget is shown and hovered again.
- **Fix:** When `Overlay::update` moves to `visible: false`, also clear hover: for example, have `update` return the visibility and call `handle.update(cx, |w, _, cx| w.set_hovered(None, None, cx))`. This needs a small public `hide_tooltip()` on `UsageWidget`.

## 9. [Low] An unparsable agy response discards the cached fallback
- **Where:** `src/providers/agy.rs:52-54`
- **Scenario:** The endpoint returns 200 with an unexpected shape, or the configured model is missing from `models`. The result is a hard `Error "모델 사용량 없음"`, whereas every other failure path falls back to the cache as `Stale`.
- **Fix:** Route this through the same `cached(...)`-then-Stale branch used for `Err(e)`, with reason "모델 사용량 없음". This interacts with item 4: when the model is missing, the cache should not be shown under it.

---

## Checked and OK (no action)
- **5h/1w mapping:** Claude `five_hour`/`seven_day`, Codex chosen by `limit_window_seconds` (18000/604800) and by `window_minutes*60` in the logs, and agy `model`/`week_model` with the defaults all match the doc. Codex remaining = 100 − used, and agy uses `remainingFraction*100` (a missing fraction is treated as 0, as the API omits zero values).
- **Red threshold:** `remaining_pct < warn_threshold` combined with `floor()` in `percent()` means a red value never reads as the threshold or higher. The threshold is clamped to 0..=100 and NaN is rejected.
- **Secrets:** `HttpError` drops the URL, headers and body. Tokens are never logged or formatted into reasons. No credential store is written (`CredReadW` only). ureq 3 does not forward `Authorization` across redirects by default.
- **Unsafe/Win32:** The `CREDENTIALW` layout matches x64 (the blob pointer is at offset 40), and `CredFree` is called exactly once. `CreateMutexW` plus `GetLastError` are ordered correctly, and `Guard` closes the handle once. The registry buffers are sized correctly, the DWM out-pointers are valid, and the `GetClassNameW` length is clamped.
- **UI thread:** HTTP and file reads run on `background_executor`. The `tick()` work (registry read cached for 1 s, a z-order walk capped at 256, FindWindow) is cheap. `fetch_in_flight` prevents overlapping fetches.
- **Hot-reload races:** Bursts are debounced and only the latest config is applied. A fetch started with the old config is followed by an immediate refetch (`next_fetch_at = 0`) after it completes. Hover state is reset on reload, so stale block indices cannot be used.
- **Panics:** No `unwrap` or indexing on external data was found outside tests. The one `expect` (`format.rs` "never empty") holds.
