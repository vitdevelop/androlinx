//! Wire protocol shared with the Android app (see docs/PROTOCOL.md).
//!
//! Transport is mutually authenticated TLS 1.3 with self-signed certificates;
//! a device's identity is the SHA-256 of its certificate. Inside the tunnel:
//!
//! ```text
//! u32 BE length (of type + payload) | u8 type | payload
//! ```

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const DEFAULT_PORT: u16 = 47110;
pub const PROTO_VERSION: u32 = 1;
pub const MDNS_SERVICE: &str = "_androlinx._tcp.local.";

pub const FRAME_JSON: u8 = 1;
/// Raw PCM, signed 16-bit little endian, 16 kHz, mono.
pub const FRAME_AUDIO: u8 = 2;
pub const MAX_FRAME: usize = 4 << 20;
pub const MAX_CLIP: usize = 1 << 20;

pub const AUDIO_RATE: u32 = 16_000;
/// 20 ms of audio.
pub const AUDIO_CHUNK: usize = 640;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    /// `ringing`, `dialing`, `active` or `held`.
    pub state: String,
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub incoming: bool,
    /// Several people merged into one call.
    #[serde(default)]
    pub conference: bool,
    /// What can be done to this call now: `hold`, `unhold`, `merge`.
    #[serde(default)]
    pub can: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    Hello {
        v: u32,
        name: String,
        kind: String,
        caps: Vec<String>,
        /// Whether the sender already has the receiver in its trusted list.
        trusted: bool,
    },
    /// Pairing decision made by the user on the sending device.
    Pair { accept: bool },
    Clip { mime: String, text: String },
    /// Full list of calls on a telephony provider.
    Calls {
        calls: Vec<Call>,
        /// What the provider can do with call audio: `full`, `listen`, `none`.
        #[serde(default)]
        audio: String,
        /// The phone controls each call by `id`: hold, merge, key tones.
        #[serde(default)]
        control: bool,
    },
    /// `answer`, `reject`, `hangup`, `dial` (with `number`); on a phone with
    /// `control` also `hold`, `unhold`, `merge` and `dtmf` (with `key`),
    /// optionally for one call `id`.
    Call {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// Client asks the provider to route call audio to it (or stop).
    /// `resume`: asked again after a lost connection, for the call it was
    /// carrying; ignored by the phone when that call is over.
    Audio {
        on: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        resume: bool,
    },
    AudioState {
        on: bool,
        #[serde(default)]
        reason: Option<String>,
        /// `full`, or `listen` when the phone can only send the caller's voice.
        #[serde(default)]
        mode: Option<String>,
    },
    /// Client asks a phone for `contacts`, `call_log`, `sms_threads` or
    /// `sms_thread` (with the thread id in `arg`).
    Query {
        what: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arg: Option<String>,
        /// Repeated in the answer, which tells several questions apart.
        #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
        reference: Option<u64>,
    },
    /// Client asks a phone to send a text message; answered with `data`
    /// named `sms_send`.
    SmsSend {
        to: String,
        text: String,
        #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
        reference: Option<u64>,
    },
    /// A text message arrived on the phone.
    Sms {
        address: String,
        #[serde(default)]
        name: String,
        text: String,
        #[serde(default)]
        time: u64,
    },
    /// The phone's answer to a `query`.
    Data {
        what: String,
        #[serde(default)]
        list: Vec<serde_json::Value>,
        #[serde(default)]
        error: Option<String>,
        /// The conversation this is, for `sms_thread`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arg: Option<String>,
        /// The `ref` of the question; missing from a phone with an older app.
        #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
        reference: Option<u64>,
    },
    Ping,
    Pong,
}

#[derive(Debug)]
pub enum Frame {
    Json(Msg),
    Audio(Vec<u8>),
}

pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Option<Frame>> {
    loop {
        let len = match r.read_u32().await {
            Ok(n) => n as usize,
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if len == 0 || len > MAX_FRAME {
            bail!("bad frame length {len}");
        }
        let ty = r.read_u8().await?;
        let mut buf = vec![0u8; len - 1];
        r.read_exact(&mut buf).await?;
        match ty {
            FRAME_JSON => match serde_json::from_slice::<Msg>(&buf) {
                Ok(m) => return Ok(Some(Frame::Json(m))),
                // Unknown message from a newer peer: skip it.
                Err(e) => log::debug!("ignoring unparsable message: {e}"),
            },
            FRAME_AUDIO => return Ok(Some(Frame::Audio(buf))),
            _ => log::debug!("ignoring unknown frame type {ty}"),
        }
    }
}

pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, f: &Frame) -> Result<()> {
    let (ty, body): (u8, std::borrow::Cow<[u8]>) = match f {
        Frame::Json(m) => (FRAME_JSON, serde_json::to_vec(m)?.into()),
        Frame::Audio(a) => (FRAME_AUDIO, a.as_slice().into()),
    };
    let mut out = Vec::with_capacity(body.len() + 5);
    out.extend_from_slice(&((body.len() + 1) as u32).to_be_bytes());
    out.push(ty);
    out.extend_from_slice(&body);
    w.write_all(&out).await?;
    w.flush().await?;
    Ok(())
}

/// Six digit code both users compare while pairing. Order independent.
pub fn pairing_code(a: &[u8; 32], b: &[u8; 32]) -> String {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut h = Sha256::new();
    h.update(b"androlinx-pair-v1");
    h.update(lo);
    h.update(hi);
    let d = h.finalize();
    let n = u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000;
    format!("{n:06}")
}

pub fn fingerprint(cert_der: &[u8]) -> [u8; 32] {
    Sha256::digest(cert_der).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_symmetric_and_stable() {
        let a = [1u8; 32];
        let b = [2u8; 32];
        assert_eq!(pairing_code(&a, &b), pairing_code(&b, &a));
        // Fixed vector, also asserted by the Android unit test.
        assert_eq!(pairing_code(&a, &b), "744382");
    }

    #[tokio::test]
    async fn frames_round_trip_and_unknown_ones_are_skipped() {
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        write_frame(&mut a, &Frame::Json(Msg::Clip { mime: "text/plain".into(), text: "héllo".into() })).await.unwrap();
        // A frame type and a message type this version does not know.
        a.write_all(&[0, 0, 0, 3, 99, 1, 2]).await.unwrap();
        let unknown = br#"{"t":"from_the_future","x":1}"#;
        a.write_all(&((unknown.len() + 1) as u32).to_be_bytes()).await.unwrap();
        a.write_all(&[FRAME_JSON]).await.unwrap();
        a.write_all(unknown).await.unwrap();
        write_frame(&mut a, &Frame::Audio(vec![7; AUDIO_CHUNK])).await.unwrap();
        drop(a);

        assert!(matches!(read_frame(&mut b).await.unwrap(), Some(Frame::Json(Msg::Clip { text, .. })) if text == "héllo"));
        assert!(matches!(read_frame(&mut b).await.unwrap(), Some(Frame::Audio(p)) if p.len() == AUDIO_CHUNK));
        assert!(read_frame(&mut b).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn oversized_frame_is_an_error() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&((MAX_FRAME as u32) + 1).to_be_bytes()).await.unwrap();
        assert!(read_frame(&mut b).await.is_err());
    }

    #[test]
    fn msg_json_shape() {
        let m = Msg::Call { action: "dial".into(), number: Some("123".into()), id: None, key: None };
        assert_eq!(serde_json::to_string(&m).unwrap(), r#"{"t":"call","action":"dial","number":"123"}"#);
        let m: Msg = serde_json::from_str(r#"{"t":"audio_state","on":false}"#).unwrap();
        assert!(matches!(m, Msg::AudioState { on: false, reason: None, mode: None }));
    }
}
