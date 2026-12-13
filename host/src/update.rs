//! Host updates from the latest GitHub release.
//!
//! macOS: downloads `yansi-host-<v>-macos-arm64.tar.gz`, checks it against the release's
//! `SHA256SUMS.txt`, puts the new binary into the running `Yansi Host.app`, signs the bundle again
//! with this Mac's own signing identity (the one `install_host.sh` made, so Screen Recording and
//! Accessibility stay granted) and restarts in place (same PID, launchd keeps tracking it).
//! Other systems: opens the release page.
//!
//! A quiet check runs 1 minute after start and then every 6 hours. With "Install updates
//! automatically" on, an update is installed when no device is connected.

use crate::state::{log, HostState};
use anyhow::{anyhow, Context, Result};
#[cfg(target_os = "macos")]
use anyhow::bail;
#[cfg(target_os = "macos")]
use std::io::{Read, Write};
#[cfg(target_os = "macos")]
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const REPO: &str = "serdevir91/yansi";
const UA: &str = concat!("yansi-host-updater/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct Release {
    pub version: String,
    pub page: String,
    /// macOS host tarball.
    pub mac_url: Option<String>,
    pub sums_url: Option<String>,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum State {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    /// Step being done (download percent or "Installing").
    Installing(String),
    Failed(String),
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static HOST: OnceLock<Arc<HostState>> = OnceLock::new();

fn cell() -> &'static Mutex<State> {
    STATE.get_or_init(Default::default)
}

pub fn get() -> State {
    cell().lock().unwrap().clone()
}

fn set(s: State) {
    *cell().lock().unwrap() = s;
    if let Some(h) = HOST.get() {
        h.notify();
    }
}

pub fn busy() -> bool {
    matches!(get(), State::Checking | State::Installing(_))
}

/// Whether this build can install updates itself (else the button opens the release page).
pub const SELF_INSTALL: bool = cfg!(target_os = "macos");

/// Start the periodic background check.
pub fn start(state: Arc<HostState>) {
    let _ = HOST.set(state.clone());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(60));
        loop {
            if !busy() {
                match check_now() {
                    Ok(Some(r)) => {
                        let auto = state.settings.lock().unwrap().auto_update;
                        let idle = state.status.lock().unwrap().session.is_none();
                        log(format!("update {} available", r.version));
                        if auto && idle && SELF_INSTALL {
                            install(r);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => log(format!("update check: {e:#}")),
                }
            }
            std::thread::sleep(Duration::from_secs(6 * 3600));
        }
    });
}

/// Check now from the UI (errors are shown).
pub fn check() {
    if busy() {
        return;
    }
    std::thread::spawn(|| {
        if let Err(e) = check_now() {
            set(State::Failed(format!("{e:#}")));
        }
    });
}

fn check_now() -> Result<Option<Release>> {
    set(State::Checking);
    let r = match latest() {
        Ok(r) => r,
        Err(e) => {
            set(State::Idle);
            return Err(e);
        }
    };
    if newer(&r.version, env!("CARGO_PKG_VERSION")) {
        set(State::Available(r.clone()));
        Ok(Some(r))
    } else {
        set(State::UpToDate);
        Ok(None)
    }
}

/// Install the release (macOS) or open its page.
pub fn install(r: Release) {
    if !SELF_INSTALL || r.mac_url.is_none() {
        open_url(&r.page);
        return;
    }
    if matches!(get(), State::Installing(_)) {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        set(State::Installing("Downloading…".into()));
        std::thread::spawn(move || match install_mac(&r) {
            Ok(()) => {
                log(format!("updated to {}, restarting", r.version));
                std::thread::sleep(Duration::from_millis(300));
                restart_same_args();
            }
            Err(e) => {
                log(format!("update failed: {e:#}"));
                set(State::Failed(format!("{e:#}")));
            }
        });
    }
}

#[cfg(target_os = "macos")]
fn restart_same_args() -> ! {
    use std::os::unix::process::CommandExt;
    crate::platform::ipc::cleanup();
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("yansi-host"));
    let err = std::process::Command::new(exe).args(std::env::args_os().skip(1)).exec();
    eprintln!("restart failed: {err}");
    std::process::exit(1);
}

#[cfg(target_os = "macos")]
fn install_mac(r: &Release) -> Result<()> {
    let exe = std::env::current_exe().context("cannot find the running program")?;
    let exe = exe.canonicalize().unwrap_or(exe);
    let app = exe.ancestors().nth(3).map(Path::to_path_buf).unwrap_or_default();
    if app.extension().and_then(|e| e.to_str()) != Some("app") {
        bail!("not running from Yansi Host.app; update with scripts/install_host.sh");
    }
    let sign = crate::platform::sys::data_dir().join("signing");
    let (identity, kcpass, keychain) = (sign.join("identity"), sign.join("kcpass"), sign.join("yansi.keychain-db"));
    for f in [&identity, &kcpass, &keychain] {
        if !f.exists() {
            bail!("signing identity missing ({}); update with scripts/install_host.sh", f.display());
        }
    }

    let tmp = std::env::temp_dir().join(format!("yansi-host-update-{}", r.version));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    let name = format!("yansi-host-{}-macos-arm64", r.version);
    let tarball = tmp.join(format!("{name}.tar.gz"));
    download(r.mac_url.as_deref().unwrap(), &tarball)?;

    // Checksum from the release (required).
    let sums_url = r.sums_url.as_deref().ok_or_else(|| anyhow!("release has no SHA256SUMS.txt"))?;
    let sums = ureq::get(sums_url).header("User-Agent", UA).call()?.body_mut().read_to_string()?;
    let want = sums
        .lines()
        .find_map(|l| {
            let mut p = l.split_whitespace();
            let (h, f) = (p.next()?, p.next()?);
            (f.trim_start_matches('*') == format!("{name}.tar.gz")).then(|| h.to_lowercase())
        })
        .ok_or_else(|| anyhow!("{name}.tar.gz is not in SHA256SUMS.txt"))?;
    let got = run_out("/usr/bin/shasum", &["-a", "256", &tarball.to_string_lossy()])?;
    if got.split_whitespace().next().unwrap_or("") != want {
        bail!("download is damaged (checksum mismatch)");
    }

    set(State::Installing("Installing…".into()));
    run("/usr/bin/tar", &["xzf", &tarball.to_string_lossy(), "-C", &tmp.to_string_lossy()])?;
    let new_bin = tmp.join(&name).join("yansi-host");
    let _ = run("/usr/bin/xattr", &["-c", &new_bin.to_string_lossy()]);
    let v = run_out(&new_bin.to_string_lossy(), &["--version"])?;
    if !v.contains(&r.version) {
        bail!("downloaded program reports '{}', expected {}", v.trim(), r.version);
    }

    // Swap the binary and version. Backups stay outside the bundle (anything extra inside it
    // breaks codesign); the staged copy sits next to the binary so the rename is atomic.
    let plist = app.join("Contents/Info.plist");
    let (old_bin, old_plist) = (tmp.join("yansi-host.old"), tmp.join("Info.plist.old"));
    std::fs::copy(&exe, &old_bin).context("cannot back up the current program")?;
    std::fs::copy(&plist, &old_plist)?;
    let staged = exe.with_extension("new");
    std::fs::copy(&new_bin, &staged)?;
    let result = (|| -> Result<()> {
        std::fs::rename(&staged, &exe)?;
        run("/usr/bin/plutil", &["-replace", "CFBundleShortVersionString", "-string", &r.version, &plist.to_string_lossy()])?;
        let pass = std::fs::read_to_string(&kcpass)?;
        run("/usr/bin/security", &["unlock-keychain", "-p", pass.trim(), &keychain.to_string_lossy()])?;
        let id = std::fs::read_to_string(&identity)?;
        run(
            "/usr/bin/codesign",
            &["-f", "-s", id.trim(), "--keychain", &keychain.to_string_lossy(), "-i", "com.erdevirlabs.yansi.host", &app.to_string_lossy()],
        )
    })();
    if let Err(e) = result {
        // Never write over the running binary in place: stage, then rename.
        let _ = std::fs::copy(&old_bin, &staged).and_then(|_| std::fs::rename(&staged, &exe));
        let _ = std::fs::copy(&old_plist, &plist);
        let _ = std::fs::remove_file(&staged);
        return Err(e.context("install failed, kept the current version"));
    }
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(())
}

#[cfg(target_os = "macos")]
fn run(cmd: &str, args: &[&str]) -> Result<()> {
    run_out(cmd, args).map(|_| ())
}

#[cfg(target_os = "macos")]
fn run_out(cmd: &str, args: &[&str]) -> Result<String> {
    let o = std::process::Command::new(cmd).args(args).output().with_context(|| format!("cannot run {cmd}"))?;
    if !o.status.success() {
        bail!("{} failed: {}", Path::new(cmd).file_name().unwrap_or_default().to_string_lossy(), String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

#[cfg(target_os = "macos")]
fn download(url: &str, path: &Path) -> Result<()> {
    let resp = ureq::get(url).header("User-Agent", UA).call().context("download failed")?;
    let total: u64 = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = resp.into_body();
    let mut reader = body.as_reader();
    let mut file = std::fs::File::create(path).context("cannot write the download")?;
    let mut buf = vec![0u8; 64 * 1024];
    let (mut done, mut last) = (0u64, 0u64);
    loop {
        let n = reader.read(&mut buf).context("download interrupted")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        if total > 0 && done * 100 / total != last {
            last = done * 100 / total;
            set(State::Installing(format!("Downloading… {last} %")));
        }
    }
    if total > 0 && done != total {
        bail!("download incomplete ({done} of {total} bytes)");
    }
    Ok(())
}

fn latest() -> Result<Release> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let v: serde_json::Value = ureq::get(&url)
        .header("User-Agent", UA)
        .header("Accept", "application/vnd.github+json")
        .call()
        .context("cannot reach GitHub")?
        .body_mut()
        .read_json()
        .context("unexpected answer from GitHub")?;
    let tag = v["tag_name"].as_str().ok_or_else(|| anyhow!("no release found"))?;
    let page = v["html_url"].as_str().unwrap_or("https://github.com/serdevir91/yansi/releases").to_string();
    let assets: Vec<(String, String)> = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| Some((x["name"].as_str()?.to_string(), x["browser_download_url"].as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let find = |f: &dyn Fn(&str) -> bool| assets.iter().find(|(n, _)| f(n)).map(|(_, u)| u.clone());
    Ok(Release {
        version: tag.trim_start_matches('v').to_string(),
        page,
        mac_url: find(&|n| n.starts_with("yansi-host-") && n.ends_with("-macos-arm64.tar.gz")),
        sums_url: find(&|n| n == "SHA256SUMS.txt"),
    })
}

/// `a` is a newer version than `b` (numeric dot-separated, pre-release suffixes ignored).
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect()
    };
    parse(a) > parse(b)
}

pub fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("/usr/bin/open").arg(url).spawn();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).creation_flags(0x0800_0000).spawn();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn compare() {
        assert!(super::newer("1.0.5", "1.0.4"));
        assert!(super::newer("1.1.0", "1.0.9"));
        assert!(!super::newer("1.0.4", "1.0.4"));
        assert!(!super::newer("1.0.3", "1.0.4"));
    }
}
