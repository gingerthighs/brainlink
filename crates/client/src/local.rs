//! Blocking helpers for the short-lived commands.

use anyhow::{Context, Result, bail};
use brainlink_proto::ipc::{Client, LocalReq, LocalRes};
use brainlink_proto::{Req, Res};
use std::time::Duration;

/// Connects to the service and starts it if it is not running.
pub fn connect() -> Result<Client> {
    if let Ok(client) = Client::connect() {
        return Ok(client);
    }
    crate::sys::spawn_service().context("could not start the BrainLink service")?;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(50));
        if let Ok(client) = Client::connect() {
            return Ok(client);
        }
    }
    bail!("the BrainLink service did not start, see 'brainlink service'")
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
