//! Provisioning a Windows Steam client inside a compat bottle (macOS).
//!
//! The Mac client cannot download Windows-only games, so Irori installs the
//! real Windows Steam into the configured CrossOver bottle once, then hands
//! bottle games to it. Downloads come from Steam's own CDN with an explicit
//! timeout and size cap; the installer runs silently (`/S`) through the
//! bottle runtime.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use irori_core::process::CommandSpec;

/// Official Windows Steam installer (already in `SECURITY.md`'s Steam
/// domain list).
pub(crate) const INSTALLER_URL: &str =
    "https://cdn.akamai.steamstatic.com/client/installer/SteamSetup.exe";

/// Whole-installer download timeout: a small EXE on a CDN.
const INSTALLER_TIMEOUT: Duration = Duration::from_secs(120);
/// Largest installer Irori will save: SteamSetup.exe is a few megabytes.
const MAX_INSTALLER_BYTES: u64 = 16 * 1024 * 1024;

/// A Windows Steam install inside a bottle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WindowsSteam {
    pub(crate) steam_exe: PathBuf,
    pub(crate) steamapps: PathBuf,
}

/// Where Windows Steam lives in a bottle rooted at `bottle_root`
/// (`<bottles>/<name>`): the 64-bit default location.
pub(crate) fn windows_steam_paths(bottle_root: &Path) -> WindowsSteam {
    let steam = bottle_root.join("drive_c/Program Files (x86)/Steam");
    WindowsSteam {
        steam_exe: steam.join("steam.exe"),
        steamapps: steam.join("steamapps"),
    }
}

/// The installed Windows Steam in a bottle, if any: the 64-bit default
/// location first, then 32-bit Windows'.
pub(crate) fn find_installed_steam(bottle_root: &Path) -> Option<WindowsSteam> {
    let primary = windows_steam_paths(bottle_root);
    if primary.steam_exe.is_file() {
        return Some(primary);
    }
    let alternate = WindowsSteam {
        steam_exe: bottle_root.join("drive_c/Program Files/Steam/steam.exe"),
        steamapps: bottle_root.join("drive_c/Program Files/Steam/steamapps"),
    };
    alternate.steam_exe.is_file().then_some(alternate)
}

/// Silently install Windows Steam: `wine SteamSetup.exe /S` in the bottle
/// prefix. Pure: the caller runs the command.
pub(crate) fn install_command(wine_bin: &Path, prefix: &Path, setup_exe: &Path) -> CommandSpec {
    CommandSpec::new(wine_bin)
        .arg(setup_exe)
        .arg("/S")
        .env("WINEPREFIX", prefix.to_string_lossy())
}

/// Runs the installer command. Split out so tests record instead of
/// spawning Wine.
#[async_trait::async_trait]
pub(crate) trait InstallerRunner: Send + Sync {
    async fn run(&self, command: CommandSpec) -> Result<()>;
}

/// Runs the installer for real.
pub(crate) struct SystemRunner;

#[async_trait::async_trait]
impl InstallerRunner for SystemRunner {
    async fn run(&self, command: CommandSpec) -> Result<()> {
        irori_core::process::run(&command, Default::default()).await?;
        Ok(())
    }
}

/// The bottle root a Windows Steam install belongs to:
/// `<root>/drive_c/Program Files (x86)/Steam/steam.exe` → `<root>`.
pub(crate) fn bottle_root_of(steam_exe: &Path) -> PathBuf {
    steam_exe
        .ancestors()
        .nth(4)
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// Download the installer (timeout + size cap) to `cache_dir`.
async fn download_installer(installer_url: &str, dest: &Path) -> Result<()> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("Could not create {}", parent.display()))?;
    }
    let client = reqwest::Client::builder()
        .timeout(INSTALLER_TIMEOUT)
        .build()
        .context("Could not set up the download")?;
    let bytes = client
        .get(installer_url)
        .send()
        .await
        .context("Could not download Windows Steam")?
        .error_for_status()
        .context("Could not download Windows Steam")?
        .bytes()
        .await
        .context("Could not download Windows Steam")?;
    if bytes.len() as u64 > MAX_INSTALLER_BYTES {
        bail!(
            "Windows Steam's installer is bigger than expected ({} bytes).",
            bytes.len()
        );
    }
    tokio::fs::write(dest, &bytes)
        .await
        .with_context(|| format!("Could not save {}", dest.display()))?;
    Ok(())
}

/// Make sure Windows Steam is installed in the bottle rooted at
/// `bottle_root`, downloading and silently installing it when needed.
/// Never touches the network when the client is already there.
pub(crate) async fn ensure_windows_steam(
    bottle_root: &Path,
    cache_dir: &Path,
    wine_bin: &Path,
    prefix: &Path,
    installer_url: &str,
    runner: &impl InstallerRunner,
) -> Result<WindowsSteam> {
    if !bottle_root.is_dir() {
        let name = bottle_root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        bail!(
            "CrossOver bottle \"{name}\" was not found in {}. Create it in CrossOver first, then install Windows Steam again.",
            bottle_root.display()
        );
    }
    if let Some(installed) = find_installed_steam(bottle_root) {
        return Ok(installed);
    }
    let setup_exe = cache_dir.join("SteamSetup.exe");
    download_installer(installer_url, &setup_exe).await?;
    runner
        .run(install_command(wine_bin, prefix, &setup_exe))
        .await?;
    find_installed_steam(bottle_root)
        .context("Windows Steam did not install: steam.exe is missing from the bottle.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use irori_depot::test_server::{Resp, TestServer};
    use parking_lot::Mutex;

    fn bottle(dir: &Path) -> PathBuf {
        let root = dir.join("Bottles/GameBottle");
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[derive(Default)]
    struct FakeRunner {
        root: Mutex<Option<PathBuf>>,
        ran: Mutex<Vec<CommandSpec>>,
    }

    #[async_trait::async_trait]
    impl InstallerRunner for FakeRunner {
        async fn run(&self, command: CommandSpec) -> anyhow::Result<()> {
            self.ran.lock().push(command);
            // Simulate the installer: Steam.exe appears in the bottle.
            let root = self.root.lock().clone().unwrap();
            let exe = windows_steam_paths(&root).steam_exe;
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(&exe, b"").unwrap();
            Ok(())
        }
    }

    #[test]
    fn bottle_root_of_strips_the_steam_path() {
        assert_eq!(
            bottle_root_of(Path::new(
                "/b/Bottles/G/drive_c/Program Files (x86)/Steam/steam.exe"
            )),
            PathBuf::from("/b/Bottles/G")
        );
        assert_eq!(
            bottle_root_of(Path::new(
                "/b/Bottles/G/drive_c/Program Files/Steam/steam.exe"
            )),
            PathBuf::from("/b/Bottles/G")
        );
    }

    #[test]
    fn bottle_paths_point_at_program_files_x86() {
        let paths = windows_steam_paths(Path::new("/b/Bottles/G"));
        assert_eq!(
            paths.steam_exe,
            PathBuf::from("/b/Bottles/G/drive_c/Program Files (x86)/Steam/steam.exe")
        );
        assert_eq!(
            paths.steamapps,
            PathBuf::from("/b/Bottles/G/drive_c/Program Files (x86)/Steam/steamapps")
        );
    }

    #[tokio::test]
    async fn missing_bottle_dir_errors_with_name_and_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Bottles/Nope");
        let runner = FakeRunner::default();
        let err = ensure_windows_steam(
            &root,
            dir.path(),
            Path::new("/wine"),
            dir.path(),
            "http://127.0.0.1:9/SteamSetup.exe",
            &runner,
        )
        .await
        .unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("Nope"), "names the bottle: {msg}");
        assert!(
            msg.contains(&root.display().to_string()),
            "names the expected path: {msg}"
        );
        assert!(
            runner.ran.lock().is_empty(),
            "never runs the installer for a missing bottle"
        );
    }

    #[tokio::test]
    async fn installed_steam_needs_no_network() {
        let dir = tempfile::tempdir().unwrap();
        let root = bottle(dir.path());
        let paths = windows_steam_paths(&root);
        std::fs::create_dir_all(paths.steam_exe.parent().unwrap()).unwrap();
        std::fs::write(&paths.steam_exe, b"").unwrap();
        // No TestServer: any network attempt fails the test.
        let runner = FakeRunner::default();
        let got = ensure_windows_steam(
            &root,
            dir.path(),
            Path::new("/wine"),
            dir.path(),
            "http://127.0.0.1:9/SteamSetup.exe",
            &runner,
        )
        .await
        .unwrap();
        assert_eq!(got.steam_exe, paths.steam_exe);
        assert!(runner.ran.lock().is_empty(), "installer never runs");
    }

    #[tokio::test]
    async fn downloads_and_silently_installs_then_idempotent() {
        let hits = Arc::new(AtomicUsize::new(0));
        let counting = hits.clone();
        let server = TestServer::start(move |_| {
            counting.fetch_add(1, Ordering::SeqCst);
            Resp::json(serde_json::json!({"ok": true}))
        });
        let dir = tempfile::tempdir().unwrap();
        let root = bottle(dir.path());
        let cache = dir.path().join("cache");
        let runner = FakeRunner {
            root: Mutex::new(Some(root.clone())),
            ran: Mutex::new(Vec::new()),
        };
        let url = format!("{}/SteamSetup.exe", server.base());
        let got =
            ensure_windows_steam(&root, &cache, Path::new("/wine"), dir.path(), &url, &runner)
                .await
                .unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 1, "downloaded once");
        assert!(cache.join("SteamSetup.exe").is_file());
        assert!(got.steam_exe.is_file(), "installer produced steam.exe");
        {
            let ran = runner.ran.lock();
            assert_eq!(ran.len(), 1, "installer ran once");
            let setup = cache.join("SteamSetup.exe");
            assert_eq!(ran[0].program, PathBuf::from("/wine"));
            assert_eq!(
                ran[0].args,
                vec![OsString::from(setup), OsString::from("/S")]
            );
            assert_eq!(
                ran[0].env.get("WINEPREFIX").map(String::as_str),
                Some(dir.path().to_str().unwrap())
            );
        }
        // Second call finds the installed client: no download, no install.
        let again =
            ensure_windows_steam(&root, &cache, Path::new("/wine"), dir.path(), &url, &runner)
                .await
                .unwrap();
        assert_eq!(again.steam_exe, got.steam_exe);
        assert_eq!(hits.load(Ordering::SeqCst), 1, "no second download");
        assert_eq!(runner.ran.lock().len(), 1, "installer ran once total");
    }

    #[test]
    fn silent_install_runs_setup_with_wineprefix() {
        let cmd = install_command(
            Path::new("/w/wine"),
            Path::new("/p"),
            Path::new("/c/SteamSetup.exe"),
        );
        assert_eq!(cmd.program, PathBuf::from("/w/wine"));
        assert_eq!(
            cmd.args,
            vec![OsString::from("/c/SteamSetup.exe"), OsString::from("/S")]
        );
        assert_eq!(cmd.env.get("WINEPREFIX").map(String::as_str), Some("/p"));
    }
}
