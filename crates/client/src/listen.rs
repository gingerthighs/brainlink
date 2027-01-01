//! Serves the local link (see `brainlink_proto::ipc`).

use crate::service::Service;
use crate::tools;
use anyhow::{Result, bail};
use brainlink_proto::ipc::{Caller, LocalReq, LocalRes, address};
use brainlink_proto::*;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

#[cfg(windows)]
pub async fn listen(service: Arc<Service>) -> Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let address = address();
    let mut options = ServerOptions::new();
    options.reject_remote_clients(true);
    let mut pipe = options.clone().first_pipe_instance(true).create(&address)?;
    loop {
        pipe.connect().await?;
        // The next instance has to exist before this one is handed over.
        let ready = std::mem::replace(&mut pipe, options.create(&address)?);
        let service = service.clone();
        tokio::spawn(async move {
            let _ = serve(service, ready).await;
        });
    }
}

#[cfg(not(windows))]
pub async fn listen(service: Arc<Service>) -> Result<()> {
    let address = address();
    // The lock file guarantees that no other service uses the old socket.
    let _ = std::fs::remove_file(&address);
    let listener = tokio::net::UnixListener::bind(&address)?;
    std::fs::set_permissions(&address, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    loop {
        let (stream, _) = listener.accept().await?;
        let service = service.clone();
        tokio::spawn(async move {
            let _ = serve(service, stream).await;
        });
    }
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(service: Arc<Service>, stream: S) -> Result<()> {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = BufReader::new(reader);
    loop {
        let mut line = Vec::new();
        (&mut reader).take(2 * MAX_FRAME as u64).read_until(b'\n', &mut line).await?;
        if line.last() != Some(&b'\n') {
            return Ok(());
        }
        let req: LocalReq = match serde_json::from_slice(&line) {
            Ok(req) => req,
            Err(e) => {
                write(&mut writer, &LocalRes::Error { message: e.to_string() }).await?;
                continue;
            }
        };
        match req {
            LocalReq::Watch => return watch(&service, &mut reader, &mut writer).await,
            LocalReq::Attach { caller } => {
                write(&mut writer, &LocalRes::Ok).await?;
                // After a restart of the service, this is the first sign of an agent.
                let _ = match &caller.session {
                    Some(_) => service.open(&caller).await.map(drop),
                    None => service.back(&caller).await,
                };
                let mut rest = Vec::new();
                let _ = reader.read_to_end(&mut rest).await;
                if let Some(pid) = caller.ancestors.first() {
                    service.process_ended(*pid).await;
                }
                return Ok(());
            }
            LocalReq::Wait { caller, seconds, busy } => {
                let Some(s) = service.open(&caller).await.unwrap_or_default() else {
                    write(&mut writer, &LocalRes::Nothing).await?;
                    continue;
                };
                service.set_state(&s.key, if busy { AgentState::Working } else { AgentState::Idle }, None);
                let _listening = service.listen(&s.key);
                let mut probe = [0u8; 1];
                let res = tokio::select! {
                    res = service.wait(&s.key, Duration::from_secs(seconds)) => res?,
                    // The hook was stopped. Do not hand messages to a dead process.
                    _ = reader.read(&mut probe) => return Ok(()),
                };
                let res = match res {
                    Some(text) => {
                        service.set_state(&s.key, AgentState::Working, None);
                        LocalRes::Text { text }
                    }
                    None => LocalRes::Nothing,
                };
                write(&mut writer, &res).await?;
            }
            req => {
                let res = handle(&service, req).await;
                let res = res.unwrap_or_else(|e| LocalRes::Error { message: format!("{e:#}") });
                write(&mut writer, &res).await?;
            }
        }
    }
}

async fn write<W: AsyncWrite + Unpin>(writer: &mut W, res: &LocalRes) -> Result<()> {
    let mut line = serde_json::to_vec(res)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await?;
    Ok(())
}

async fn watch<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    service: &Service,
    reader: &mut R,
    writer: &mut W,
) -> Result<()> {
    let mut events = service.events.subscribe();
    write(writer, &LocalRes::Link { connected: service.net.connected() }).await?;
    let mut probe = [0u8; 1];
    loop {
        let event = tokio::select! {
            event = events.recv() => event,
            _ = reader.read(&mut probe) => return Ok(()),
        };
        let res = match event {
            Ok(Some(event)) => LocalRes::Event { event },
            Ok(None) => LocalRes::Link { connected: service.net.connected() },
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => LocalRes::Event { event: Event::Resync },
            Err(_) => return Ok(()),
        };
        write(writer, &res).await?;
    }
}

async fn handle(service: &Arc<Service>, req: LocalReq) -> Result<LocalRes> {
    let text = |text: String| Ok(LocalRes::Text { text });
    match req {
        LocalReq::Watch | LocalReq::Attach { .. } | LocalReq::Wait { .. } => unreachable!("handled by the caller"),
        LocalReq::Chats => Ok(LocalRes::Messages { messages: service.store().chats()? }),
        LocalReq::History { conv, limit } => {
            Ok(LocalRes::Messages { messages: service.store().history(&conv, limit.min(1000))? })
        }
        LocalReq::Tools => Ok(LocalRes::Tools { tools: tools::definitions() }),
        LocalReq::Status => Ok(LocalRes::Status(service.status())),
        LocalReq::Join { code, device } => {
            let me = service.net.join(&service.home, &code, &device).await?;
            let user = me.user.clone();
            service.set_me(me)?;
            service.joined.notify_one();
            text(user)
        }
        LocalReq::Remote { req } => {
            // The app and the CLI speak for the user, with the same safety net.
            if let Req::MsgSend { from, to, body, git, .. } = req {
                return match service.send(&from, &to, &body, git).await? {
                    Some(m) => Ok(LocalRes::Remote { res: Res::Message(m) }),
                    None => Ok(LocalRes::Remote { res: Res::Ok }),
                };
            }
            Ok(LocalRes::Remote { res: service.net.request(&req).await? })
        }
        LocalReq::SessionStart { caller } => match service.open(&caller).await? {
            Some(s) => text(tools::briefing(service, &s, false).await),
            None => text(String::new()),
        },
        LocalReq::SessionEnd { caller } => {
            if let Some(s) = service.find(&caller) {
                service.close(&s.key).await;
            }
            Ok(LocalRes::Ok)
        }
        LocalReq::Woken { caller } => {
            if let Some(s) = service.open(&caller).await? {
                service.set_state(&s.key, AgentState::Working, None);
            }
            Ok(LocalRes::Ok)
        }
        LocalReq::Poll { caller, human } => poll(service, &caller, human).await,
        LocalReq::BeforeEdit { caller, files } => match service.open(&caller).await? {
            Some(s) => text(service.before_edit(&s, &files).await),
            None => text(String::new()),
        },
        LocalReq::Tool { caller, name, args } => text(tools::run(service, &caller, &name, &args).await?),
        LocalReq::Link { cwd, project, create } => {
            if !service.net.joined() {
                bail!("join a server first: brainlink join CODE");
            }
            text(service.link(Path::new(&cwd), &project, create).await?)
        }
        LocalReq::Shutdown => {
            service.stop.notify_one();
            Ok(LocalRes::Ok)
        }
    }
}

/// `human`: the user sent a prompt, so hand over everything that is new.
/// Otherwise the agent just finished, and only a message meant for it counts.
async fn poll(service: &Arc<Service>, caller: &Caller, human: bool) -> Result<LocalRes> {
    let Some(s) = service.open(caller).await? else { return Ok(LocalRes::Text { text: String::new() }) };
    let text = if human {
        service.human(&s.key);
        let list = service.take(&s.key)?;
        if list.is_empty() { String::new() } else { tools::format_messages(service, &list) }
    } else {
        service.wake(&s.key)?.unwrap_or_default()
    };
    let working = human || !text.is_empty();
    service.set_state(&s.key, if working { AgentState::Working } else { AgentState::Idle }, None);
    Ok(LocalRes::Text { text })
}
