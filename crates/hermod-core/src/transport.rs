//! The connection to the server: QUIC when it gets through, else the
//! WebSocket. Both carry the same messages; over QUIC audio goes as
//! datagrams, so a lost frame is skipped instead of holding up the rest,
//! and the connection survives moving between networks.
//!
//! The server's QUIC certificate is checked like any HTTPS site's (a Let's
//! Encrypt certificate, say), or, when the discovery document gives a
//! SHA-256, must be exactly that one: a server that made its own.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use bytes::{BufMut, Bytes, BytesMut};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hermod_proto::{FRAME_BINARY, FRAME_TEXT, MAX_FRAME, QUIC_ALPN};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tokio_util::codec::{FramedRead, FramedWrite, LengthDelimitedCodec};

/// How long a message may wait to be taken by the server.
const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// How long QUIC gets to answer before the WebSocket is used instead.
const QUIC_WAIT: Duration = Duration::from_secs(3);
/// Keep-alives keep NAT mappings open and show the link is alive. A
/// server that vanished without closing the connection (a crash, a
/// cable) sends nothing, and silence is the only sign.
///
/// QUIC takes the shorter of the two sides' idle timeouts, so [`IDLE`]
/// is the server's too. A phone with its screen off sleeps: its timers
/// stop and it sends nothing, not even these keep-alives, until a packet
/// wakes it. What keeps the connection then is the server's keep-alive,
/// every [`SERVER_KEEP_ALIVE`]: each one wakes the phone, which answers.
/// So [`IDLE`] must outlast two of those, or a sleeping phone loses the
/// connection every time and reconnects on waking. It was 20 seconds,
/// under the server's 25, and phones did exactly that.
///
/// A dead server is noticed sooner than [`IDLE`] all the same: nothing
/// heard from it for [`QUIC_SILENCE`] while this side's clock runs. That
/// clock (tokio's, the monotonic one) stops while the phone sleeps, so
/// sleeping never counts as silence; the server's clock does not stop.
/// While awake, a keep-alive every [`KEEP_ALIVE`] has the server answer
/// twice within [`QUIC_SILENCE`], and keeps the mappings of most NATs.
const KEEP_ALIVE: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_secs(60);
const QUIC_SILENCE: Duration = Duration::from_secs(20);
/// How often [`QUIC_SILENCE`] is checked.
const SILENCE_CHECK: Duration = Duration::from_secs(2);
/// How often the server sends QUIC keep-alives (hermod-protocol,
/// "QUIC").
const SERVER_KEEP_ALIVE: Duration = Duration::from_secs(25);
// One of the server's keep-alives may be lost on the way without
// ending the connection of a sleeping phone.
const _: () = assert!(
    IDLE.as_secs() >= 2 * SERVER_KEEP_ALIVE.as_secs(),
    "a sleeping phone would lose its QUIC connection"
);
// Awake, the server answers two keep-alives before silence counts.
const _: () = assert!(KEEP_ALIVE.as_secs() * 2 <= QUIC_SILENCE.as_secs());
const _: () = assert!(QUIC_SILENCE.as_secs() < IDLE.as_secs());
/// Over the WebSocket, the server pings every 25 seconds: nothing at all
/// for this long, and it is gone, though nothing said so. Without it a
/// dead server was only noticed when something was sent.
const WS_SILENCE: Duration = Duration::from_secs(60);

/// A message either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Frame {
    Text(String),
    Binary(Vec<u8>),
}

/// Where a server takes QUIC, from its discovery document.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct QuicDoc {
    pub port: u16,
    /// The host, when not the WebSocket's.
    #[serde(default)]
    pub host: Option<String>,
    /// The certificate's SHA-256 (hex) when the server made its own.
    #[serde(default)]
    pub cert_sha256: Option<String>,
}

/// QUIC links lost (not closed by the server) this many times within
/// [`QUIC_LOSS_WINDOW`] mean QUIC does not hold on this network.
const QUIC_LOSSES: usize = 2;
const QUIC_LOSS_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Then the WebSocket is used instead for this long.
const WEBSOCKET_FOR: Duration = Duration::from_secs(30 * 60);

/// Whether to try QUIC first, from how QUIC links ended lately.
///
/// Some networks drop the mapping of a quiet UDP flow sooner than the
/// server's keep-alives come (carrier NATs, some after only seconds).
/// With the phone asleep, QUIC then dies between keep-alives, every
/// time, and trying QUIC again only loses it again. TCP mappings last
/// minutes to hours, so there the WebSocket holds. A single loss, as
/// when the phone changes networks, changes nothing.
///
/// Losses are counted by the monotonic clock, which stops while a phone
/// sleeps, so losses on waking count close together; the time on the
/// WebSocket by the wall clock, so QUIC is tried again after half an
/// hour however long the phone slept.
#[derive(Debug, Default)]
pub(crate) struct QuicTrust {
    losses: Vec<Instant>,
    websocket_until: Option<std::time::SystemTime>,
}

impl QuicTrust {
    /// Whether the next connection may try QUIC.
    pub(crate) fn allowed(&mut self) -> bool {
        self.allowed_at(std::time::SystemTime::now())
    }

    fn allowed_at(&mut self, now: std::time::SystemTime) -> bool {
        match self.websocket_until {
            Some(until) if now < until => false,
            Some(_) => {
                self.websocket_until = None;
                tracing::info!("trying QUIC again");
                true
            }
            None => true,
        }
    }

    /// A QUIC link was lost: it broke or went silent.
    pub(crate) fn lost(&mut self) {
        self.lost_at(Instant::now(), std::time::SystemTime::now());
    }

    fn lost_at(&mut self, now: Instant, wall: std::time::SystemTime) {
        self.losses
            .retain(|at| now.saturating_duration_since(*at) < QUIC_LOSS_WINDOW);
        self.losses.push(now);
        if self.losses.len() >= QUIC_LOSSES {
            self.losses.clear();
            self.websocket_until = Some(wall + WEBSOCKET_FOR);
            tracing::info!(
                minutes = WEBSOCKET_FOR.as_secs() / 60,
                "QUIC keeps dropping on this network: using the WebSocket"
            );
        }
    }
}

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Only the isolated release fixture enables this mode. The two test
/// devices take turns. These counters contain no packet or identity.
#[cfg(feature = "voice-timing")]
pub mod handoff {
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::Instant;

    #[derive(Clone, Copy, Default)]
    pub struct Times {
        pub packets: usize,
        pub datagrams: usize,
        pub last: Option<Instant>,
        pub end: Option<Instant>,
    }

    static TIMING: Mutex<Option<Times>> = Mutex::new(None);
    static EVERY: AtomicUsize = AtomicUsize::new(0);

    pub fn start(mixed: bool) {
        EVERY.store(if mixed { 3 } else { 0 }, Ordering::Relaxed);
        *TIMING.lock().unwrap() = Some(Times::default());
    }
    pub fn active() -> bool {
        TIMING.lock().unwrap().is_some()
    }
    pub fn take() -> Times {
        EVERY.store(0, Ordering::Relaxed);
        TIMING.lock().unwrap().take().unwrap()
    }
    pub(crate) fn fallback() -> bool {
        let n = EVERY.load(Ordering::Relaxed);
        n != 0
            && TIMING
                .lock()
                .unwrap()
                .is_some_and(|t| (t.packets + 1).is_multiple_of(n))
    }
    pub(crate) fn sent(datagram: bool) {
        if let Some(t) = TIMING.lock().unwrap().as_mut() {
            t.last = Some(Instant::now());
            t.packets += 1;
            t.datagrams += usize::from(datagram);
        }
    }
    pub(crate) fn ended() {
        if let Some(t) = TIMING.lock().unwrap().as_mut() {
            t.end = Some(Instant::now());
        }
    }
}

// One per connection, so the QUIC variant's size does not matter.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Link {
    Quic {
        endpoint: quinn::Endpoint,
        conn: quinn::Connection,
        out: FramedWrite<quinn::SendStream, LengthDelimitedCodec>,
        inc: FramedRead<quinn::RecvStream, LengthDelimitedCodec>,
        /// The server closed the connection: what it sent before that is
        /// still read from the stream, then the link is over.
        over: bool,
        /// When the server was last heard, by this side's clock, and how
        /// many packets had come then ([`QUIC_SILENCE`]).
        heard: tokio::time::Instant,
        packets: u64,
    },
    Ws {
        tx: SplitSink<Ws, Message>,
        rx: SplitStream<Ws>,
        /// When the server was last heard: the silence allowed counts
        /// from there, not from each wait, which other work interrupts.
        heard: tokio::time::Instant,
    },
}

/// Connects to the server at `websocket`, over QUIC first when `quic`
/// says how.
pub(crate) async fn connect(websocket: &str, quic: Option<&QuicDoc>) -> anyhow::Result<Link> {
    if let Some(doc) = quic {
        match tokio::time::timeout(QUIC_WAIT, connect_quic(websocket, doc)).await {
            Ok(Ok(link)) => {
                tracing::info!("connected over QUIC");
                return Ok(link);
            }
            Ok(Err(e)) => tracing::info!("QUIC failed, using the WebSocket: {e:#}"),
            Err(_) => tracing::info!("no QUIC answer, using the WebSocket (UDP blocked?)"),
        }
    }
    // Nothing bigger than the protocol allows is taken in.
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME + 1))
        .max_frame_size(Some(MAX_FRAME + 1));
    // On Android the system checks the certificate (see `platform_tls`);
    // elsewhere native-tls does.
    #[cfg(target_os = "android")]
    let connector = Some(tokio_tungstenite::Connector::Rustls(Arc::new(
        platform_tls()?,
    )));
    #[cfg(not(target_os = "android"))]
    let connector = None;
    let (ws, _) =
        // Nagle's algorithm off: a message leaves as it is written. It
        // could wait up to 40 ms for more to fill a packet.
        tokio_tungstenite::connect_async_tls_with_config(websocket, Some(config), true, connector)
            .await
            .with_context(|| format!("Could not connect to {websocket}"))?;
    tracing::info!("connected over the WebSocket");
    let (tx, rx) = ws.split();
    Ok(Link::Ws {
        tx,
        rx,
        heard: tokio::time::Instant::now(),
    })
}

/// TLS checked by the system's own certificate checks, through
/// rustls-platform-verifier: on Android, where OpenSSL has no trust store.
#[cfg(target_os = "android")]
fn platform_tls() -> anyhow::Result<rustls::ClientConfig> {
    use rustls_platform_verifier::BuilderVerifierExt;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()?
        .with_no_client_auth())
}

/// An HTTP client builder; on Android its TLS is rustls with the system's
/// certificate checks, as for the WebSocket.
pub(crate) fn http_client() -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder();
    #[cfg(target_os = "android")]
    let builder = builder.tls_backend_rustls();
    builder
}

fn codec() -> LengthDelimitedCodec {
    LengthDelimitedCodec::builder()
        .length_field_type::<u32>()
        .max_frame_length(MAX_FRAME + 1)
        .new_codec()
}

fn frame(kind: u8, body: &[u8]) -> Bytes {
    let mut f = BytesMut::with_capacity(body.len() + 1);
    f.put_u8(kind);
    f.put_slice(body);
    f.freeze()
}

/// The QUIC connection's keep-alive and idle timeout (see [`IDLE`]).
fn quic_transport() -> anyhow::Result<quinn::TransportConfig> {
    let mut transport = quinn::TransportConfig::default();
    transport
        .keep_alive_interval(Some(KEEP_ALIVE))
        .max_idle_timeout(Some(IDLE.try_into()?))
        // We open the one stream; the server may not open any.
        .max_concurrent_bidi_streams(0u32.into())
        .max_concurrent_uni_streams(0u32.into());
    Ok(transport)
}

async fn connect_quic(websocket: &str, doc: &QuicDoc) -> anyhow::Result<Link> {
    let url = reqwest::Url::parse(websocket)?;
    let host = match &doc.host {
        Some(h) => h.clone(),
        None => url
            .host_str()
            .context("no host")?
            .trim_matches(['[', ']'])
            .to_string(),
    };
    let addr: SocketAddr = tokio::net::lookup_host((host.as_str(), doc.port))
        .await?
        .next()
        .context("the QUIC host has no address")?;

    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?;
    let mut tls = match &doc.cert_sha256 {
        Some(hex) => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pin {
                // A SHA-256 fingerprint in hex.
                sha256: hex::decode(hex)
                    .ok()
                    .filter(|b| b.len() == 32)
                    .context("the certificate fingerprint is not valid")?,
                provider,
            }))
            .with_no_client_auth(),
        None => {
            use rustls_platform_verifier::BuilderVerifierExt;
            builder.with_platform_verifier()?.with_no_client_auth()
        }
    };
    tls.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    let mut config = quinn::ClientConfig::new(Arc::new(
        quinn::crypto::rustls::QuicClientConfig::try_from(tls)?,
    ));
    config.transport_config(Arc::new(quic_transport()?));

    let local: SocketAddr = if addr.is_ipv6() {
        "[::]:0".parse()?
    } else {
        "0.0.0.0:0".parse()?
    };
    let mut endpoint = quinn::Endpoint::client(local)?;
    endpoint.set_default_client_config(config);
    let conn = endpoint.connect(addr, &host)?.await?;
    let (send, recv) = conn.open_bi().await?;
    Ok(Link::Quic {
        endpoint,
        conn,
        out: FramedWrite::new(send, codec()),
        inc: FramedRead::new(recv, codec()),
        over: false,
        heard: tokio::time::Instant::now(),
        packets: 0,
    })
}

/// Measures outgoing turns over one connection, about a second at a time,
/// for [`crate::adapt`] to judge whether the connection keeps up with
/// the quality and the packets it is sent in: over QUIC, by the packets
/// lost, the round trip and how fast the connection takes data, as
/// quinn counts them; over the WebSocket, by audio that took long to
/// hand over, as TCP backs up. Nothing of the sound is measured.
#[derive(Debug, Default)]
pub(crate) struct TurnHealth {
    // Lives on one connection. A pause between grants has no running clock.
    active: Option<(Instant, Option<QuicCounts>)>,
    carried: u32,
    elapsed: Duration,
    totals: QuicCounts,
    sends: u32,
    slow: u32,
}

/// QUIC's packets lost and sent, and the bytes sent.
#[derive(Debug, Clone, Copy, Default)]
struct QuicCounts {
    lost: u64,
    sent: u64,
    bytes: u64,
}

impl TurnHealth {
    const SLOW_SEND: Duration = Duration::from_millis(60);
    const WINDOW: Duration = Duration::from_secs(1);

    pub(crate) fn begin(&mut self, link: &Link) {
        self.active = Some((Instant::now(), link.quic_counts()));
    }

    pub(crate) fn sent(&mut self, took: Duration) {
        if self.active.is_some() {
            self.sends += 1;
            self.slow += u32::from(took > Self::SLOW_SEND);
        }
    }

    pub(crate) fn window(&mut self, link: &Link) -> Option<crate::adapt::Window> {
        let (since, _) = self.active?;
        if self.sends < crate::adapt::LEAST_SENDS || self.elapsed + since.elapsed() < Self::WINDOW {
            return None;
        }
        let now = Instant::now();
        let counts = link.quic_counts();
        let window = self.finish(now, counts, link.quic_path());
        self.active = Some((now, counts));
        window
    }

    pub(crate) fn rest(&mut self, link: &Link) -> Option<crate::adapt::Window> {
        self.finish(Instant::now(), link.quic_counts(), link.quic_path())
    }

    // Accumulate only the deltas while sending each turn. The idle gap
    // and other traffic between turns cannot inflate the available room.
    fn finish(
        &mut self,
        now: Instant,
        counts: Option<QuicCounts>,
        path: Option<(Duration, u64)>,
    ) -> Option<crate::adapt::Window> {
        let (since, start) = self.active.take()?;
        if self.sends == self.carried {
            return None;
        }
        self.elapsed += now.duration_since(since);
        if let Some((a, b)) = start.zip(counts) {
            self.totals.lost += b.lost.saturating_sub(a.lost);
            self.totals.sent += b.sent.saturating_sub(a.sent);
            self.totals.bytes += b.bytes.saturating_sub(a.bytes);
        }
        if self.sends < crate::adapt::LEAST_SENDS {
            self.carried = self.sends;
            return None;
        }
        let measured = std::mem::take(self);
        let took = measured.elapsed.as_secs_f64().max(0.001);
        Some(crate::adapt::Window {
            sends: measured.sends,
            slow: measured.slow,
            lost: measured.totals.lost,
            sent: measured.totals.sent,
            rtt: path.map(|(rtt, _)| rtt),
            room: path.and_then(|(rtt, cwnd)| Self::room(measured.totals.bytes, took, rtt, cwnd)),
        })
    }

    /// How many times what was sent the connection takes: its
    /// congestion window over its round trip, as bytes a second,
    /// divided by the `bytes` that went out in `took` seconds.
    fn room(bytes: u64, took: f64, rtt: Duration, cwnd: u64) -> Option<f64> {
        let (rtt, sent) = (rtt.as_secs_f64(), bytes as f64 / took);
        (rtt > 0.0 && sent > 0.0).then(|| cwnd as f64 / rtt / sent)
    }
}

impl Link {
    /// QUIC's counts so far, as quinn keeps them.
    fn quic_counts(&self) -> Option<QuicCounts> {
        match self {
            Link::Quic { conn, .. } => {
                let stats = conn.stats();
                Some(QuicCounts {
                    lost: stats.path.lost_packets,
                    sent: stats.path.sent_packets,
                    bytes: stats.udp_tx.bytes,
                })
            }
            Link::Ws { .. } => None,
        }
    }

    /// QUIC's round trip and congestion window now, as quinn estimates
    /// them.
    fn quic_path(&self) -> Option<(Duration, u64)> {
        match self {
            Link::Quic { conn, .. } => Some((conn.rtt(), conn.stats().path.cwnd)),
            Link::Ws { .. } => None,
        }
    }

    pub(crate) fn is_quic(&self) -> bool {
        matches!(self, Link::Quic { .. })
    }

    /// Sends a message. A server that stops taking them (a full TCP
    /// window, no QUIC stream credit) would otherwise stop the app from
    /// doing anything else, logging out included: after a while the
    /// session ends instead.
    pub(crate) async fn send(&mut self, f: Frame) -> anyhow::Result<()> {
        tokio::time::timeout(SEND_TIMEOUT, self.send_now(f))
            .await
            .map_err(|_| anyhow::anyhow!("the server stopped taking messages"))?
    }

    async fn send_now(&mut self, f: Frame) -> anyhow::Result<()> {
        match self {
            Link::Ws { tx, .. } => {
                let msg = match f {
                    Frame::Text(t) => Message::Text(t.into()),
                    Frame::Binary(b) => Message::Binary(b.into()),
                };
                #[cfg(feature = "voice-timing")]
                let binary = matches!(msg, Message::Binary(_));
                tx.send(msg).await?;
                #[cfg(feature = "voice-timing")]
                if binary {
                    handoff::sent(false);
                }
            }
            Link::Quic { conn, out, .. } => match f {
                Frame::Text(t) => out.send(frame(FRAME_TEXT, t.as_bytes())).await?,
                Frame::Binary(b) => {
                    #[cfg(feature = "voice-timing")]
                    let fallback = handoff::fallback();
                    #[cfg(not(feature = "voice-timing"))]
                    let fallback = false;
                    let datagram =
                        !fallback && conn.send_datagram(Bytes::copy_from_slice(&b)).is_ok();
                    if !datagram {
                        out.send(frame(FRAME_BINARY, &b)).await?;
                    }
                    #[cfg(feature = "voice-timing")]
                    handoff::sent(datagram);
                }
            },
        }
        Ok(())
    }

    /// The next message; None once the server closed the connection, an
    /// error when it broke.
    pub(crate) async fn recv(&mut self) -> Option<Result<Frame, String>> {
        match self {
            Link::Ws { rx, heard, .. } => loop {
                let Ok(next) = tokio::time::timeout_at(*heard + WS_SILENCE, rx.next()).await else {
                    return Some(Err("the server stopped answering".into()));
                };
                *heard = tokio::time::Instant::now();
                return match next? {
                    Ok(Message::Text(t)) => Some(Ok(Frame::Text(t.to_string()))),
                    Ok(Message::Binary(b)) => Some(Ok(Frame::Binary(b.to_vec()))),
                    Ok(Message::Close(_)) => None,
                    Ok(_) => continue,
                    Err(e) => Some(Err(e.to_string())),
                };
            },
            Link::Quic {
                conn,
                inc,
                over,
                heard,
                packets,
                ..
            } => loop {
                tokio::select! {
                    // Audio that has arrived goes first: the message ending
                    // a turn is sent after its audio, and must not be taken
                    // ahead of it when both are waiting.
                    biased;
                    d = conn.read_datagram(), if !*over => match d {
                        Ok(d) => return Some(Ok(Frame::Binary(d.to_vec()))),
                        // The connection is over: closed by the server, or
                        // broken. What the server sent before closing (why
                        // it closed, say) may still wait in the stream, and
                        // is read first.
                        Err(
                            quinn::ConnectionError::ApplicationClosed(_)
                            | quinn::ConnectionError::LocallyClosed,
                        ) => *over = true,
                        Err(e) => return Some(Err(e.to_string())),
                    },
                    f = inc.next() => return match f? {
                        // Nothing more in a stream whose connection closed.
                        Err(_) if *over => None,
                        Ok(f) => match f.split_first() {
                            Some((&FRAME_TEXT, body)) => match std::str::from_utf8(body) {
                                Ok(t) => Some(Ok(Frame::Text(t.to_string()))),
                                Err(_) => continue,
                            },
                            Some((&FRAME_BINARY, body)) => Some(Ok(Frame::Binary(body.to_vec()))),
                            _ => continue,
                        },
                        Err(e) => Some(Err(e.to_string())),
                    },
                    _ = tokio::time::sleep(SILENCE_CHECK) => {
                        let now = conn.stats().udp_rx.datagrams;
                        if now != *packets {
                            *packets = now;
                            *heard = tokio::time::Instant::now();
                        } else if heard.elapsed() >= QUIC_SILENCE {
                            return Some(Err("the server stopped answering".into()));
                        }
                    },
                }
            },
        }
    }

    /// Closes the connection without waiting for the server: for one
    /// that has stopped answering. Over QUIC it is told, if it can still
    /// hear; a WebSocket is just dropped.
    pub(crate) fn abort(&mut self) {
        if let Link::Quic { conn, .. } = self {
            conn.close(0u32.into(), b"bye");
        }
    }

    pub(crate) async fn close(&mut self) {
        match self {
            Link::Ws { tx, .. } => {
                let _ = tx.send(Message::Close(None)).await;
            }
            Link::Quic {
                endpoint,
                conn,
                out,
                ..
            } => {
                let _ = out.get_mut().finish();
                conn.close(0u32.into(), b"bye");
                let _ = tokio::time::timeout(Duration::from_secs(1), endpoint.wait_idle()).await;
            }
        }
    }
}

/// Accepts exactly the certificate with this SHA-256: a server's own,
/// vouched for by its discovery document.
#[derive(Debug)]
struct Pin {
    sha256: Vec<u8>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        use sha2::Digest;
        if sha2::Sha256::digest(end_entity).as_slice() == self.sha256 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "the server's certificate is not the one its discovery document gives".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 only".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        // The server must still prove it holds the certificate's key.
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod quic_trust_tests {
    use super::*;
    use std::time::SystemTime;

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn one_loss_keeps_quic() {
        let (t, w) = (Instant::now(), SystemTime::now());
        let mut trust = QuicTrust::default();
        assert!(trust.allowed_at(w));
        trust.lost_at(t, w);
        assert!(trust.allowed_at(w + MIN));
    }

    #[test]
    fn losses_far_apart_keep_quic() {
        let (t, w) = (Instant::now(), SystemTime::now());
        let mut trust = QuicTrust::default();
        trust.lost_at(t, w);
        trust.lost_at(t + QUIC_LOSS_WINDOW + MIN, w + QUIC_LOSS_WINDOW + MIN);
        assert!(trust.allowed_at(w + QUIC_LOSS_WINDOW + MIN));
    }

    #[test]
    fn losses_close_together_use_the_websocket_for_a_while() {
        let (t, w) = (Instant::now(), SystemTime::now());
        let mut trust = QuicTrust::default();
        trust.lost_at(t, w);
        trust.lost_at(t + 3 * MIN, w + 3 * MIN);
        assert!(!trust.allowed_at(w + 3 * MIN));
        assert!(!trust.allowed_at(w + 3 * MIN + WEBSOCKET_FOR - MIN));
        // Then QUIC again, with the count started over: one more loss
        // is not enough to leave it.
        assert!(trust.allowed_at(w + 3 * MIN + WEBSOCKET_FOR));
        trust.lost_at(t + 40 * MIN, w + 40 * MIN);
        assert!(trust.allowed_at(w + 40 * MIN));
    }
}

#[cfg(test)]
mod quic_sleep_tests {
    use super::*;

    /// The server's QUIC idle timeout (hermod-server's `quic.rs`).
    const SERVER_IDLE: Duration = Duration::from_secs(90);

    /// A server as hermod-server sets up QUIC: its keep-alive and idle
    /// timeout. Sends where it listens, then, when asked, whether its
    /// side of the connection was closed and why.
    fn server(
        listening: std::sync::mpsc::Sender<(SocketAddr, String)>,
        ask: tokio::sync::oneshot::Receiver<()>,
        answer: std::sync::mpsc::Sender<Option<String>>,
    ) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            let made = rcgen::generate_simple_self_signed(vec!["hermod.test".into()]).unwrap();
            let cert = made.cert.der().clone();
            let sha = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&cert));
            let key = rustls::pki_types::PrivatePkcs8KeyDer::from(made.signing_key.serialize_der());
            let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
            let mut tls = rustls::ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![cert], key.into())
                .unwrap();
            tls.alpn_protocols = vec![QUIC_ALPN.to_vec()];
            let mut config = quinn::ServerConfig::with_crypto(Arc::new(
                quinn::crypto::rustls::QuicServerConfig::try_from(tls).unwrap(),
            ));
            let mut transport = quinn::TransportConfig::default();
            transport
                .max_idle_timeout(Some(SERVER_IDLE.try_into().unwrap()))
                .keep_alive_interval(Some(SERVER_KEEP_ALIVE));
            config.transport_config(Arc::new(transport));
            let endpoint = quinn::Endpoint::server(config, "127.0.0.1:0".parse().unwrap()).unwrap();
            listening
                .send((endpoint.local_addr().unwrap(), sha))
                .unwrap();
            let conn = endpoint.accept().await.unwrap().await.unwrap();
            let _ = ask.await;
            answer
                .send(conn.close_reason().map(|e| e.to_string()))
                .unwrap();
        });
    }

    /// A phone with its screen off: the app's timers stop, and it sends
    /// nothing, while the server's keep-alives still arrive and wake it.
    /// The connection is still there when it wakes. With an idle timeout
    /// under the server's keep-alive, both sides had dropped it.
    #[test]
    fn a_sleeping_phone_keeps_its_quic_connection() {
        let (listening_tx, listening) = std::sync::mpsc::channel();
        let (ask, asked) = tokio::sync::oneshot::channel();
        let (answer_tx, answer) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || server(listening_tx, asked, answer_tx));
        let (addr, sha) = listening.recv().unwrap();

        // The phone's engine: it runs only inside block_on, as an app
        // runs only while the phone is awake.
        let phone = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        // The connection is dropped inside it at the end.
        let _phone = phone.enter();
        let doc = QuicDoc {
            port: addr.port(),
            host: Some("127.0.0.1".into()),
            cert_sha256: Some(sha),
        };
        let mut link = phone
            .block_on(connect_quic("wss://hermod.test/", &doc))
            .unwrap();
        let Link::Quic { conn, .. } = &link else {
            panic!("not QUIC");
        };
        let conn = conn.clone();

        // Asleep past the old 20-second timeout and the server's first
        // keep-alive.
        std::thread::sleep(SERVER_KEEP_ALIVE + Duration::from_secs(5));
        // Awake: the keep-alive waiting is taken and answered, and the
        // engine reads on. Here the clock ran on while asleep, as it does
        // not on a phone, and the sleep still does not count as silence.
        let read =
            phone.block_on(async { tokio::time::timeout(SILENCE_CHECK * 2, link.recv()).await });
        assert!(read.is_err(), "{read:?}");

        assert_eq!(conn.close_reason().map(|e| e.to_string()), None);
        ask.send(()).unwrap();
        assert_eq!(answer.recv().unwrap(), None, "the server dropped it");
        server.join().unwrap();
    }
}

#[cfg(test)]
mod health_tests {
    use super::*;

    #[test]
    fn short_turns_share_measurements_without_idle_time_or_unrelated_packets() {
        let mut health = TurnHealth::default();
        let start = Instant::now();
        let path = Some((Duration::from_millis(50), 1000));
        for (i, sends) in [4u64, 3, 0, 3].into_iter().enumerate() {
            // All counters advance during the long idle intervals.
            let before = 100_000 * i as u64;
            let at = start + Duration::from_secs(90 * i as u64);
            health.active = Some((
                at,
                Some(QuicCounts {
                    lost: before,
                    sent: before,
                    bytes: before,
                }),
            ));
            for _ in 0..sends {
                health.sent(Duration::ZERO);
            }
            let measured = health.finish(
                at + Duration::from_millis(if sends == 0 { 2500 } else { sends * 100 }),
                Some(QuicCounts {
                    lost: before + 1,
                    sent: before + sends,
                    bytes: before + 1000 * sends,
                }),
                path,
            );
            if i < 3 {
                assert!(measured.is_none());
            } else {
                let w = measured.unwrap();
                assert_eq!((w.sends, w.slow, w.lost, w.sent), (10, 0, 3, 10));
                assert_eq!(w.room, Some(2.0));
                assert_eq!(w.rtt, Some(Duration::from_millis(50)));
            }
        }
        assert!(health.finish(start, None, None).is_none());
        assert_eq!(health.sends, 0);
    }

    #[test]
    fn a_reconnect_drops_short_turns_and_a_fresh_socket_counts_only_its_sends() {
        let mut health = TurnHealth::default();
        let at = Instant::now();
        let send = |h: &mut TurnHealth, count: u32, slow: bool| {
            h.active = Some((at, None));
            for _ in 0..count {
                h.sent(Duration::from_millis(if slow { 61 } else { 1 }));
            }
            h.finish(at + Duration::from_millis(100), None, None)
        };
        assert!(send(&mut health, 9, true).is_none());
        // A new connection owns a new accumulator.
        let mut next = TurnHealth::default();
        assert!(send(&mut next, 1, false).is_none());
        let w = send(&mut next, 9, false).unwrap();
        assert_eq!((w.sends, w.slow, w.rtt, w.room), (10, 0, None, None));
        let w = send(&mut health, 1, false).unwrap();
        assert_eq!((w.sends, w.slow), (10, 9));
    }

    #[test]
    fn repeated_short_turns_can_recover_a_step_without_counting_the_idle_minutes() {
        use crate::adapt::{Adapt, Moved, Window};
        let mut adapt = Adapt::default();
        let poor = Window {
            sends: 10,
            slow: 1,
            ..Window::default()
        };
        assert_eq!(adapt.window(&poor, 2), Some(Moved::Down));

        let mut health = TurnHealth::default();
        let mut at = Instant::now();
        // The first measurement after a step is skipped, then ten
        // consecutive good measurements are required.
        for window in 0..=10 {
            for n in [4, 3, 3] {
                health.active = Some((at, None));
                for _ in 0..n {
                    health.sent(Duration::ZERO);
                }
                let sample = health.finish(at + Duration::from_millis(240 * n), None, None);
                at += Duration::from_secs(60);
                if let Some(sample) = sample {
                    assert_eq!(
                        adapt.window(&sample, 2),
                        (window == 10).then_some(Moved::Up)
                    );
                }
            }
            assert_eq!(adapt.level(), usize::from(window < 10));
        }
    }

    #[test]
    fn how_much_more_a_connection_takes_than_was_sent() {
        let ms = Duration::from_millis;
        // 14 kB went out in a second. A window of 12 kB at a round
        // trip of 50 ms takes 240 kB a second: 17 times that.
        let room = TurnHealth::room(14_000, 1.0, ms(50), 12_000).unwrap();
        assert!((17.0..17.3).contains(&room), "{room}");
        // The same window at 600 ms takes 20 kB a second: not half as
        // much again.
        let room = TurnHealth::room(14_000, 1.0, ms(600), 12_000).unwrap();
        assert!((1.4..1.5).contains(&room), "{room}");
        // Nothing sent, or no round trip measured yet: nothing to say.
        assert_eq!(TurnHealth::room(0, 1.0, ms(50), 12_000), None);
        assert_eq!(TurnHealth::room(14_000, 1.0, ms(0), 12_000), None);
    }
}
