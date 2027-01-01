//! BrainLink server: the hub that all PCs connect to, over iroh (QUIC).

mod db;
mod graph;
mod meaning;
mod net;
mod proposals;
mod search;
mod web;

use anyhow::{Context, Result, bail};
use brainlink_proto::ticket;
use iroh::{EndpointAddr, SecretKey};
use std::path::{Path, PathBuf};

const USAGE: &str = "\
brainlink-server [serve]            run the server
brainlink-server invite USER        print an invitation for a new person or device
                 --owner            ... who may do everything
                 --project ID       ... with write access to a project (repeatable)
                 --hours N          ... valid for N hours (default 24)
brainlink-server password [NEW]     show or change the password for the web page
brainlink-server health             exit code 0 if the server is running

Environment:
  BRAINLINK_DATA       data folder (default ./data)
  BRAINLINK_PORT       UDP port (default 4817)
  BRAINLINK_WEB        address of the web page (default 0.0.0.0:4818), or 'off'
  BRAINLINK_ADVERTISE  extra addresses clients may try, e.g. 192.168.1.5:4817
  BRAINLINK_RELAY      URL of your own relay, or 'off' for direct connections only";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = PathBuf::from(std::env::var("BRAINLINK_DATA").unwrap_or_else(|_| "data".into()));
    match args.first().map(String::as_str) {
        None | Some("serve") => tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?
            .block_on(net::serve(&data)),
        Some("invite") => invite(&data, &args[1..]),
        Some("password") => {
            if let Some(new) = args.get(1) {
                web::set_password(&data, new)?;
            }
            println!("{}", web::password(&data)?);
            Ok(())
        }
        Some("health") => health(&data),
        _ => {
            println!("{USAGE}");
            Ok(())
        }
    }
}

fn invite(data: &Path, args: &[String]) -> Result<()> {
    let (mut user, mut owner, mut projects, mut hours) = (None, false, Vec::new(), 24);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--owner" => owner = true,
            "--project" => {
                let id = args.next().context("--project needs an id")?;
                projects.push((id.clone(), brainlink_proto::Access::Write));
            }
            "--hours" => hours = args.next().context("--hours needs a number")?.parse()?,
            name if !name.starts_with('-') && user.is_none() => user = Some(name.to_string()),
            other => bail!("unknown argument '{other}'\n\n{USAGE}"),
        }
    }
    let user = user.context("whom do you want to invite?")?;
    let db = db::Db::open(&data.join("brainlink.db"))?;
    println!("{}", new_invite(&db, None, data, &user, owner, &projects, hours)?.0);
    Ok(())
}

/// Creates an invitation that includes the current address of the server.
pub fn new_invite(
    db: &db::Db,
    by: Option<&db::Session>,
    data: &Path,
    user: &str,
    owner: bool,
    projects: &[(String, brainlink_proto::Access)],
    hours: u32,
) -> Result<(String, i64)> {
    let addr = std::fs::read(data.join("address.json")).context("start the server once before inviting people")?;
    let addr: EndpointAddr = serde_json::from_slice(&addr)?;
    let mut secret = [0u8; 16];
    getrandom::fill(&mut secret).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    let expires = db
        .invite(by, &secret, user, owner, projects, hours)
        .map_err(|db::Fail(_, message)| anyhow::anyhow!(message))?;
    Ok((ticket::encode(&addr, &secret), expires))
}

/// `serve` refreshes this file every 30 seconds.
fn health(data: &Path) -> Result<()> {
    let age = std::fs::metadata(data.join("alive"))?.modified()?.elapsed().unwrap_or_default();
    if age.as_secs() > 90 {
        bail!("last sign of life {} seconds ago", age.as_secs());
    }
    Ok(())
}

/// The identity of the server. Invitations and clients refer to it, so losing
/// this file means that everybody has to be invited again.
pub fn load_key(data: &Path) -> Result<SecretKey> {
    let path = data.join("server.key");
    if let Ok(bytes) = std::fs::read(&path) {
        let bytes: [u8; 32] = bytes.as_slice().try_into().context("server.key is damaged")?;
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
