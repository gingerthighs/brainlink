//! Operates the page like a person would, in a real browser, against a real
//! server and service. Needs the other programs: `cargo build --workspace`
//! first. The steps are in `ui_test.js`. On Linux, the real window follows.

use crate::serve::Server;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Running(Vec<Child>);

impl Drop for Running {
    fn drop(&mut self) {
        // The browser goes first. A request it still had open would start a
        // new service if the old one was gone already.
        while let Some(mut child) = self.0.pop() {
            let _ = child.kill();
            let _ = child.wait();
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

fn program(name: &str) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().unwrap();
    exe.ancestors().map(|d| d.join(&file)).find(|p| p.is_file()).expect("run `cargo build --workspace` first")
}

/// Edge comes with Windows. Elsewhere any relative of Chrome will do.
fn browser() -> Option<PathBuf> {
    let windows = ["ProgramFiles(x86)", "ProgramFiles"].into_iter().filter_map(std::env::var_os).flat_map(|dir| {
        ["Microsoft/Edge/Application/msedge.exe", "Google/Chrome/Application/chrome.exe"]
            .map(|p| Path::new(&dir).join(p))
    });
    let path = std::env::var_os("PATH").unwrap_or_default();
    let names = ["google-chrome", "chromium", "google-chrome-stable", "microsoft-edge-stable", "brave"];
    let others = std::env::split_paths(&path).flat_map(|dir| names.map(|n| dir.join(n)));
    windows.chain(others.collect::<Vec<_>>()).find(|p| p.is_file())
}

#[test]
fn a_person_can_join_chat_write_notes_and_invite() {
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::UdpSocket::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(dir.path().join("codex")).unwrap();
    // Installed, the programs lie next to each other. Here they do not.
    let near = program("brainlink").parent().unwrap().to_path_buf();
    let others = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(near).chain(std::env::split_paths(&others))).unwrap();
    // SAFETY: no other test reads the environment.
    unsafe {
        std::env::set_var("PATH", path);
        for (name, folder) in [
            ("BRAINLINK_DATA", "server"),
            ("BRAINLINK_HOME", "home"),
            ("BRAINLINK_VAULT", "vault"),
            ("BRAINLINK_TEST_FOLDER", "repo"),
            // Agents of whoever runs the test are none of its business.
            ("CLAUDE_CONFIG_DIR", "claude"),
            ("CODEX_HOME", "codex"),
            ("XDG_CONFIG_HOME", "config"),
        ] {
            std::env::set_var(name, dir.path().join(folder));
        }
        std::env::set_var("BRAINLINK_RELAY", "off");
        std::env::set_var("BRAINLINK_WEB", "off");
        std::env::set_var("BRAINLINK_NO_UPDATE_CHECK", "1");
        std::env::set_var("BRAINLINK_PORT", port.to_string());
    }
    let start = |program: &Path, args: &[&str]| {
        let mut cmd = Command::new(program);
        cmd.args(args).stdout(Stdio::null()).stderr(Stdio::null()).current_dir(dir.path()).spawn().unwrap()
    };
    let mut running = Running(vec![start(&program("brainlink-server"), &[])]);
    while !dir.path().join("server").join("alive").exists() {
        std::thread::sleep(Duration::from_millis(20));
    }
    running.0.push(start(&program("brainlink"), &["service"]));
    let out = Command::new(program("brainlink-server")).args(["invite", "--owner", "anna"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let note = dir.path().join("vault").join("mein-spiel").join("ideen").join("level-eins.md");
    let page = Server::start(
        0,
        vec![
            ("/invitation", Box::new(move || String::from_utf8_lossy(&out.stdout).trim().to_string())),
            // Somebody else, or an agent, changes the open note.
            (
                "/outside",
                Box::new(move || format!("{:?}", std::fs::write(&note, "# Level eins\n\nJetzt am Strand.\n"))),
            ),
        ],
    );
    let profile = format!("--user-data-dir={}", dir.path().join("browser").display());
    let address = format!("{}test", page.address);
    let args = [
        "--headless=new",
        "--no-first-run",
        "--disable-gpu",
        "--window-size=1280,860",
        "--lang=de",
        &profile,
        &address,
    ];
    if let Some(browser) = found("a browser", browser()) {
        running.0.push(start(&browser, &args));
        let report = page.report.recv_timeout(Duration::from_secs(90)).expect("the page reports within 90 seconds");
        assert!(report == "ok", "{report}");
    }
    #[cfg(target_os = "linux")]
    the_window_paints(dir.path(), &mut running);
}

/// Nobody has to install everything, but the build machines do.
fn found(what: &str, program: Option<PathBuf>) -> Option<PathBuf> {
    if program.is_none() {
        assert!(std::env::var_os("CI").is_none(), "the build machine needs {what}");
        eprintln!("skipped: {what} is missing");
    }
    program
}

/// The page can run while its window stays empty. So this opens the real
/// window on a screen that nobody sees, and looks at the pixels.
#[cfg(target_os = "linux")]
fn the_window_paints(dir: &Path, running: &mut Running) {
    const SIZE: (usize, usize) = (1340, 880);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let xvfb = std::env::split_paths(&path).map(|dir| dir.join("Xvfb")).find(|p| p.is_file());
    let Some(xvfb) = found("Xvfb", xvfb) else { return };
    let display = format!(":{}", 100 + std::process::id() % 900);
    let mut screen = Command::new(xvfb);
    screen.args([&display, "-screen", "0", &format!("{}x{}x24", SIZE.0, SIZE.1), "-nolisten", "tcp", "-fbdir"]);
    running.0.push(screen.arg(dir).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let picture = dir.join("Xvfb_screen0");
    while !picture.exists() {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));

    let mut app = Command::new(program("brainlink-app"));
    app.env("DISPLAY", &display).env("GDK_BACKEND", "x11").env_remove("WAYLAND_DISPLAY");
    running.0.push(app.stdout(Stdio::null()).spawn().unwrap());
    let mut colours = 0;
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(500));
        // The pixels are at the end of the file, four bytes each.
        let data = std::fs::read(&picture).unwrap();
        let pixels = &data[data.len().saturating_sub(SIZE.0 * SIZE.1 * 4)..];
        colours = pixels.chunks_exact(4).collect::<std::collections::HashSet<_>>().len();
        // An empty window has two or three. Text alone has more than a hundred.
        if colours > 100 {
            return;
        }
    }
    panic!("the window stays empty, it shows {colours} colours");
}
