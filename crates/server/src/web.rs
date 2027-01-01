//! The web page for whoever runs the server: people, devices, projects, and a
//! look at notes, chat and tasks.
//!
//! It answers the same requests as the apps do, as JSON over `POST /api`, and
//! `POST /live` keeps sending events, one JSON document per line. The
//! page signs in with the password of the server and then sends a token that is
//! derived from it. The token is no cookie on purpose: cookies are shared by all
//! programs on the same host, whatever their port.

use crate::db::{Audience, Session};
use crate::net::Server;
use anyhow::Result;
use brainlink_proto::{ErrorCode, Event, Req, Res};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, Limited, channel::Channel};
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use std::convert::Infallible;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::broadcast::error::RecvError;

const MAX_BODY: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 64;
/// Wrong passwords per minute, for everybody together.
const MAX_FAILURES: u32 = 10;
/// Keeps the connection open through proxies, and notices when it is gone.
const KEEP_ALIVE: Duration = Duration::from_secs(25);

struct Web {
    server: Arc<Server>,
    failures: Mutex<(Instant, u32)>,
}

/// The password for the web page. Created on first use.
pub fn password(data: &Path) -> Result<String> {
    let path = data.join("web.password");
    if let Ok(text) = std::fs::read_to_string(&path) {
        return Ok(text.trim().to_string());
    }
    let mut random = [0u8; 15];
    getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    let password = data_encoding::BASE32_NOPAD.encode(&random).to_lowercase();
    set_password(data, &password)?;
    println!("password for the web page: {password}");
    Ok(password)
}

pub fn set_password(data: &Path, password: &str) -> Result<()> {
    anyhow::ensure!(password.trim().len() >= 10, "please use at least 10 characters");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(data.join("web.password"))?;
    Ok(std::io::Write::write_all(&mut file, password.trim().as_bytes())?)
}

/// Changing the password makes all tokens invalid.
fn token(password: &str) -> blake3::Hash {
    blake3::Hash::from_bytes(blake3::derive_key("brainlink 2027 web token v1", password.as_bytes()))
}

pub async fn serve(server: Arc<Server>, listener: TcpListener) -> Result<()> {
    password(&server.data)?;
    let web = Arc::new(Web { server, failures: Mutex::new((Instant::now(), 0)) });
    let slots = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    loop {
        let slot = slots.clone().acquire_owned().await?;
        let Ok((stream, _)) = listener.accept().await else {
            // Out of file handles, for example. Trying again at once would spin.
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        let web = web.clone();
        tokio::spawn(async move {
            let live = Arc::new(AtomicBool::new(false));
            let in_use = live.clone();
            let service = hyper::service::service_fn(move |req| {
                let (web, live) = (web.clone(), live.clone());
                async move { Ok::<_, Infallible>(web.answer(req, live).await) }
            });
            let connection = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(15))
                .serve_connection(TokioIo::new(stream), service);
            let mut connection = std::pin::pin!(connection);
            // Idle connections must not use up all slots, but live ones may stay.
            while tokio::time::timeout(Duration::from_secs(300), &mut connection).await.is_err() {
                if !in_use.load(Ordering::Relaxed) {
                    break;
                }
            }
            drop(slot);
        });
    }
}

type Answer = Response<BoxBody<Bytes, Infallible>>;

fn reply(status: StatusCode, kind: &'static str, body: impl Into<Bytes>) -> Answer {
    respond(status, kind, Full::new(body.into()).boxed())
}

fn respond(status: StatusCode, kind: &'static str, body: BoxBody<Bytes, Infallible>) -> Answer {
    let mut res = Response::new(body);
    *res.status_mut() = status;
    for (name, value) in [
        (header::CONTENT_TYPE, kind),
        (header::CONTENT_SECURITY_POLICY, brainlink_ui::CSP),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-cache"),
    ] {
        res.headers_mut().insert(name, HeaderValue::from_static(value));
    }
    res
}

fn data(status: StatusCode, value: &impl serde::Serialize) -> Answer {
    reply(status, "application/json", serde_json::to_vec(value).unwrap_or_default())
}

fn problem(status: StatusCode, message: &str) -> Answer {
    data(status, &json!({"type": "error", "message": message}))
}

/// The token of a request, if it has one.
fn given(req: &Request<Incoming>) -> Option<blake3::Hash> {
    let value = req.headers().get(header::AUTHORIZATION)?.to_str().ok()?;
    blake3::Hash::from_hex(value.strip_prefix("Bearer ")?).ok()
}

impl Web {
    async fn answer(&self, req: Request<Incoming>, live: Arc<AtomicBool>) -> Answer {
        match (req.method(), req.uri().path()) {
            (&Method::POST, "/api") => self.api(req).await,
            (&Method::POST, "/live") => match password(&self.server.data) {
                Ok(password) if given(&req) == Some(token(&password)) => self.live(live),
                _ => problem(StatusCode::UNAUTHORIZED, "please sign in"),
            },
            (&Method::GET, path) => match brainlink_ui::file(path) {
                Some((kind, body)) => reply(StatusCode::OK, kind, body.into_owned()),
                None => problem(StatusCode::NOT_FOUND, "not found"),
            },
            _ => problem(StatusCode::NOT_FOUND, "not found"),
        }
    }

    fn live(&self, open: Arc<AtomicBool>) -> Answer {
        let (mut out, body) = Channel::<Bytes, Infallible>::new(16);
        let mut events = self.server.events.subscribe();
        open.store(true, Ordering::Relaxed);
        tokio::spawn(async move {
            loop {
                let line = match tokio::time::timeout(KEEP_ALIVE, events.recv()).await {
                    // Private chats are nobody else's business.
                    Ok(Ok((Audience::Users(..), _))) => continue,
                    Ok(Ok((_, event))) => serde_json::to_vec(&event).unwrap_or_default(),
                    Ok(Err(RecvError::Lagged(_))) => serde_json::to_vec(&Event::Resync).unwrap_or_default(),
                    Ok(Err(RecvError::Closed)) => break,
                    Err(_) => Vec::new(),
                };
                if out.send_data(Bytes::from([line, vec![b'\n']].concat())).await.is_err() {
                    break;
                }
            }
            open.store(false, Ordering::Relaxed);
        });
        respond(StatusCode::OK, "application/x-ndjson", body.boxed())
    }

    async fn api(&self, req: Request<Incoming>) -> Answer {
        let given = given(&req);
        let body = tokio::time::timeout(Duration::from_secs(20), Limited::new(req.into_body(), MAX_BODY).collect());
        let Ok(Ok(body)) = body.await else {
            return problem(StatusCode::BAD_REQUEST, "request is too big or too slow");
        };
        let Ok(value) = serde_json::from_slice::<Value>(&body.to_bytes()) else {
            return problem(StatusCode::BAD_REQUEST, "this is not JSON");
        };
        let Ok(password) = password(&self.server.data) else {
            return problem(StatusCode::INTERNAL_SERVER_ERROR, "the password cannot be read, see the server log");
        };
        let token = token(&password);
        let op = value["op"].as_str().unwrap_or_default();
        if op == "login" {
            return self.login(value["password"].as_str().unwrap_or_default(), token);
        }
        // Comparing hashes takes the same time for every wrong token.
        if given != Some(token) {
            return problem(StatusCode::UNAUTHORIZED, "please sign in");
        }
        if op == "server" {
            return match self.about() {
                Ok(value) => data(StatusCode::OK, &value),
                Err(e) => problem(StatusCode::INTERNAL_SERVER_ERROR, &format!("{e:#}")),
            };
        }
        // Owner of everything, but nobody in particular: this session cannot
        // write in anybody's name or read private chats.
        let session = Session { device: "web".into(), device_name: "web".into(), user: String::new(), owner: true };
        let res = match serde_json::from_value::<Req>(value) {
            Ok(Req::Join { .. } | Req::Subscribe) | Err(_) => {
                return problem(StatusCode::BAD_REQUEST, "request not understood");
            }
            Ok(req) => self.server.handle(&session, req).unwrap_or_else(|e| Res::Error { code: e.0, message: e.1 }),
        };
        let status = match &res {
            Res::Error { code: ErrorCode::Internal, .. } => StatusCode::INTERNAL_SERVER_ERROR,
            Res::Error { .. } => StatusCode::BAD_REQUEST,
            _ => StatusCode::OK,
        };
        data(status, &res)
    }

    fn login(&self, given: &str, token: blake3::Hash) -> Answer {
        let mut failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        if failures.0.elapsed() > Duration::from_secs(60) {
            *failures = (Instant::now(), 0);
        }
        if failures.1 >= MAX_FAILURES {
            return problem(StatusCode::TOO_MANY_REQUESTS, "too many attempts, please wait a minute");
        }
        if self::token(given.trim()) != token {
            failures.1 += 1;
            return problem(StatusCode::UNAUTHORIZED, "wrong password");
        }
        data(StatusCode::OK, &json!({"token": token.to_hex().as_str()}))
    }

    fn about(&self) -> Result<Value> {
        let size = |name: &str| std::fs::metadata(self.server.data.join(name)).map_or(0, |m| m.len());
        Ok(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "repo": env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://github.com/"),
            "uptime": self.server.started.elapsed().as_secs(),
            "bytes": size("brainlink.db") + size("brainlink.db-wal"),
        }))
    }
}
