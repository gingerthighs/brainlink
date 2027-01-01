//! `brainlink update`: installs the newest release from GitHub.
//!
//! The download comes over HTTPS and has to match the checksum that GitHub
//! publishes for it. The actual work is left to the normal installer.

use anyhow::{Context, Result, bail, ensure};
use brainlink_proto::ipc;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const REPO: &str = env!("CARGO_PKG_REPOSITORY");
const MAX_SIZE: u64 = 200 * 1024 * 1024;
#[cfg(not(windows))]
const USER_INSTALLER: &str = include_str!("../../../packaging/install-user.sh");

#[derive(Debug, Deserialize)]
pub struct Release {
    tag_name: String,
    html_url: String,
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

impl Release {
    fn version(&self) -> &str {
        self.tag_name.trim_start_matches('v')
    }

    fn asset(&self) -> Result<&Asset> {
        let end = if cfg!(windows) { "-setup.exe" } else { concat!("-", "x86_64", ".pkg.tar.zst") };
        ensure!(cfg!(target_arch = "x86_64"), "there are no ready-made downloads for this kind of processor");
        self.assets
            .iter()
            .find(|a| a.name.ends_with(end))
            .with_context(|| format!("release {} has no *{end}", self.tag_name))
    }
}

/// Plain numbers such as 1.2.3. Anything else counts as older than everything.
fn number(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let found = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(found)
}

pub fn run(args: &[&str]) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let client = client()?;
    let release = runtime.block_on(latest(&client))?;
    let newer = number(release.version()) > number(env!("CARGO_PKG_VERSION"));
    match args {
        // For the app: nothing, or the new version and its page.
        ["--check"] => {
            if newer {
                println!("{}\n{}", release.version(), release.html_url);
            }
            return Ok(());
        }
        [] => {}
        _ => bail!("usage: brainlink update [--check]"),
    }
    if !newer {
        println!("BrainLink {} is up to date.", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let how = How::find(&std::env::current_exe()?)?;
    println!("Downloading BrainLink {} …", release.version());
    let file = runtime.block_on(download(&client, release.asset()?))?;
    how.install(&file)
}

fn client() -> Result<reqwest::Client> {
    #[expect(deprecated, reason = "post-quantum key exchange would add a large C library, and releases are public")]
    // Only fails if it is set already, which is just as good.
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(reqwest::Client::builder()
        .https_only(true)
        .user_agent(concat!("brainlink/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .build()?)
}

async fn latest(client: &reqwest::Client) -> Result<Release> {
    let repo = REPO.trim_start_matches("https://github.com/");
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let res = client.get(url).send().await.context("GitHub is not reachable")?;
    ensure!(res.status() != 404, "nothing has been released yet");
    let bytes = res.error_for_status()?.bytes().await?;
    Ok(serde_json::from_slice(&bytes)?)
}

async fn download(client: &reqwest::Client, asset: &Asset) -> Result<PathBuf> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    ensure!(asset.name.chars().all(plain) && asset.size < MAX_SIZE, "unexpected file in the release: {}", asset.name);
    let wanted =
        asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).context("the release has no checksum")?;
    let dir = ipc::home().join("update");
    // Only ever holds the last download.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;

    let mut res = client.get(&asset.browser_download_url).send().await?.error_for_status()?;
    let (mut data, mut hash) = (Vec::new(), Sha256::new());
    while let Some(chunk) = res.chunk().await? {
        hash.update(&chunk);
        data.extend_from_slice(&chunk);
        ensure!(data.len() as u64 <= asset.size, "the download is larger than announced");
    }
    let found = data_encoding::HEXLOWER.encode(&hash.finalize());
    ensure!(found == wanted, "the download is damaged, please try again");
    let file = dir.join(&asset.name);
    std::fs::write(&file, data)?;
    Ok(file)
}

/// How this copy of the program was installed.
#[derive(Debug, PartialEq)]
enum How {
    #[cfg(windows)]
    Setup,
    #[cfg(not(windows))]
    Pacman,
    #[cfg(not(windows))]
    User,
}

impl How {
    fn find(exe: &Path) -> Result<How> {
        let dir = exe.parent().context("program has no folder")?;
        #[cfg(windows)]
        if dir.join("unins000.exe").exists() {
            return Ok(How::Setup);
        }
        #[cfg(not(windows))]
        if dir == Path::new("/usr/bin") {
            return Ok(How::Pacman);
        } else if dir == ipc::user_home().join(".local/bin") {
            return Ok(How::User);
        }
        bail!(
            "{} was not installed by the installer, so please update it the way you got it: {REPO}/releases",
            dir.display()
        )
    }

    #[cfg(windows)]
    fn install(&self, file: &Path) -> Result<()> {
        // Shows its progress, replaces the program and starts it again.
        Command::new(file).args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/RELAUNCH"]).spawn()?;
        println!("The installer is running.");
        Ok(())
    }

    #[cfg(not(windows))]
    fn install(&self, file: &Path) -> Result<()> {
        let succeeds = |cmd: &mut Command| cmd.status().map(|s| s.success());
        match self {
            How::User => {
                let script = file.with_file_name("install-user.sh");
                std::fs::write(&script, USER_INSTALLER)?;
                ensure!(succeeds(Command::new("sh").arg(script).arg(file))?, "the installation failed");
            }
            How::Pacman => {
                // Asks for the password in a window.
                let done = succeeds(Command::new("pkexec").args(["pacman", "-U", "--noconfirm"]).arg(file));
                if !matches!(done, Ok(true)) {
                    bail!("not installed. You can do it yourself: sudo pacman -U {}", file.display());
                }
                let _ = succeeds(Command::new("systemctl").args(["--user", "daemon-reload"]));
                let _ = succeeds(Command::new("systemctl").args(["--user", "try-restart", "brainlink"]));
            }
        }
        println!("Done. Agents that are running keep the old version until they are restarted.");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(number("v0.10.0") > number("0.9.9"));
        assert!(number("1.0.0") > number("0.99.99"));
        for odd in ["", "1.2", "1.2.3.4", "1.2.3-beta", "latest"] {
            assert!(number(odd).is_none() && number(odd) < number("0.0.0"), "{odd}");
        }
        assert!(number(env!("CARGO_PKG_VERSION")).is_some());
    }

    #[test]
    fn finds_the_right_file() {
        let text = r#"{"tag_name": "v1.2.3", "html_url": "https://x", "body": "…", "assets": [
            {"name": "BrainLink-1.2.3-setup.exe", "browser_download_url": "https://x/1", "size": 1, "digest": null},
            {"name": "brainlink-1.2.3-1-x86_64.pkg.tar.zst", "browser_download_url": "https://x/2", "size": 2, "digest": "sha256:00"}]}"#;
        let release: Release = serde_json::from_str(text).unwrap();
        assert_eq!(release.version(), "1.2.3");
        assert_eq!(release.asset().unwrap().size, if cfg!(windows) { 1 } else { 2 });
    }

    #[test]
    fn a_build_folder_is_left_alone() {
        assert!(How::find(&std::env::current_exe().unwrap()).is_err());
        #[cfg(not(windows))]
        assert_eq!(How::find(Path::new("/usr/bin/brainlink")).unwrap(), How::Pacman);
    }
}
