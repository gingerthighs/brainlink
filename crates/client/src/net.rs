//! The connection to the server.

use anyhow::{Context, Result, bail};
use brainlink_proto::{ticket, *};
use iroh::endpoint::{Connection, Endpoint, IdleTimeout, QuicTransportConfig, RecvStream, presets};
use iroh::{EndpointAddr, RelayMode, RelayUrl, SecretKey};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(15);

pub struct Net {
    endpoint: Endpoint,
    /// `None` until this PC has joined a server.
    server: Mutex<Option<EndpointAddr>>,
    conn: Mutex<Option<Connection>>,
}

impl Net {
    pub async fn new(home: &Path) -> Result<Self> {
        let mut builder = Endpoint::builder(presets::N0).secret_key(load_key(home)?);
        // Same switch as on the server: your own relay, or none at all.
        match std::env::var("BRAINLINK_RELAY").ok().filter(|v| !v.is_empty()).as_deref() {
            None => {}
            Some("off") => builder = builder.relay_mode(RelayMode::Disabled),
            Some(url) => builder = builder.relay_mode(RelayMode::custom([url.parse::<RelayUrl>()?])),
        }
        // For finding out whether the relay works, where a direct path exists.
        if std::env::var_os("BRAINLINK_RELAY_ONLY").is_some() {
            builder = builder.clear_ip_transports();
        }
        // Notice a dead server soon, so agents are told instead of left waiting.
        let idle = IdleTimeout::try_from(Duration::from_secs(12))?;
        let transport = QuicTransportConfig::builder().max_idle_timeout(Some(idle)).build();
        let endpoint = builder.transport_config(transport).bind().await?;
        let server = match std::fs::read(home.join("server.json")) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes).context("server.json is damaged")?),
            Err(_) => None,
        };
        Ok(Self { endpoint, server: Mutex::new(server), conn: Mutex::default() })
    }

    pub fn joined(&self) -> bool {
        self.server.lock().unwrap().is_some()
    }

    fn current(&self) -> Option<Connection> {
        self.conn.lock().unwrap().clone().filter(|c| c.close_reason().is_none())
    }

    pub fn connected(&self) -> bool {
        self.current().is_some()
    }

    /// How the traffic flows right now: kind of path and round trip time.
    pub fn path(&self) -> (String, Option<u32>) {
        let Some(conn) = self.current() else { return (String::new(), None) };
        for path in conn.paths().iter() {
            if path.is_selected() {
                let kind = if path.is_relay() { "relay" } else { "direct" };
                return (kind.into(), Some(path.rtt().as_millis() as u32));
            }
        }
        ("connecting".into(), None)
    }

    pub async fn connect(&self) -> Result<()> {
        let addr = self.server.lock().unwrap().clone().context("this PC has not joined a server")?;
        let conn = tokio::time::timeout(TIMEOUT, self.endpoint.connect(addr, ALPN)).await??;
        *self.conn.lock().unwrap() = Some(conn);
        Ok(())
    }

    pub fn disconnect(&self) {
        if let Some(conn) = self.conn.lock().unwrap().take() {
            conn.close(0u32.into(), b"bye");
        }
    }

    /// Redeems an invitation and remembers the server.
    pub async fn join(&self, home: &Path, code: &str, device: &str) -> Result<Me> {
        let (addr, _) = ticket::decode(code).context("this is not an invitation code")?;
        let conn = tokio::time::timeout(TIMEOUT, self.endpoint.connect(addr.clone(), ALPN))
            .await
            .map_err(|_| anyhow::anyhow!("server not reachable"))??;
        match request(&conn, &Req::Join { code: code.trim().into(), device: device.into() }).await? {
            Res::Me(me) => {
                std::fs::write(home.join("server.json"), serde_json::to_vec(&addr)?)?;
                *self.server.lock().unwrap() = Some(addr);
                *self.conn.lock().unwrap() = Some(conn);
                Ok(me)
            }
            Res::Error { message, .. } => bail!(message),
            _ => bail!("unexpected answer"),
        }
    }

    /// Fails at once while offline, so nobody waits for a dead connection.
    pub async fn request(&self, req: &Req) -> Result<Res> {
        let conn = self.current().context("offline: the server is not reachable right now")?;
        request(&conn, req).await
    }

    pub async fn subscribe(&self) -> Result<Events> {
        let conn = self.current().context("offline")?;
        let (mut send, recv) = conn.open_bi().await?;
        send.write_all(&serde_json::to_vec(&Req::Subscribe)?).await?;
        send.finish()?;
        Ok(Events { recv })
    }

    pub async fn close(&self) {
        self.disconnect();
        let _ = tokio::time::timeout(Duration::from_secs(3), self.endpoint.close()).await;
    }
}

async fn request(conn: &Connection, req: &Req) -> Result<Res> {
    let bytes = tokio::time::timeout(TIMEOUT, async {
        let (mut send, mut recv) = conn.open_bi().await?;
        send.write_all(&serde_json::to_vec(req)?).await?;
        send.finish()?;
        anyhow::Ok(recv.read_to_end(MAX_FRAME).await?)
    })
    .await
    .map_err(|_| anyhow::anyhow!("the server did not answer in time"))??;
    Ok(serde_json::from_slice(&bytes)?)
}

pub struct Events {
    recv: RecvStream,
}

impl Events {
    /// Not cancel safe: drop the stream if this future is dropped.
    pub async fn next(&mut self) -> Result<Event> {
        loop {
            let mut len = [0u8; 4];
            self.recv.read_exact(&mut len).await?;
            let len = u32::from_be_bytes(len) as usize;
            if len > MAX_FRAME {
                bail!("event is too large");
            }
            let mut bytes = vec![0u8; len];
            self.recv.read_exact(&mut bytes).await?;
            // A newer server may send events that this version does not know.
            if let Ok(event) = serde_json::from_slice(&bytes) {
                return Ok(event);
            }
        }
    }
}

/// The identity of this PC. Whoever has this file can act as this device.
fn load_key(home: &Path) -> Result<SecretKey> {
    let path = home.join("device.key");
    if let Ok(bytes) = std::fs::read(&path) {
        let bytes: [u8; 32] = bytes.as_slice().try_into().context("device.key is damaged")?;
        return Ok(SecretKey::from_bytes(&bytes));
    }
    let key = SecretKey::generate();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(&path)?, &key.to_bytes())?;
    Ok(key)
}
