# Windows-only Steam games on macOS via a compat bottle

Date: 2026-12-04. Status: proposed, awaiting approval.
Approach picked by partner: **A — Windows Steam in a CrossOver / GPTK bottle**.

## Intent and why

macOS Steam enforces a platform check twice: it will not *download* a
Windows-only game and it cannot *launch* one, so those games are invisible
to Irori today even when the user owns them and has a working compat
runtime. Depot-direct downloading (approach B) was rejected by the partner:
Stub-wrapped games would not boot and Steam would never see them playing —
no DRM validation, no friends presence, no Steam playtime or achievements.
The goal is genuine Steam play on the Mac: click Play on a Windows-only
game and have *Steam itself* run it, with DRM, status, hours, and
achievements all real.

## Goals

1. Download and play Windows-only Steam games on macOS with the Windows
   Steam client running in a compat bottle (CrossOver bottle or plain Wine
   prefix driven by GPTK / CrossOver Wine).
2. 1-click by default: auto-pick the already-installed runtime and bottle,
   pre-select prefix paths; every failure explains itself in plain language
   with a direct 1-click recovery button next to it.
3. Library parity: bottle-installed games appear next to Mac Steam games,
   badged as Windows builds, with playtime and art.
4. Zero regression for native Mac Steam handoff and for Linux / Windows.

## Non-goals

- No Proton on macOS (unsupported; `HostPlatform::Mac` allows Wine,
  CrossOver, Toolkit only).
- No auto-creating CrossOver bottles: the user creates the bottle in
  CrossOver first (existing `wine_crossover_bottle` precedent), Irori
  points at it. Plain-prefix + GPTK may be auto-created by Irori where it
  already owns prefix creation — builder to confirm and keep the UX
  identical either way.
- No depot-direct fallback in v1; no auto-switching *inside* the bottle in
  v1 (launch as whoever Windows Steam is logged in as).
- No Linux / Windows behavior change.

## Anti-goals

- A second-class library where bottle games silently lose achievements,
  presence, or DRM.
- Breaking the existing mac-client handoff for native games.
- Any web engine, polling loop, UI-thread I/O, or new network domain
  without a `SECURITY.md` update in the same PR.

## Constraints (repo rules that bind this design)

- Rust 1.95+, edition 2024. `#![forbid(unsafe_code)]` stays on every
  protocol / store / depot / secrets crate touched.
- Layering: `irori-steam-api` never depends on `irori-core`; `irori-services`
  talks to stores via `DynStore`; new compat code lives in
  `crates/store-steam/src/compat/` + `crates/runtime` + `crates/engines`.
- Zero panics outside tests; timeouts and byte caps on all network calls;
  no blocking I/O on the GPUI UI thread; `fs_guard::ensure_deletable`
  before any recursive delete.
- New user strings go in `crates/<crate>/locales/en.json` with intent-based
  keys and matching `{placeholders}`; i18n tests enforce this.
- Offline tests only (`tempfile`, `TestServer`); never `$HOME`, real
  keyring, or live Steam. PRs stay under 1,500 added `*.rs` lines, so this
  ships as stacked PRs (slices below).
- Visual changes need an `Irori Night/Day` HTML mockup with 16:9, 21:9,
  16:10, 32:9, and narrow viewports approved *before* the UI PR compiles.

## Approaches

- **A. Windows Steam in a bottle (picked).** Real Windows Steam client under
  CrossOver/GPTK downloads (no platform check — it believes it is Windows),
  launches (`steam.exe -applaunch <id>` through the bottle runtime), and
  owns DRM, presence, playtime, achievements. Cost: heaviest build (bottle
  lifecycle, provision, scan, launch), client can be finicky under Wine.
  Only approach with zero per-game DRM asterisks — the partner's bar.
- **B. Depot-direct + Irori launch (rejected).** DRM-free games only,
  silent on Steam. Fails the stated goal.
- **C. Bless via the Mac client (rejected).** macOS Steam has no compat
  path, so `rungameid` on a Windows appid refuses no matter whose files
  are on disk. Dead end, verified against the client's URL vocabulary.
- **D. Auto-create CrossOver bottles via CLI (rejected for v1).**
  CrossOver bottle creation is GUI/licensed; keep the existing
  create-in-CrossOver-first precedent.

## How it gets built

1. **Provision.** New app setting (name TBD by builder, e.g.
   `iroriWindowsSteamBottle`: CrossOver bottle name, empty = off) plus
   reuse of the existing per-game Wine settings for overrides. 1-click
   "Install Windows Steam": fetch the official `SteamSetup.exe` from
   `cdn.akamai.steamstatic.com` (already in `SECURITY.md`'s Steam domain
   list — builder to re-verify, no new domain expected), HTTPS + size
   sanity at minimum (installer carries no published checksum; builder to
   document the chosen verification), run `SteamSetup.exe /S` in the
   bottle. Installed state = `steam.exe` present in the bottle's
   `.../drive_c/Program Files (x86)/Steam`.
2. **Auth.** The user signs into Windows Steam once in its own login UI
   inside the bottle. Irori never sees the password (sign-in boundary).
3. **Scan.** Append the bottle's `steamapps` dir as an install source on
   macOS when enabled, reusing `scan::installed_apps` (mirrors the Linux
   multi-install precedent). Entries marked Windows builds
   (`is_mac_native = false`, `platforms = [Windows]`), same manifest /
   `StateFlags` / tool-filter logic, same art pipeline.
4. **Launch.** New branch in `store-steam` `launch()`: bottle-resolved
   games run `steam.exe -applaunch <id>` composed through
   `runtime::prepare_launch` with the bottle's Wine/GPTK + prefix (the
   GOG-on-Mac pattern). Native games keep the `steam://rungameid`
   handoff untouched. Reuse the manifest `watch` for the playing state.
5. **Install/remove.** Stay handed to the owning client (`NOT_MANAGED`
   holds): route `Install/Uninstall/Verify` links by game location (Mac
   client vs bottle client). Not-owned Windows games stay installable
   through the bottle client.
6. **UI.** Library + Sources show bottle games with a Windows badge; bottle
   path and tool choice under progressive disclosure; settings-search
   entries; 1-click recoveries ("Install Windows Steam", "Open CrossOver
   to create a bottle"). Mockup approved before the UI PR.

## Slices (stacked PRs)

- P1: bottle `steamapps` as a macOS install source (read-only + tests).
- P2: Windows Steam provisioning (+ tests, incl. installer verification).
- P3: bottle launch path + watch (+ tests).
- P4: UI / settings / i18n + recoveries (mockup first).
- Follow-up, not this project: auto-switch *inside* the bottle
  (`AutoLoginUser` write path already exists for real-registry Windows;
  verify `reg.exe` under Wine and the bottle loginusers format).

## Left to the builder

- Exact setting key names/placement (global + per-game override shape).
- `SteamSetup.exe` verification method and failure strings.
- `-applaunch` vs `steam://install` argument details under Wine.
- Default pick order: CrossOver bottle vs plain-prefix GPTK.
- Watch edge cases for bottle manifests; multi-account owners map.
- The HTML mockup and its approval thread.

## Builder check (self-review, no subagent tool available)

Read back as the implementing builder: the seams are all existing
patterns (multi-install scan, GOG-style compat launch, compat-module
splices with backups, settings + en.json + UI tests), the slices are
each independently testable offline, and the only partner-level
decisions (approach A, no auto-create-bottles, no depot fallback) are
settled above. No open questions that change what gets built.
