//! Blocking helpers for the short-lived commands.

use anyhow::{Context, Result, bail};
use brainlink_proto::ipc::{Client, LocalReq, LocalRes};
use brainlink_proto::{Req, Res};
use std::time::Duration;

/// Connects to the service and starts it if it is not running.
pub fn connect() -> Result<Client> {
    Client::connect().or_else(|_| start())
}

/// Like `connect`, but does not put up with a service of an older version.
pub fn renew() -> Result<Client> {
    let mut client = connect()?;
    if client.outdated().unwrap_or(false) {
        client = start()?;
    }
    Ok(client)
}

/// The new service asks an older one to make room, which takes a moment.
fn start() -> Result<Client> {
    crate::sys::spawn_service().context("could not start the BrainLink service")?;
    for _ in 0..200 {
        std::thread::sleep(Duration::from_millis(50));
        if let Ok(mut client) = Client::connect()
            && matches!(client.outdated(), Ok(false))
        {
            return Ok(client);
        }
    }
    // An old service is still better than none.
    Client::connect().context("the BrainLink service did not start, see 'brainlink service'")
}

pub fn call(req: &LocalReq) -> Result<LocalRes> {
    match connect()?.call(req)? {
        LocalRes::Error { message } => bail!(message),
        res => Ok(res),
    }
}

pub fn remote(req: Req) -> Result<Res> {
    match call(&LocalReq::Remote { req })? {
        LocalRes::Remote { res: Res::Error { message, .. } } => bail!(message),
        LocalRes::Remote { res } => Ok(res),
        _ => bail!("unexpected answer"),
    }
}
