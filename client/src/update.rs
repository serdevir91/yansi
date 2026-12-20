//! Update check against the latest GitHub release.
//!
//! Windows: downloads `yansi-<v>-windows-x64-setup.exe` and runs it silently (`/S /UPDATE`);
//! the installer closes Yansi, replaces it and starts it again.
//! macOS: downloads `yansi-<v>-macos-arm64.tar.gz`, checks it against `SHA256SUMS.txt`,
//! replaces this program file and starts the new version.
//! Microsoft Store copy (MSIX package): never downloads anything; the Store updates it, so the
//! buttons open the Store page (Store policy).

use anyhow::{Context, Result, anyhow};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

const REPO: &str = "serdevir91/yansi";
const UA: &str = concat!("yansi-updater/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub page: String,
    pub setup_url: Option<String>,
    /// macOS client tarball and the release checksums.
    pub mac_url: Option<String>,
    pub sums_url: Option<String>,
}

/// Whether this build installs updates itself (else the button opens the release page).
pub const SELF_INSTALL: bool = cfg!(any(windows, target_os = "macos"));

/// Microsoft Store product page (Yansi Remote Desktop, product 9NHR51QSFFB8).
pub const STORE_PAGE: &str = "ms-windows-store://pdp/?ProductId=9NHR51QSFFB8";

/// `yansi --update` exit code of the Store copy: nothing downloaded (the Store updates it).
pub const EXIT_STORE: i32 = 5;

/// True when Yansi runs from an MSIX package (Microsoft Store install).
#[cfg(windows)]
pub fn store_package() -> bool {
    static PACKAGED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PACKAGED.get_or_init(|| {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentPackageFullName(len: *mut u32, name: *mut u16) -> u32;
        }
        const APPMODEL_ERROR_NO_PACKAGE: u32 = 15700;
        let mut len = 0u32;
        // Packaged: ERROR_INSUFFICIENT_BUFFER for the length query; unpackaged: APPMODEL_ERROR_NO_PACKAGE.
        unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) != APPMODEL_ERROR_NO_PACKAGE }
    })
}

#[cfg(not(windows))]
pub fn store_package() -> bool {
    false
}

#[derive(Clone, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    /// Download progress in percent.
    Downloading(u8),
    /// Installer started; the app is about to quit.
    Installing,
    Failed(String),
    /// Store copy: the Store page was opened.
    Store,
}

#[derive(Clone)]
pub struct Updater {
    pub state: Arc<Mutex<State>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The user closed the "update available" banner.
    pub dismissed: Arc<Mutex<bool>>,
}

impl Updater {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { state: Default::default(), wake: Arc::new(wake), dismissed: Default::default() }
    }

    pub fn get(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    fn set(&self, s: State) {
        *self.state.lock().unwrap() = s;
        (self.wake)();
    }

    pub fn busy(&self) -> bool {
        matches!(self.get(), State::Checking | State::Downloading(_) | State::Installing)
    }

    /// Check in the background. `quiet` keeps errors out of the UI (startup check).
    pub fn check(&self, quiet: bool) {
        if store_package() {
            // The Store updates this copy; a manual check opens the Store page.
            if !quiet {
                open_url(STORE_PAGE);
                self.set(State::Store);
            }
            return;
        }
        if self.busy() {
            return;
        }
        self.set(State::Checking);
        let me = self.clone();
        std::thread::spawn(move || match latest() {
            Ok(r) if newer(&r.version, env!("CARGO_PKG_VERSION")) => {
                *me.dismissed.lock().unwrap() = false;
                me.set(State::Available(r))
            }
            Ok(_) => me.set(if quiet { State::Idle } else { State::UpToDate }),
            Err(e) => me.set(if quiet { State::Idle } else { State::Failed(format!("{e:#}")) }),
        });
    }

    /// Command line: install the latest release now if it is newer.
    pub fn update_now(&self) -> Result<()> {
        if store_package() {
            println!("This copy of Yansi is updated by the Microsoft Store.");
            std::process::exit(EXIT_STORE);
        }
        let r = latest()?;
        if !newer(&r.version, env!("CARGO_PKG_VERSION")) {
            println!("Yansi {} is the latest version.", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        println!("Installing Yansi {}…", r.version);
        self.download_and_run(&r)
    }

    /// Install the given release (Windows), or open its page (other systems).
    pub fn install(&self, r: Release) {
        if store_package() {
            open_url(STORE_PAGE);
            self.set(State::Store);
            return;
        }
        if self.busy() {
            return;
        }
        let url = if cfg!(windows) { r.setup_url.clone() } else if cfg!(target_os = "macos") { r.mac_url.clone() } else { None };
        if url.is_none() {
            open_url(&r.page);
            return;
        }
        let me = self.clone();
        self.set(State::Downloading(0));
        std::thread::spawn(move || {
            if let Err(e) = me.download_and_run(&r) {
                me.set(State::Failed(format!("{e:#}")));
            }
        });
    }

    fn download_and_run(&self, r: &Release) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            return self.install_mac(r);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let url = r.setup_url.as_deref().unwrap();
            let path = std::env::temp_dir().join(format!("yansi-{}-setup.exe", r.version));
            self.download(url, &path)?;
            self.set(State::Installing);
            run_installer(&path)?;
            // The installer waits for this process to end before it replaces yansi.exe.
            std::thread::sleep(std::time::Duration::from_millis(300));
            std::process::exit(0);
        }
    }

    /// Replace this program file with the release's macOS client, then start it.
    #[cfg(target_os = "macos")]
    fn install_mac(&self, r: &Release) -> Result<()> {
        use std::os::unix::process::CommandExt;
        let exe = std::env::current_exe().context("cannot find the running program")?;
        let exe = exe.canonicalize().unwrap_or(exe);
        let tmp = std::env::temp_dir().join(format!("yansi-update-{}", r.version));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp)?;
        let name = format!("yansi-{}-macos-arm64", r.version);
        let tarball = tmp.join(format!("{name}.tar.gz"));
        self.download(r.mac_url.as_deref().unwrap(), &tarball)?;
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
        let out = std::process::Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(&tarball).output()?;
        if String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap_or("") != want {
            return Err(anyhow!("download is damaged (checksum mismatch)"));
        }
        self.set(State::Installing);
        let ok = std::process::Command::new("/usr/bin/tar").arg("xzf").arg(&tarball).arg("-C").arg(&tmp).status()?;
        if !ok.success() {
            return Err(anyhow!("cannot unpack the update"));
        }
        let new_bin = tmp.join(&name).join("yansi");
        let _ = std::process::Command::new("/usr/bin/xattr").arg("-c").arg(&new_bin).status();
        let staged = exe.with_extension("new");
        std::fs::copy(&new_bin, &staged).context("cannot write next to the program (move it to a folder you own)")?;
        std::fs::rename(&staged, &exe).context("cannot replace the program")?;
        let _ = std::fs::remove_dir_all(&tmp);
        let err = std::process::Command::new(&exe).args(std::env::args_os().skip(1)).exec();
        Err(anyhow!("restart failed: {err}"))
    }

    fn download(&self, url: &str, path: &std::path::Path) -> Result<()> {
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
        let (mut done, mut last) = (0u64, 0u8);
        loop {
            let n = reader.read(&mut buf).context("download interrupted")?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            done += n as u64;
            if total > 0 {
                let pct = (done * 100 / total).min(100) as u8;
                if pct != last {
                    last = pct;
                    self.set(State::Downloading(pct));
                }
            }
        }
        if total > 0 && done != total {
            return Err(anyhow!("download incomplete ({done} of {total} bytes)"));
        }
        Ok(())
    }
}

#[cfg(windows)]
fn run_installer(path: &std::path::Path) -> Result<()> {
    std::process::Command::new(path)
        .args(["/S", "/UPDATE"])
        .spawn()
        .context("cannot start the installer")?;
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn run_installer(_: &std::path::Path) -> Result<()> {
    Err(anyhow!("automatic install is not available on this system"))
}

pub fn open_url(url: &str) {
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    let _ = r;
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
    let find = |f: &dyn Fn(&str) -> bool| {
        v["assets"].as_array().and_then(|a| {
            a.iter()
                .filter_map(|x| Some((x["name"].as_str()?, x["browser_download_url"].as_str()?)))
                .find(|(n, _)| f(n))
                .map(|(_, u)| u.to_string())
        })
    };
    Ok(Release {
        version: tag.trim_start_matches('v').to_string(),
        page,
        setup_url: find(&|n| n.ends_with("-windows-x64-setup.exe")),
        mac_url: find(&|n| n.starts_with("yansi-") && !n.starts_with("yansi-host-") && n.ends_with("-macos-arm64.tar.gz")),
        sums_url: find(&|n| n == "SHA256SUMS.txt"),
    })
}

/// `a` is a newer version than `b` (numeric dot-separated, pre-release suffixes ignored).
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect()
    };
    let (mut x, mut y) = (parse(a), parse(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x > y
}

#[cfg(test)]
mod tests {
    use super::newer;
    #[test]
    fn compare() {
        assert!(newer("1.0.1", "1.0.0"));
        assert!(newer("1.10.0", "1.9.9"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(!newer("0.9", "1.0.0"));
        assert!(newer("2", "1.9"));
    }

    /// Network: `cargo test -p client update -- --ignored`
    #[test]
    #[ignore]
    fn live_latest() {
        let r = super::latest().unwrap();
        println!("{r:?}");
        assert!(!r.version.is_empty() && r.page.starts_with("https://"));
    }
}
