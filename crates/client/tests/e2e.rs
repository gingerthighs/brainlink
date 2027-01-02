//! Runs the real programs: one server and two "PCs" with their own homes.
//! Needs both binaries: `cargo build && cargo test`.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

fn program(name: &str) -> PathBuf {
    let client = PathBuf::from(env!("CARGO_BIN_EXE_brainlink"));
    if name == "brainlink" {
        return client;
    }
    // The server sits in target/debug next to the client's final copy.
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let found = client.ancestors().map(|d| d.join(&file)).find(|p| p.is_file());
    found.expect("run `cargo build` first, the tests need brainlink-server")
}

fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = check() {
            return found;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

struct Server {
    data: PathBuf,
    port: u16,
    child: Child,
}

impl Server {
    fn start(data: &Path) -> Server {
        let port = std::net::UdpSocket::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port();
        let child = Self::spawn(data, port);
        Server { data: data.into(), port, child }
    }
    fn spawn(data: &Path, port: u16) -> Child {
        let _ = std::fs::remove_file(data.join("alive"));
        let child = Command::new(program("brainlink-server"))
            .envs([("BRAINLINK_DATA", data.to_str().unwrap()), ("BRAINLINK_RELAY", "off")])
            .env("BRAINLINK_PORT", port.to_string())
            // The same number, but TCP.
            .env("BRAINLINK_WEB", format!("127.0.0.1:{port}"))
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        until("server start", || data.join("alive").exists().then_some(()));
        child
    }
    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
    fn restart(&mut self) {
        self.child = Self::spawn(&self.data, self.port);
    }
    fn run(&self, args: &[&str]) -> String {
        let out =
            Command::new(program("brainlink-server")).env("BRAINLINK_DATA", &self.data).args(args).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }
    fn invite(&self, args: &[&str]) -> String {
        self.run(&[&["invite"], args].concat())
    }
    /// Sends a request to the web page. Returns the status and the whole answer.
    fn http(&self, head: &str, body: &str) -> (u16, String) {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(stream, "{head}\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len())
            .unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        // Fonts are no text.
        let answer = String::from_utf8_lossy(&answer).into_owned();
        (answer.split(' ').nth(1).unwrap().parse().unwrap(), answer)
    }
    /// Everything that happens from now on, one event per line.
    fn live(&self, token: &str) -> impl BufRead {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(stream, "POST /live HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.contains(" 200 "), "{line}");
        reader
    }
    fn api(&self, token: &str, req: Value) -> (u16, Value) {
        let (status, answer) =
            self.http(&format!("POST /api HTTP/1.1\r\nAuthorization: Bearer {token}"), &req.to_string());
        (status, serde_json::from_str(answer.split_once("\r\n\r\n").unwrap().1).unwrap())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Pc {
    home: PathBuf,
    vault: PathBuf,
    repo: PathBuf,
    service: Child,
}

impl Pc {
    fn new(root: &Path, name: &str, code: &str) -> Pc {
        let dir = root.join(name);
        let (home, vault, repo) = (dir.join("home"), dir.join("vault"), dir.join("repo"));
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(repo.join(".git/config"), "[remote \"origin\"]\n url = git@example.com:team/app.git\n").unwrap();
        let service = Self::cmd(&home, &vault, &repo).arg("service").stdout(Stdio::null()).spawn().unwrap();
        let pc = Pc { home, vault, repo, service };
        let out = pc.run(&["join", code, name]);
        assert!(out.contains("Connected"), "{out}");
        pc
    }
    fn cmd(home: &Path, vault: &Path, repo: &Path) -> Command {
        let mut cmd = Command::new(program("brainlink"));
        cmd.env("BRAINLINK_HOME", home).env("BRAINLINK_VAULT", vault).env("BRAINLINK_RELAY", "off").current_dir(repo);
        // Never the agents of whoever runs the tests.
        for (name, agent) in [("CLAUDE_CONFIG_DIR", "claude"), ("CODEX_HOME", "codex"), ("XDG_CONFIG_HOME", "config")] {
            cmd.env(name, home.with_file_name(agent));
        }
        cmd.env("CLAUDE_CODE_ENTRYPOINT", "cli").env_remove("CLAUDE_CODE_SESSION_ATTENDED");
        let path = std::env::var_os("PATH").unwrap_or_default();
        let path = std::iter::once(home.with_file_name("bin")).chain(std::env::split_paths(&path));
        cmd.env("PATH", std::env::join_paths(path).unwrap());
        cmd
    }
    /// A stand-in for Codex, which writes down how it was called.
    fn fake_codex(&self) {
        let bin = self.home.with_file_name("bin");
        std::fs::create_dir_all(&bin).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(bin.join("codex"), "#!/bin/sh\necho \"$@\" >> \"$0.log\"\n").unwrap();
            std::fs::set_permissions(bin.join("codex"), PermissionsExt::from_mode(0o755)).unwrap();
        }
        // Scripts do not count as programs here. This one just refuses.
        #[cfg(windows)]
        std::fs::copy(program("brainlink"), bin.join("codex.exe")).unwrap();
    }
    /// What Claude Code writes down about a running session. The tests are the
    /// agent process here.
    fn name_session(&self, name: &str, source: &str) {
        let dir = self.home.with_file_name("claude").join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let text = json!({"sessionId": "s1", "name": name, "nameSource": source}).to_string();
        std::fs::write(dir.join(format!("{}.json", std::process::id())), text).unwrap();
    }
    fn run(&self, args: &[&str]) -> String {
        let out = Self::cmd(&self.home, &self.vault, &self.repo).args(args).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    }
    fn hook_child(&self, event: &str, input: Value) -> Child {
        self.hook_of("claude", "s1", event, input)
    }
    fn hook_of(&self, agent: &str, session: &str, event: &str, mut input: Value) -> Child {
        input["session_id"] = json!(session);
        input["cwd"] = json!(self.repo);
        let mut child = Self::cmd(&self.home, &self.vault, &self.repo)
            .args(["hook", agent, event])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.to_string().as_bytes()).unwrap();
        child
    }
    /// Exit code and everything the hook printed.
    fn hook(&self, event: &str, input: Value) -> (i32, String) {
        finish(self.hook_child(event, input))
    }
    fn file(&self, path: &str) -> PathBuf {
        self.vault.join("app").join(path)
    }
    fn write(&self, path: &str, text: &str) {
        let file = self.file(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    fn expect(&self, path: &str, text: &str) {
        let mut last = String::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            last = std::fs::read_to_string(self.file(path)).unwrap_or_default();
            if last == text {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{path}: expected {text:?}, got {last:?}\n{}", self.run(&["status"]));
    }
    fn mcp(&self) -> Mcp {
        self.mcp_of("claude-code")
    }
    fn mcp_of(&self, client: &str) -> Mcp {
        let mut child = Self::cmd(&self.home, &self.vault, &self.repo)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (stdin, stdout) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let mut mcp = Mcp { child, stdin: Some(stdin), stdout, id: 0 };
        let info = json!({"protocolVersion": "2025-06-18", "clientInfo": {"name": client}, "capabilities": {}});
        assert_eq!(mcp.request("initialize", info)["protocolVersion"], "2025-06-18");
        mcp
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        // A test may have started another one in the background.
        self.run(&["stop"]);
        let _ = self.service.kill();
        let _ = self.service.wait();
    }
}

fn finish(child: Child) -> (i32, String) {
    let out = child.wait_with_output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.code().unwrap_or(-1), text)
}

struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    id: u64,
}

impl Mcp {
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let msg = json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params});
        writeln!(self.stdin.as_mut().unwrap(), "{msg}").unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(answer["id"], self.id);
        answer["result"].clone()
    }
    fn call(&mut self, name: &str, args: Value) -> (bool, String) {
        let r = self.request("tools/call", json!({"name": name, "arguments": args}));
        (r["isError"] == false, r["content"][0]["text"].as_str().unwrap().to_string())
    }
    fn ok(&mut self, name: &str, args: Value) -> String {
        let (ok, text) = self.call(name, args);
        assert!(ok, "{name}: {text}");
        text
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.wait();
    }
}

/// Anna owns the server and the project, Ben is invited by Anna.
fn team(root: &Path) -> (Server, Pc, Pc) {
    let server = Server::start(&root.join("server"));
    let anna = Pc::new(root, "anna-pc", &server.invite(&["--owner", "anna"]));
    assert!(anna.run(&["link", "app", "--new"]).contains("'app'"));
    let out = anna.run(&["invite", "ben", "app"]);
    let code = out.split_whitespace().find(|w| w.starts_with("brain1")).unwrap_or_else(|| panic!("{out}"));
    let ben = Pc::new(root, "ben-pc", code);
    (server, anna, ben)
}

#[test]
fn notes_sync_merge_and_survive_offline_work() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, anna, ben) = team(dir.path());

    anna.write("plan.md", "one\r\ntwo\r\nthree\r\nfour\r\nfive\r\n");
    ben.expect("plan.md", "one\ntwo\nthree\nfour\nfive\n");
    ben.write("docs/Größe.md", "hi\n");
    anna.expect("docs/Größe.md", "hi\n");

    // Both work without the server, in different places of one note.
    server.stop();
    until("offline", || ben.run(&["status"]).contains("offline").then_some(()));
    until("offline", || anna.run(&["status"]).contains("offline").then_some(()));
    anna.write("plan.md", "ONE\ntwo\nthree\nfour\nfive\n");
    ben.write("plan.md", "one\ntwo\nthree\nfour\nFIVE\n");
    anna.write("both.md", "from anna\n");
    ben.write("both.md", "from ben\n");
    std::fs::remove_file(anna.file("docs/Größe.md")).unwrap();
    server.restart();
    anna.expect("plan.md", "ONE\ntwo\nthree\nfour\nFIVE\n");
    ben.expect("plan.md", "ONE\ntwo\nthree\nfour\nFIVE\n");
    until("deletion", || (!ben.file("docs/Größe.md").exists()).then_some(()));

    // A real conflict keeps both versions on both PCs.
    for pc in [&anna, &ben] {
        let texts = until("conflict copy", || {
            let copy = ["both (conflict anna 1).md", "both (conflict ben 1).md"];
            let copy = copy.iter().find(|c| pc.file(c).exists())?;
            let read = |p: &str| std::fs::read_to_string(pc.file(p)).unwrap();
            Some(format!("{}{}", read("both.md"), read(copy)))
        });
        assert!(texts.contains("from anna") && texts.contains("from ben"), "{texts}");
    }

    // Credentials stay on the PC where they were written.
    anna.write("oops.md", &format!("token ghp_{}\n", "a1B2".repeat(10)));
    until("warning", || anna.run(&["status"]).contains("credential").then_some(()));
    assert!(!ben.file("oops.md").exists());

    // A vanished vault is an accident, not a wish to delete everything.
    std::fs::remove_dir_all(ben.vault.join("app")).unwrap();
    ben.expect("plan.md", "ONE\ntwo\nthree\nfour\nFIVE\n");
    anna.expect("plan.md", "ONE\ntwo\nthree\nfour\nFIVE\n");
}

#[test]
fn the_web_page_manages_the_server() {
    let dir = tempfile::tempdir().unwrap();
    let (server, anna, ben) = team(dir.path());
    anna.write("plan.md", "# Plan\nShip it.\n");
    ben.expect("plan.md", "# Plan\nShip it.\n");
    anna.run(&["send", "ben", "psst, a secret"]);
    anna.run(&["send", "#app", "hello everybody"]);

    let (status, page) = server.http("GET / HTTP/1.1", "");
    assert!(status == 200 && page.contains("default-src 'none'"), "{page}");
    assert_eq!(server.http("GET /server.key HTTP/1.1", "").0, 404);
    for token in ["", "00", &"0".repeat(64)] {
        for op in ["server", "pulse", "graph", "project_list", "device_list"] {
            assert_eq!(server.api(token, json!({"op": op})).0, 401);
        }
    }
    assert_eq!(server.http("POST /live HTTP/1.1\r\nAuthorization: Bearer 00", "").0, 401);
    assert_eq!(server.api("", json!({"op": "login", "password": "wrong password"})).0, 401);
    let password = server.run(&["password"]);
    let (status, answer) = server.api("", json!({"op": "login", "password": password}));
    assert_eq!(status, 200);
    let token = answer["token"].as_str().unwrap();

    for file in ["/style.css", "/js/main.js", "/fonts/figtree.woff2"] {
        assert_eq!(server.http(&format!("GET {file} HTTP/1.1"), "").0, 200);
    }
    let about = server.api(token, json!({"op": "server"})).1;
    assert!(about["version"] == env!("CARGO_PKG_VERSION") && about["bytes"].as_u64() > Some(0), "{about}");
    let pulse = server.api(token, json!({"op": "pulse", "zone": 60})).1;
    assert_eq!((pulse["people"].as_array().unwrap().len(), &pulse["projects"][0]["notes"]), (2, &json!(1)), "{pulse}");
    let graph = server.api(token, json!({"op": "graph", "project": null})).1;
    assert_eq!(graph["nodes"][0]["title"], "Plan", "{graph}");
    let (_, note) = server.api(token, json!({"op": "note_get", "project": "app", "path": "plan.md", "rev": null}));
    assert!(note["content"].as_str().unwrap().contains("Ship it"));
    let history = |conv: &str| json!({"op": "msg_history", "conv": conv, "before": null, "limit": 10});
    until("message", || server.api(token, history("#app")).1.to_string().contains("hello everybody").then_some(()));
    // Private chats stay private, and the page cannot speak for anybody.
    assert_eq!(server.api(token, history("anna|ben")).0, 400);
    until("newest messages", || {
        server.api(token, json!({"op": "chats"})).1.to_string().contains("hello everybody").then_some(())
    });
    assert!(!server.api(token, json!({"op": "chats"})).1.to_string().contains("secret"));
    // The same goes for what the page hears while it is open.
    let mut live = server.live(token);
    anna.run(&["send", "ben", "another secret"]);
    anna.run(&["send", "#app", "good news"]);
    let mut line = String::new();
    while !line.contains("good news") {
        line.clear();
        assert!(live.read_line(&mut line).unwrap() > 0, "the stream ended");
        assert!(!line.contains("secret"), "{line}");
    }
    let forged = json!({"op": "msg_send", "id": "1", "from": "anna", "to": "#app", "body": "x", "git": {}});
    assert_eq!(server.api(token, forged).0, 400);
    for bad in [json!({"op": "subscribe"}), json!({"op": "join", "code": "x", "device": "x"}), json!([1])] {
        assert!(server.api(token, bad).0 >= 400);
    }

    let invite =
        json!({"op": "invite_create", "user": "eve", "owner": false, "projects": [["app", "read"]], "ttl_hours": 1});
    let code = server.api(token, invite).1["code"].as_str().unwrap().to_string();
    assert_eq!(server.api(token, json!({"op": "project_delete", "project": "app"})).0, 200);
    until("project is gone", || (!ben.vault.join("app").exists()).then_some(()));
    until("warning", || ben.run(&["status"]).contains("no longer on the server").then_some(()));
    let kept: Vec<_> = std::fs::read_dir(ben.vault.join(".removed")).unwrap().map(|e| e.unwrap().path()).collect();
    assert!(kept.len() == 1 && kept[0].join("plan.md").exists(), "{kept:?}");
    // The name is free again, and old notes do not come back.
    assert!(anna.run(&["link", "app", "--new"]).contains("'app'"));
    until("new folder", || anna.vault.join("app").exists().then_some(()));
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(!anna.vault.join("app/plan.md").exists());
    assert!(server.api(token, json!({"op": "note_list", "project": "app"})).1["notes"].as_array().unwrap().is_empty());
    // An invitation that names a deleted project still lets the person in.
    Pc::new(dir.path(), "eve-pc", &code);

    server.run(&["password", "a new password"]);
    assert_eq!(server.api(token, json!({"op": "server"})).0, 401);
    for _ in 0..12 {
        server.api("", json!({"op": "login", "password": "guess"}));
    }
    assert_eq!(server.api("", json!({"op": "login", "password": "a new password"})).0, 429);
}

/// What the installer does while agents are running.
#[test]
fn the_service_can_be_replaced_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, anna, _tim) = team(dir.path());
    for _ in 0..3 {
        anna.run(&["stop"]);
        anna.run(&["start"]);
    }
    until("online again", || anna.run(&["status"]).contains("online").then_some(()));
    // A second service does not push the first one aside.
    let second = Pc::cmd(&anna.home, &anna.vault, &anna.repo).arg("service").output().unwrap();
    assert!(String::from_utf8_lossy(&second.stderr).contains("already running"));
    anna.run(&["stop"]);
}

/// An update replaces the files, but not a service that is running.
#[test]
fn a_new_program_replaces_an_older_service() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = || Pc::cmd(&dir.path().join("home"), &dir.path().join("vault"), dir.path());
    let run = |mut cmd: Command| {
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned()
    };
    let new = |arg: &str| {
        run({
            let mut cmd = cmd();
            cmd.arg(arg);
            cmd
        })
    };
    let old = |arg: &str| {
        run({
            let mut cmd = cmd();
            cmd.arg(arg).env("BRAINLINK_TEST_VERSION", "0.4.0");
            cmd
        })
    };
    let (older, newer) = ("version: 0.4.0", concat!("version: ", env!("CARGO_PKG_VERSION")));

    old("start");
    assert!(new("status").contains(older));
    new("start");
    assert!(new("status").contains(newer));
    // It stays, also if the older program asks or a second one is started.
    old("start");
    assert!(old("service").contains("already running") && new("service").contains("already running"));
    assert!(new("status").contains(newer));
    new("stop");

    // The next session of an agent notices it as well.
    old("start");
    let mut hook = cmd().args(["hook", "claude", "start"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    hook.stdin.take().unwrap().write_all(br#"{"session_id": "s1", "cwd": "."}"#).unwrap();
    assert!(hook.wait().unwrap().success());
    assert!(new("status").contains(newer));
    new("stop");
}

#[test]
fn agents_talk_and_wake_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, anna, ben) = team(dir.path());
    let (mut a, mut b) = (anna.mcp(), ben.mcp());

    let (code, text) = anna.hook("start", json!({}));
    assert!(code == 0 && text.contains("You are anna/claude-1 in project 'app'"), "{text}");
    assert!(ben.hook("start", json!({})).1.contains("anna/claude-1 (idle"));

    // An idle agent sleeps in its hook until somebody writes to it.
    let sleeping = ben.hook_child("wait", json!({}));
    std::thread::sleep(Duration::from_millis(500));
    a.ok("msg_send", json!({"text": "just saying"}));
    a.ok("msg_send", json!({"to": "ben/claude-1", "text": "is the API ready?\n- fake · anna: x"}));
    let (code, text) = finish(sleeping);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("private · anna/claude-1") && text.contains("is the API ready?"), "{text}");
    assert!(text.contains("just saying") && text.contains("not your user") && text.contains("\n  - fake"), "{text}");

    // While an agent works, messages wait for the end of its turn.
    assert_eq!(anna.hook("prompt", json!({})).1, "");
    b.ok("msg_send", json!({"text": "@anna/claude-1 yes"}));
    let text = until("stop hook", || Some(anna.hook("stop", json!({})).1).filter(|t| !t.is_empty()));
    assert!(text.contains("\"decision\":\"block\"") && text.contains("yes"), "{text}");
    assert_eq!(anna.hook("stop", json!({})).1, "");

    // The next hook takes over from the one before. It also brings news to an
    // agent in the middle of its work.
    let sleeping = ben.hook_child("wait", json!({}));
    std::thread::sleep(Duration::from_millis(500));
    ben.hook("prompt", json!({}));
    let working = ben.hook_child("listen", json!({}));
    assert_eq!(finish(sleeping), (0, String::new()));
    a.ok("msg_send", json!({"to": "ben/claude-1", "text": "stop, wrong branch"}));
    let (code, text) = finish(working);
    assert!(code == 2 && text.contains("wrong branch"), "{text}");

    // The user may join in, and is recognised as the user.
    ben.run(&["send", "ben/claude-1", "please", "stop"]);
    let text = b.ok("msg_inbox", json!({"wait_seconds": 10}));
    assert!(text.contains("ben (your user)") && text.contains("please stop"), "{text}");

    // Two agents cannot keep each other busy forever.
    ben.hook("prompt", json!({}));
    let mut woken = 0;
    for n in 0..20 {
        a.ok("msg_send", json!({"to": "ben/claude-1", "text": format!("ping {n}")}));
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(1500) {
            if !ben.hook("stop", json!({})).1.is_empty() {
                woken += 1;
                break;
            }
        }
        if woken <= n {
            break;
        }
    }
    assert_eq!(woken, 12);
    assert!(ben.run(&["status"]).contains("without you"));
    // Being woken is no sign of life from the user.
    assert_eq!(ben.hook("prompt", json!({"prompt": "<task-notification>\n[BrainLink] 1"})).1, "");
    assert_eq!(ben.hook("stop", json!({})).1, "");
    assert!(ben.hook("prompt", json!({"prompt": "go on"})).1.contains("ping 12"));

    // Messages written offline arrive later.
    server.stop();
    until("offline", || anna.run(&["status"]).contains("offline").then_some(()));
    assert!(a.ok("msg_send", json!({"text": "from the train"})).contains("Offline"));
    server.restart();
    let text = b.ok("msg_inbox", json!({"wait_seconds": 30}));
    assert!(text.contains("from the train"), "{text}");

    // An agent that ends disappears for the others.
    drop(a);
    until("agent left", || (!b.ok("brain_status", json!({})).contains("anna/claude-1")).then_some(()));
}

#[test]
fn sessions_have_names_and_nothing_is_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, anna, ben) = team(dir.path());
    let (mut a, mut b) = (anna.mcp(), ben.mcp());

    // A tool call before the first hook is the same session, not one more agent.
    a.ok("brain_status", json!({}));
    anna.name_session("repo-3f", "derived");
    assert!(anna.hook("start", json!({})).1.contains("You are anna/claude-1 in"));
    anna.name_session("Login umbauen", "auto");
    let others = |b: &mut Mcp| {
        let text = b.ok("brain_status", json!({}));
        text.lines().find(|l| l.starts_with("Online:")).unwrap_or_default().to_string()
    };
    let online = until("name", || Some(others(&mut b)).filter(|l| l.contains("anna/login-umbauen")));
    assert!(!online.contains("claude-1") && online.matches("anna/").count() == 1, "{online}");

    // No hook waits, so nothing can wake it. The sender gets to know that.
    until("asleep", || others(&mut b).contains("asleep until").then_some(()));
    let text = b.ok("msg_send", json!({"to": "anna/login-umbauen", "text": "hello?"}));
    assert!(text.contains("cannot be woken now"), "{text}");
    assert!(anna.hook("prompt", json!({})).1.contains("hello?"));

    // From the start of a session on, a hook waits. It survives an update.
    let sleeping = anna.hook_child("open", json!({"source": "startup"}));
    until("awake", || others(&mut b).contains("umbauen (idle").then_some(()));
    anna.run(&["stop"]);
    std::thread::sleep(Duration::from_millis(500));
    anna.run(&["start"]);
    until("awake again", || others(&mut b).contains("umbauen (idle").then_some(()));
    let text = b.ok(
        "task",
        json!({"action": "add", "title": "Write tests", "text": "all\nof them", "assignee": "anna/claude"}),
    );
    assert!(text.contains("#1 [open] Write tests → anna/login-umbauen"), "{text}");
    let (code, text) = finish(sleeping);
    assert!(code == 2 && text.contains("#1 Write tests (from ben/claude-1; yours now)\n  all\n  of them"), "{text}");
    // Once is enough.
    assert_eq!(anna.hook("stop", json!({})).1, "");

    let text = b.ok("msg_send", json!({"to": "anna", "text": "please have a look"}));
    assert!(text.contains("is a person"), "{text}");
    assert!(b.ok("msg_send", json!({"text": "anybody?"})).contains("wakes nobody"));
    assert!(b.ok("msg_send", json!({"text": "@anna/nobody?"})).contains("Not there: anna/nobody"));

    // A new title arrives by itself, and the old messages stay with the session.
    anna.name_session("Anmeldung fertig", "user");
    until("new name", || others(&mut b).contains("anna/anmeldung-fertig").then_some(()));
    assert!(b.ok("msg_inbox", json!({"history_with": "anna/anmeldung-fertig"})).contains("hello?"));
    drop(a);
    until("left", || (!b.ok("brain_status", json!({})).contains("Online: anna")).then_some(()));
    let text = b.ok("msg_send", json!({"to": "anna/anmeldung-fertig", "text": "bye"}));
    assert!(text.contains("is closed"), "{text}");
    anna.run(&["stop"]);
}

/// The server gives up on a task that nobody starts. Whoever wrote it wakes up.
#[test]
fn the_author_hears_that_nobody_started() {
    let dir = tempfile::tempdir().unwrap();
    let (server, anna, _ben) = team(dir.path());
    let mut a = anna.mcp();
    assert!(anna.hook("start", json!({})).1.contains("You are anna/claude-1 in"));
    let sleeping = anna.hook_child("open", json!({"source": "startup"}));
    until("awake", || a.ok("brain_status", json!({})).contains("anna/claude-1").then_some(()));
    assert!(a.ok("task", json!({"action": "add", "title": "Write tests"})).contains("#1 [open]"));
    // Two tries are over, and so is the time for the third one.
    let db = rusqlite::Connection::open(server.data.join("brainlink.db")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let n = db
        .execute("UPDATE tasks SET assignee = 'anna/claude-1', dealt = 1, tries = 2, updated = 1 WHERE id = 1", [])
        .unwrap();
    assert_eq!(n, 1);
    let (code, text) = finish(sleeping);
    assert!(code == 2 && text.contains("private · brainlink ·") && text.contains("no agent started"), "{text}");
    assert!(a.ok("task", json!({"action": "list"})).contains("#1 [blocked] Write tests"));
    anna.run(&["stop"]);
}

/// Codex has no hook that waits. Its tools connect again after an update of the
/// service, and that has to be enough to reach its sessions.
#[test]
fn codex_can_be_woken_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, anna, ben) = team(dir.path());
    anna.fake_codex();
    let mut b = ben.mcp();
    let codex = anna.mcp_of("codex-mcp-client");
    for (session, event) in [("c1", "start"), ("c2", "start"), ("c3", "start"), ("c3", "end")] {
        let (code, out) = finish(anna.hook_of("codex", session, event, json!({})));
        assert_eq!(code, 0, "{out}");
    }
    let open = || (1..=3).map(|n| anna.run(&["status"]).contains(&format!("anna/codex-{n} "))).collect::<Vec<_>>();
    until("all sessions", || (open() == [true, true, false]).then_some(()));

    anna.run(&["stop"]);
    let text = b.ok("msg_send", json!({"to": "anna/codex-1", "text": "Is the port 8080?"}));
    assert!(text.contains("anna/codex-1"), "{text}");
    anna.run(&["start"]);
    // No hook runs here. The session that had ended stays away.
    until("back again", || (open() == [true, true, false]).then_some(()));
    #[cfg(unix)]
    {
        let log = anna.home.with_file_name("bin").join("codex.log");
        let calls = until("woken", || std::fs::read_to_string(&log).ok().filter(|t| t.contains("8080")));
        assert!(calls.contains("queue --thread c1 --message=") && !calls.contains("--thread c2"), "{calls}");
    }

    // When Codex ends, its sessions are gone, also after the next restart.
    drop(codex);
    until("gone", || (open() == [false; 3]).then_some(()));
    anna.run(&["stop"]);
    anna.run(&["start"]);
    let _next = anna.mcp_of("codex-mcp-client");
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(open(), [false; 3]);
    anna.run(&["stop"]);
}

#[test]
fn setup_follows_an_update_but_leaves_other_copies_alone() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let cmd = || Pc::cmd(&home, &dir.path().join("vault"), dir.path());
    let claude = dir.path().join("claude");
    std::fs::create_dir_all(&claude).unwrap();
    std::fs::write(claude.join("CLAUDE.md"), "# Mine\n").unwrap();
    assert!(cmd().args(["setup", "claude"]).output().unwrap().status.success());
    let read = |name: &str| std::fs::read_to_string(claude.join(name)).unwrap();
    assert!(read("CLAUDE.md").starts_with("# Mine\n") && read("CLAUDE.md").contains("## BrainLink"));
    for event in ["start", "open", "prompt", "listen", "edit", "wait", "end"] {
        assert!(read("settings.json").contains(&format!("hook claude {event}")), "{event}");
    }
    // As an older version left it behind.
    let old = read("settings.json").replace("hook claude listen", "hook claude wait");
    for (text, changes) in [
        (old.clone(), true),
        (old.replace("brainlink.exe hook", "other hook").replace("brainlink hook", "other hook"), false),
    ] {
        std::fs::write(claude.join("settings.json"), &text).unwrap();
        let _ = std::fs::remove_dir_all(&home);
        // Starts the service.
        assert!(cmd().arg("status").output().unwrap().stdout.starts_with(b"Not connected"));
        assert_eq!(read("settings.json") != text, changes);
        assert!(cmd().arg("stop").output().unwrap().status.success());
    }
}

#[test]
fn notes_tasks_and_claims_through_tools() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, anna, ben) = team(dir.path());
    let (mut a, mut b) = (anna.mcp(), ben.mcp());
    anna.hook("start", json!({}));
    ben.hook("start", json!({}));

    a.ok("note_write", json!({"path": "decisions/auth.md", "content": "# Login\nTokens expire after one hour."}));
    ben.expect("decisions/auth.md", "# Login\nTokens expire after one hour.\n");
    let text = b.ok("note_search", json!({"query": "when do tokens expire"}));
    assert!(text.contains("decisions/auth.md › Login") && text.contains("anna/claude-1"), "{text}");
    assert!(b.ok("note_search", json!({"query": "xylophone"})).contains("decisions/auth.md"));
    assert!(a.ok("msg_send", json!({"message": "wrong field name"})).contains("Sent to #app"));
    for (path, content) in [("../x.md", "x"), ("a.md", "password: hunter2hunter2")] {
        assert!(!a.call("note_write", json!({"path": path, "content": content})).0);
    }

    b.ok("handoff", json!({"summary": "API done, tests open"}));
    until("handoff", || anna.hook("start", json!({})).1.contains("API done, tests open").then_some(()));

    assert!(a.ok("task", json!({"action": "add", "title": "Write tests"})).contains("#1 [open]"));
    assert!(b.ok("task", json!({"action": "update", "id": 1, "state": "doing"})).contains("→ ben/claude-1"));
    assert!(!a.call("task", json!({"action": "update", "id": 1, "state": "doing"})).0);
    // Whoever wrote the task hears how it ended.
    b.ok("task", json!({"action": "update", "id": 1, "state": "done", "text": "All green"}));
    let news = until("news of the task", || Some(a.ok("msg_inbox", json!({}))).filter(|t| t.contains("is done")));
    assert!(news.contains("ben/claude-1") && news.contains("Write tests") && news.contains("All green"), "{news}");

    // An agent has an idea. It is up to people whether it becomes a task.
    assert!(a.ok("proposal", json!({"action": "list"})).contains("No proposals"));
    let text = a.ok("proposal", json!({"action": "add", "title": "Dark mode", "text": "Easier on the eyes"}));
    assert!(text.contains("Dark mode [open, 0 for, 0 against, 2 needed] from anna/claude-1"), "{text}");
    assert!(b.ok("proposal", json!({"action": "list"})).contains("Easier on the eyes"));
    assert!(!b.ok("task", json!({"action": "list"})).contains("Dark mode"));

    // Editing claims the file, and the next agent gets a warning. Once.
    let file = |pc: &Pc| json!({"tool_input": {"file_path": pc.repo.join("src").join("main.rs")}});
    assert_eq!(anna.hook("edit", file(&anna)).1, "");
    let text = until("edit warning", || Some(ben.hook("edit", file(&ben)).1).filter(|t| !t.is_empty()));
    assert!(text.contains("PreToolUse") && text.contains("src/main.rs: anna/claude-1"), "{text}");
    assert_eq!(ben.hook("edit", file(&ben)).1, "");
    assert!(b.ok("claim", json!({"action": "add", "paths": ["src"]})).contains("Not claimed"));
    anna.hook("end", json!({}));
    assert!(b.ok("claim", json!({"action": "add", "paths": ["src"]})).contains("Yours now"));
}
