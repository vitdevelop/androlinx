//! Local control socket: one JSON object per line in each direction.
//! Used by the CLI and by the popup UI.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream as StdUnixStream},
    path::PathBuf,
};

use anyhow::{Context, Result};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader as TokioBufReader},
    net::{UnixListener, UnixStream},
    sync::{mpsc, oneshot},
};

use crate::daemon::Ev;

pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ANDROLINX_SOCK") {
        return p.into();
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join("androlinx.sock")
}

pub async fn serve(hub: mpsc::Sender<Ev>) -> Result<()> {
    let path = socket_path();
    if StdUnixStream::connect(&path).is_ok() {
        anyhow::bail!("another androlinx daemon is already running on {}", path.display());
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| format!("binding {}", path.display()))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(client(stream, hub.clone()));
    }
}

async fn client(stream: UnixStream, hub: mpsc::Sender<Ev>) {
    let (r, mut w) = stream.into_split();
    let mut lines = TokioBufReader::new(r).lines();
    let (sub_tx, mut sub_rx) = mpsc::unbounded_channel::<String>();
    let mut sub_tx = Some(sub_tx);
    let mut panel = false;
    loop {
        let out = tokio::select! {
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                let Ok(cmd) = serde_json::from_str::<Value>(&line) else {
                    let _ = w.write_all(b"{\"ok\":false,\"error\":\"bad json\"}\n").await;
                    continue;
                };
                if cmd["cmd"] == "subscribe" {
                    if let Some(tx) = sub_tx.take() {
                        panel = cmd["panel"] == true;
                        if hub.send(Ev::Subscribe { tx, ui: cmd["ui"] == true, panel }).await.is_err() {
                            break;
                        }
                    }
                    continue;
                }
                let (reply, rx) = oneshot::channel();
                if hub.send(Ev::Ipc { cmd, reply }).await.is_err() {
                    break;
                }
                match rx.await {
                    Ok(v) => v.to_string(),
                    Err(_) => break,
                }
            }
            Some(line) = sub_rx.recv() => line,
        };
        if w.write_all(out.as_bytes()).await.is_err() || w.write_all(b"\n").await.is_err() {
            break;
        }
    }
    // First the channel: by that the daemon tells which windows are gone.
    drop(sub_rx);
    if panel {
        let _ = hub.send(Ev::PanelClosed).await;
    }
}

/// Blocking request used by the CLI.
pub fn request(cmd: Value) -> Result<Value> {
    let path = socket_path();
    let mut s = StdUnixStream::connect(&path).with_context(|| format!("daemon is not running ({})", path.display()))?;
    writeln!(s, "{cmd}")?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

/// Prints every state snapshot until the daemon goes away.
pub fn watch() -> Result<()> {
    let mut s = StdUnixStream::connect(socket_path()).context("daemon is not running")?;
    writeln!(s, "{}", json!({"cmd": "subscribe"}))?;
    for line in BufReader::new(s).lines() {
        println!("{}", line?);
    }
    Ok(())
}
