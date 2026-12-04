# Windows Steam in a Bottle (macOS) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Download, install, and play Windows-only Steam games on macOS through a real Windows Steam client in a CrossOver/GPTK bottle.

**Architecture:** Extend `store-steam` scanning to treat the bottle's `steamapps` as another install source, provision `SteamSetup.exe` into the bottle on demand, and branch `launch()` to run `steam.exe -applaunch` through the existing `runtime::prepare_launch` Wine composition for bottle games while native games keep the `steam://` handoff.

**Tech Stack:** Rust (1.95+, edition 2024), GPUI Kit UI, `irori-runtime` Wine env composition, `irori-depot`/`reqwest` download with timeout+cap, `TestServer` + `tempfile` offline tests.

**Spec:** `docs/superpowers/specs/2026-12-04-windows-steam-bottle-design.md`

## Global Constraints

- Rust 1.95+, edition 2024; `#![forbid(unsafe_code)]` stays on every protocol/store/depot/secrets crate touched.
- `irori-steam-api` never depends on `irori-core`; stores talk via `DynStore`; no feature-crate-to-feature-crate deps.
- Zero panics outside `#[cfg(test)]`; every network call has timeout and `MAX_*_BYTES` cap; no blocking I/O on the GPUI UI thread; `fs_guard::ensure_deletable` before recursive deletes.
- New user strings in `crates/<crate>/locales/en.json` with intent-based keys and matching `{placeholders}`.
- Tests offline only (`tempfile`, `TestServer`); never `$HOME`, real keyring, or live Steam/network.
- Each task ships as its own PR under the 1,500 added-`*.rs`-lines cap; UI work needs the approved HTML mockup before compiling.

## Review Focus

- Bottle path configured but the CrossOver bottle does not exist → error names the bottle and its expected directory plus the 1-click recovery; test in Task 2.
- Provision re-run with `steam.exe` already present → no download, returns installed state; test in Task 2.
- Launch when bottle Steam was never signed in (no `loginusers.vdf`) → actionable sign-in guidance naming the bottle client, not a Wine backtrace; test in Task 3.
- Owned-but-not-installed Windows-only game on macOS → Install routes to the bottle client, never the Mac client; test in Task 3.
- Game installed in both Mac client and bottle → single library entry, Mac-native wins, no duplicate; test in Task 1.

## File Structure

- `crates/store-steam/src/scan.rs` — add `windows_steam_installs()` (bottle `steamapps` discovery); `installed_apps()` reused unchanged.
- `crates/store-steam/src/lib.rs` — gate installs on the new setting; branch `launch()`/`client_action()` by game location.
- `crates/store-steam/src/compat/provision.rs` — NEW: `SteamSetup.exe` download + silent install + state helpers (pure path fns + one async ensure).
- `crates/store-steam/src/client.rs` — NEW pure `macos_candidates()`-style helper: `bottle_launch_command()` argv builder for `steam.exe -applaunch`.
- `crates/core/src/settings/app.rs` — NEW `iroriWindowsSteamBottle: String` (default `""` = off); per-game override reuses existing `GameSettings::wine_crossover_bottle` / `wine_version`.
- `crates/feature-settings/src/layout.rs` + `crates/*/locales/en.json` — settings UI + strings.
- `crates/feature-manage/src/onboarding/sources.rs`, `accounts/detail.rs` — bottle state cards + 1-click recovery buttons.
- Tests live next to code (`compat/provision/tests.rs` style, `lib.rs` `#[cfg(test)]`, `ui_tests.rs` patterns).

---

### Task 1: Bottle steamapps as a macOS install source

**Files:**
- Modify: `crates/store-steam/src/scan.rs`
- Modify: `crates/store-steam/src/lib.rs` (`steam_installs()`, `publish()` game-location flag)
- Test: `crates/store-steam/src/scan.rs` `#[cfg(test)]`, `crates/store-steam/src/tests.rs`

**Interfaces:**
- Consumes: `installed_apps(installs: &[PathBuf]) -> Vec<InstalledApp>`, `AppSettings::iroriWindowsSteamBottle`, `locations::crossover_bottles_dir(app)` (existing).
- Produces: `scan::windows_steam_installs(app: &AppSettings) -> Vec<PathBuf>`; `Library` gains `bottle_apps: HashSet<String>` (app IDs whose manifest came from the bottle) plus `fn is_bottle_game(&self, app_name: &str) -> bool`; bottle games map through `entries::installed()` with Windows flags (`is_mac_native=false`, `platforms=[Windows]`).

- [ ] **Step 1: Write the failing test** — tempdir CrossOver bottle layout (`Bottles/<name>/drive_c/Program Files (x86)/Steam/steamapps/appmanifest_400.acf` fully-installed Windows game + a Mac `steamapps` with Portal): `windows_steam_installs()` returns the bottle dir only when the setting names the bottle, empty otherwise; merged scan yields one entry per game and the duplicate-installed-in-both fixture yields a single Mac-native entry.
- [ ] **Step 2: Run it** — `cargo test --locked -p irori-steam --profile ci scan::` — Expected: FAIL, function not defined.
- [ ] **Step 3: Implement `windows_steam_installs()` + gate + dedupe** in `scan.rs`/`lib.rs`; map bottle games to Windows-build `GameInfo` via `entries::installed()`.
- [ ] **Step 4: Run full crate suite** — `cargo test --locked -p irori-steam --profile ci` — Expected: PASS (117+ new tests).
- [ ] **Step 5: Commit** — `git commit -m "feat(steam): scan Windows Steam bottle libraries on macOS"`.

### Task 2: Windows Steam provisioning

**Files:**
- Create: `crates/store-steam/src/compat/provision.rs` (+ `#[cfg(test)] mod tests`)
- Modify: `crates/store-steam/src/compat/mod.rs` (module decl)
- Test: inline in `provision.rs`

**Interfaces:**
- Consumes: `AppSettings::iroriWindowsSteamBottle`, `crossover_bottles_dir(app)`; HTTP via workspace client with explicit timeout + cap; installer URL `https://cdn.akamai.steamstatic.com/client/installer/SteamSetup.exe` (already-allowlisted domain; re-verify `SECURITY.md`, no new domain).
- Produces: `pub(crate) async fn ensure_windows_steam(steam_dir: &Path, bottle: &str) -> Result<WindowsSteam>` where `struct WindowsSteam { steam_exe: PathBuf, steamapps: PathBuf }`; `pub(crate) fn windows_steam_paths(bottle_root: &Path) -> WindowsSteam` (pure).

- [ ] **Step 1: Write the failing tests** — (a) missing bottle dir → error names bottle + expected path; (b) `steam.exe` present → no network, returns paths (serve nothing; test fails if any request hits `TestServer`); (c) absent exe → downloads bytes from `TestServer`, writes `SteamSetup.exe` to cache, runs silent install (stub the runner edge: assert command argv `["/S"]`), state flips to installed; (d) Review-Focus re-run idempotency.
- [ ] **Step 2: Run them** — `cargo test --locked -p irori-steam --profile ci provision::` — Expected: FAIL, module not defined.
- [ ] **Step 3: Implement pure path fns first, then `ensure_windows_steam()`** with timeout/cap download to the store cache dir, `/S` silent install through the bottle runtime, `fs_guard`-gated writes only.
- [ ] **Step 4: Run crate suite + clippy** — `cargo test --locked -p irori-steam --profile ci`, `cargo clippy --locked -p irori-steam --all-targets --profile ci -- -D warnings` — Expected: PASS.
- [ ] **Step 5: Commit** — `git commit -m "feat(steam): provision Windows Steam into a compat bottle"`.

### Task 3: Bottle launch path

**Files:**
- Modify: `crates/store-steam/src/lib.rs` (`launch()`, `client_action()`)
- Modify: `crates/store-steam/src/client.rs` (pure `bottle_applaunch_command(steam_exe: &Path, app_id: &str, args: &[String]) -> CommandSpec` argv builder)
- Test: `crates/store-steam/src/tests.rs` (with_layout bottle fixture, `Opener::Recorded`)

**Interfaces:**
- Consumes: Task 1 location flag (bottle vs Mac install), Task 2 `ensure_windows_steam()`, `runtime::prepare_launch(app, game_settings, Target{platform: Windows..}, ctx) -> LaunchEnvironment`, `GameSettings::wine_crossover_bottle`/`wine_version` overrides.
- Produces: launch plans whose command runs bottle `steam.exe -applaunch <id>` (+ user launcher args via `game_args()`), existing `SteamGameWatch` reused on the bottle manifest.

- [ ] **Step 1: Write the failing tests** — (a) bottle-installed game launch records `steam.exe -applaunch <id>` with user args, watch present; (b) Mac-native game still hands `steam://rungameid` (no regression); (c) Review-Focus: missing bottle `loginusers.vdf` → error tells user to sign into the bottle client once; (d) owned-not-installed Windows game → `ClientAction::Install` routes to bottle client command, not Mac `steam://install`.
- [ ] **Step 2: Run them** — `cargo test --locked -p irori-steam --profile ci` — Expected: FAIL on (a), (c), (d).
- [ ] **Step 3: Implement the `launch()`/`client_action()` branch + argv builder**; never fall back to the Mac client for bottle games.
- [ ] **Step 4: Run crate suite + clippy** — Expected: PASS.
- [ ] **Step 5: Commit** — `git commit -m "feat(steam): launch bottle games via Windows Steam"`.

### Task 4: Settings, UI strings, recovery

**Files:**
- Modify: `crates/core/src/settings/app.rs` (`iroriWindowsSteamBottle`), `crates/feature-settings/src/layout.rs`, `crates/feature-manage/src/onboarding/sources.rs`, `accounts/detail.rs`, `crates/store-steam/locales/en.json`, `crates/feature-manage/locales/en.json`
- Test: settings round-trip tests, i18n placeholder tests (existing patterns), `ui_tests.rs` card-state tests
- Prerequisite: HTML mockup (`/tmp/irori-mockup-*.html`, Night/Day + 5 aspect ratios + empty/error/installed states) reviewed before compiling UI

**Interfaces:**
- Consumes: Tasks 1–3 state (bottle found / not found / not provisioned / signed-in-unknown).
- Produces: settings field + search entries, Sources card states, 1-click buttons ("Install Windows Steam" → Task 2 flow; "Open CrossOver to create a bottle" guidance), en.json keys e.g. `manage.sources.windows_steam_*`, `settings.field.windows_steam_bottle.{label,help}`.

- [ ] **Step 1: Build the mockup, get partner approval** (no Rust yet).
- [ ] **Step 2: Write the failing tests** — card-state matrix (off / bottle-missing / unprovisioned / ready), settings serde round-trip with the new key, i18n key/placeholder coverage.
- [ ] **Step 3: Run them** — Expected: FAIL (keys/fields missing).
- [ ] **Step 4: Implement settings + UI + strings**.
- [ ] **Step 5: Run affected suites** — `cargo test --locked -p irori-manage -p irori-settings -p irori-steam --profile ci` + `python3 -m unittest discover -s packaging -p "test_*.py"` if touched — Expected: PASS.
- [ ] **Step 6: Commit** — `git commit -m "feat(steam): Windows Steam bottle settings and recovery UI"`.
