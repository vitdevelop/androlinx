//! TCP/TLS plumbing: the listener, outgoing dial loops and per-connection tasks.

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use anyhow::{anyhow, Result};
use rustls::pki_types::ServerName;
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot, Notify},
    time::timeout,
};
use tokio_rustls::{TlsAcceptor, TlsConnector};

use crate::{
    daemon::{Dial, Ev},
    proto::{fingerprint, read_frame, write_frame, Frame},
    tls::Identity,
};

static NEXT_CONN: AtomicU64 = AtomicU64::new(1);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Peers ping every few seconds; silence this long means the link is dead.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

pub async fn listen(listener: TcpListener, me: Arc<Identity>, hub: mpsc::Sender<Ev>) -> Result<()> {
    let acceptor = TlsAcceptor::from(me.server_config()?);
    loop {
        let (tcp, addr) = listener.accept().await?;
        let acceptor = acceptor.clone();
        let hub = hub.clone();
        tokio::spawn(async move {
            let _ = tcp.set_nodelay(true);
            let tls = match timeout(HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => return log::debug!("handshake with {addr} failed: {e}"),
                Err(_) => return log::debug!("handshake with {addr} timed out"),
            };
            let cert = tls.get_ref().1.peer_certificates().and_then(|c| c.first()).map(|c| fingerprint(c));
            match cert {
                Some(peer) => run_conn(tls, peer, addr.to_string(), false, hub).await,
                None => log::debug!("{addr} sent no certificate"),
            }
        });
    }
}

/// Keeps a connection to `addr` alive for as long as the hub wants one.
pub async fn dial_loop(addr: String, me: Arc<Identity>, hub: mpsc::Sender<Ev>) {
    let Ok(cfg) = me.client_config() else { return };
    let connector = TlsConnector::from(cfg);
    loop {
        let (reply, rx) = oneshot::channel();
        if hub.send(Ev::ShouldDial { addr: addr.clone(), reply }).await.is_err() {
            return;
        }
        match rx.await {
            Ok(Dial::Go) => {
                if let Err(e) = dial_once(&addr, &connector, &hub).await {
                    log::debug!("dial {addr}: {e:#}");
                }
            }
            Ok(Dial::Wait) => {}
            Ok(Dial::Stop) | Err(_) => return,
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
}

async fn dial_once(addr: &str, connector: &TlsConnector, hub: &mpsc::Sender<Ev>) -> Result<()> {
    let tcp = timeout(HANDSHAKE_TIMEOUT, TcpStream::connect(addr)).await.map_err(|_| anyhow!("connect timed out"))??;
    let _ = tcp.set_nodelay(true);
    let name = ServerName::try_from("androlinx")?;
    let tls = timeout(HANDSHAKE_TIMEOUT, connector.connect(name, tcp)).await.map_err(|_| anyhow!("handshake timed out"))??;
    let peer = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first())
        .map(|c| fingerprint(c))
        .ok_or_else(|| anyhow!("no peer certificate"))?;
    run_conn(tls, peer, addr.to_string(), true, hub.clone()).await;
    Ok(())
}

async fn run_conn<S>(stream: S, peer: [u8; 32], addr: String, dialed: bool, hub: mpsc::Sender<Ev>)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let conn = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
    let (mut r, mut w) = tokio::io::split(stream);
    let (tx, mut rx) = mpsc::channel::<Frame>(256);
    let kill = Arc::new(Notify::new());

    let writer = tokio::spawn(async move {
        while let Some(f) = rx.recv().await {
            if write_frame(&mut w, &f).await.is_err() {
                break;
            }
        }
        let _ = w.shutdown().await;
    });

    if hub.send(Ev::Up { conn, peer, addr, dialed, tx, kill: kill.clone() }).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            _ = kill.notified() => break,
            res = timeout(READ_TIMEOUT, read_frame(&mut r)) => match res {
                Ok(Ok(Some(frame))) => {
                    if hub.send(Ev::Frame { conn, frame }).await.is_err() {
                        break;
                    }
                }
                Ok(Ok(None)) => break,
                Ok(Err(e)) => { log::debug!("conn {conn}: {e:#}"); break }
                Err(_) => { log::debug!("conn {conn}: timed out"); break }
            },
        }
    }
    let _ = hub.send(Ev::Down { conn }).await;
    // Lets queued frames (such as a pairing rejection) go out before closing.
    let _ = timeout(Duration::from_secs(2), writer).await;
}
