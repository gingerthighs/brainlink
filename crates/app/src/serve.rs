//! The page and its bridge for a browser, in tests and while developing. Not
//! part of the program that people install.

use crate::bridge::{Bridge, Say, picked};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// What the real window provides: a way to the program and back.
const BRIDGE: &str = r#"
window.ipc = { postMessage: (text) => fetch("/ask", { method: "POST", body: text }) };
const left = new AbortController();
addEventListener("pagehide", () => left.abort());
(async () => {
  while (!left.signal.aborted) {
    try {
      const reader = (await fetch("/hear", { signal: left.signal })).body.pipeThrough(new TextDecoderStream()).getReader();
      for (let rest = ""; ;) {
        const { value, done } = await reader.read();
        if (done) break;
        const lines = (rest + value).split("\n");
        rest = lines.pop();
        for (const line of lines) { const [what, ...args] = JSON.parse(line); window.brainlink?.[what](...args); }
      }
    } catch { /* again */ }
    await new Promise((ok) => setTimeout(ok, 500));
  }
})();
"#;

/// Further answers, for tests.
pub type Extra = Vec<(&'static str, Box<dyn Fn() -> String + Send + Sync>)>;

pub struct Server {
    pub address: String,
    /// What a test page reports with `POST /done`.
    #[cfg_attr(not(test), expect(dead_code, reason = "only tests have a report"))]
    pub report: Receiver<String>,
}

impl Server {
    pub fn start(port: u16, extra: Extra) -> Self {
        let extra = Arc::new(extra);
        let listener = TcpListener::bind(("127.0.0.1", port)).expect("a free port");
        let address = format!("http://{}/", listener.local_addr().expect("an address"));
        // What was said while nobody listened waits for the next listener.
        let heard: Arc<Heard> = Arc::default();
        let out = heard.clone();
        let bridge = Arc::new(Bridge::new(Arc::new(move |say| {
            let line = match say {
                Say::Answer(id, value) => json!(["answer", id, value]),
                Say::Event(value) => json!(["event", value]),
                Say::Pick(id) => {
                    json!(["answer", id, picked(std::env::var_os("BRAINLINK_TEST_FOLDER").map(Into::into))])
                }
                // Here the page is all there is, so it changes at once.
                Say::Frame(own) => json!(["frame", {"own": own, "maximized": false}]),
                Say::Dark(_) | Say::Window(_) | Say::Close => return,
            };
            let (listeners, waiting) = &mut *out.lock().unwrap();
            listeners.retain(|l| l.send(line.clone()).is_ok());
            if listeners.is_empty() {
                waiting.push(line);
            }
        })));
        let (done, report) = channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (bridge, heard, done, extra) = (bridge.clone(), heard.clone(), done.clone(), extra.clone());
                std::thread::spawn(move || {
                    let _ = answer(stream, &bridge, &heard, &done, &extra);
                });
            }
        });
        Self { address, report }
    }
}

type Heard = Mutex<(Vec<Sender<Value>>, Vec<Value>)>;

fn answer(
    stream: TcpStream,
    bridge: &Bridge,
    heard: &Heard,
    done: &Sender<String>,
    extra: &Extra,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let (mut out, mut line, mut length) = (stream, String::new(), 0);
    reader.read_line(&mut line)?;
    let path = line.split(' ').nth(1).unwrap_or("/").split('?').next().unwrap_or("/").to_string();
    loop {
        line.clear();
        if reader.read_line(&mut line)? < 3 {
            break;
        }
        if let Some((_, n)) = line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
            length = n.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let body = String::from_utf8_lossy(&body).into_owned();
    let mut respond = |kind: &str, body: &[u8]| {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Security-Policy: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            brainlink_ui::CSP,
            body.len()
        );
        out.write_all(head.as_bytes()).and_then(|()| out.write_all(body))
    };
    if let Some((_, say)) = extra.iter().find(|(name, _)| *name == path) {
        return respond("text/plain; charset=utf-8", say().as_bytes());
    }
    match path.as_str() {
        "/ask" => {
            bridge.ask(&body);
            respond("text/plain", b"")
        }
        "/done" => {
            let _ = done.send(body);
            respond("text/plain", b"")
        }
        "/bridge.js" => respond("text/javascript", BRIDGE.as_bytes()),
        "/test.js" => respond("text/javascript", include_bytes!("ui_test.js")),
        "/" | "/test" => {
            let (kind, page) = brainlink_ui::file("/").expect("the page");
            let test = if path == "/test" { "<script type=\"module\" src=\"/test.js\"></script>" } else { "" };
            let page = String::from_utf8_lossy(&page).replace("<title>", "<script src=\"/bridge.js\"></script><title>");
            respond(kind, page.replace("</head>", &format!("{test}</head>")).as_bytes())
        }
        "/hear" => {
            let (say, lines) = channel();
            {
                let (listeners, waiting) = &mut *heard.lock().unwrap();
                waiting.drain(..).for_each(|line| drop(say.send(line)));
                listeners.push(say);
            }
            out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n")?;
            for line in lines {
                out.write_all(format!("{line}\n").as_bytes())?;
            }
            Ok(())
        }
        _ => match brainlink_ui::file(&path) {
            Some((kind, body)) => respond(kind, &body),
            None => out.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        },
    }
}
