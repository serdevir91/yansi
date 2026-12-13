//! Update check against the latest GitHub release.
//!
//! Windows: downloads `yansi-<v>-windows-x64-setup.exe` and runs it silently (`/S /UPDATE`);
//! the installer closes Yansi, replaces it and starts it again.
//! macOS: opens the release page (the client is a plain binary there).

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

    /// Install the given release (Windows), or open its page (other systems).
    pub fn install(&self, r: Release) {
        if self.busy() {
            return;
        }
        if !cfg!(windows) || r.setup_url.is_none() {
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
        let url = r.setup_url.as_deref().unwrap();
        let path = std::env::temp_dir().join(format!("yansi-{}-setup.exe", r.version));
        let resp = ureq::get(url).header("User-Agent", UA).call().context("download failed")?;
        let total: u64 = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut body = resp.into_body();
        let mut reader = body.as_reader();
        let mut file = std::fs::File::create(&path).context("cannot write the installer")?;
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
        drop(file);
        if total > 0 && done != total {
            return Err(anyhow!("download incomplete ({done} of {total} bytes)"));
        }
        self.set(State::Installing);
        run_installer(&path)?;
        // The installer waits for this process to end before it replaces yansi.exe.
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::process::exit(0);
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

#[cfg(not(windows))]
fn run_installer(_: &std::path::Path) -> Result<()> {
    Err(anyhow!("automatic install is only available on Windows"))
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
    let setup_url = v["assets"].as_array().and_then(|a| {
        a.iter()
            .filter_map(|x| Some((x["name"].as_str()?, x["browser_download_url"].as_str()?)))
            .find(|(n, _)| n.ends_with("-windows-x64-setup.exe"))
            .map(|(_, u)| u.to_string())
    });
    Ok(Release { version: tag.trim_start_matches('v').to_string(), page, setup_url })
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
