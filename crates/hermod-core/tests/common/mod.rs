//! What the engine's tests share: a real server run for one test, and
//! clients driving the engine with a fake microphone and speaker.
#![allow(dead_code)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hermod_core::audio::Tone;
use hermod_core::engine::{self, Command, Event, Login, Mic, Secret, Speaker};
use hermod_proto::Target;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub const PASSWORD: &str = "test password";

/// The server program the tests run: `HERMOD_SERVER`, or the
/// `test-server` build (optimized, with debug assertions) of the
/// hermod-server repository checked out next to this one.
pub fn server_binary() -> PathBuf {
    if let Ok(path) = std::env::var("HERMOD_SERVER") {
        return path.into();
    }
    let exe = format!("hermod-server{}", std::env::consts::EXE_SUFFIX);
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../hermod-server/target/test-server")
        .join(exe);
    assert!(
        path.exists(),
        "these tests run a real server: build it in the hermod-server repository \
         (cargo build --profile test-server -p hermod-server-bin), or set HERMOD_SERVER to the program. Looked for {}",
        path.display()
    );
    path
}

/// A server running for one test, stopped when dropped. Derefs to its
/// address, `127.0.0.1:port`.
pub struct Server {
    pub addr: String,
    pub child: Child,
    pub config: PathBuf,
    /// Where its log goes, if it is kept for the test to read.
    pub log: Option<PathBuf>,
    /// How far off its clock runs, in seconds: a debug build of the
    /// server reads it ([`Server::start_again_with_clock`]).
    pub clock_offset: i64,
    pub _dir: tempfile::TempDir,
    /// Its port, which no other test program takes meanwhile.
    _port: PortClaim,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl std::ops::Deref for Server {
    type Target = str;
    fn deref(&self) -> &str {
        &self.addr
    }
}

impl std::fmt::Display for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.addr)
    }
}

/// The server program, set to run with `config`.
fn server_command(config: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(server_binary());
    // CI and containers often run as root.
    command
        .env("HERMOD_ALLOW_ROOT", "1")
        .arg("--config")
        .arg(config);
    command
}

/// Starts the server program serving, its log to `log` or to the test's
/// own output when `HERMOD_TEST_LOG` is set.
fn spawn_server(config: &Path, log: Option<&Path>, clock_offset: i64) -> Child {
    let stderr = match log {
        Some(file) => std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .unwrap()
            .into(),
        None if std::env::var_os("HERMOD_TEST_LOG").is_some() => Stdio::inherit(),
        None => Stdio::null(),
    };
    let mut command = server_command(config);
    if log.is_some() {
        // A captured log must exercise the configured level even when
        // the developer has a quieter RUST_LOG for interactive runs.
        command.env_remove("RUST_LOG");
    }
    command
        .env("HERMOD_TEST_CLOCK_OFFSET", clock_offset.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .unwrap()
}

impl Server {
    /// Waits until the server takes connections.
    async fn listening(&mut self) {
        for _ in 0..400 {
            // Another program's server on the port would answer too.
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!("the server for {} stopped with {status}", self.addr);
            }
            if tokio::net::TcpStream::connect(&self.addr).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the server did not start listening on {}", self.addr);
    }

    /// Stops the server at once, as a crash or a power cut would.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Asks the server to stop, as `systemctl stop` does, and waits until
    /// it has: it tells its connections it is restarting first.
    #[cfg(unix)]
    pub fn stop(&mut self) {
        let pid = rustix::process::Pid::from_child(&self.child);
        rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
        let status = self.child.wait().unwrap();
        assert!(status.success(), "the server stopped with {status}");
    }

    /// Starts the server again after [`Server::kill`] or [`Server::stop`]:
    /// the same database, the same address.
    pub async fn start_again(&mut self) {
        self.child = spawn_server(&self.config, self.log.as_deref(), self.clock_offset);
        self.listening().await;
    }

    /// Starts the server again with its clock `offset` seconds off: ahead
    /// when positive.
    pub async fn start_again_with_clock(&mut self, offset: i64) {
        self.kill();
        self.clock_offset = offset;
        self.start_again().await;
    }

    /// The files of the server's database, read while it is stopped.
    pub fn database_copy(&self) -> Vec<(PathBuf, Vec<u8>)> {
        self.database_files()
            .into_iter()
            .map(|path| {
                let bytes = std::fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect()
    }

    /// Puts an older copy of the database back while the server is
    /// stopped, as a server restored from a backup would have it: it
    /// forgets everything that happened since, and says other things
    /// happened instead.
    pub fn restore_database(&self, copy: &[(PathBuf, Vec<u8>)]) {
        for path in self.database_files() {
            std::fs::remove_file(path).unwrap();
        }
        for (path, bytes) in copy {
            std::fs::write(path, bytes).unwrap();
        }
    }

    fn database_files(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.config.parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| {
                path.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("hermod.db"))
            })
            .collect()
    }

    /// Runs a command of the server program on this server's database,
    /// such as `user passwd`, giving it `stdin`.
    pub fn run(&self, args: &[&str], stdin: &str) {
        let mut child = server_command(&self.config)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let done = child.wait_with_output().unwrap();
        assert!(
            done.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    }
}

pub async fn start_server() -> Server {
    start_server_for("example.org", false).await
}

/// Starts a server for `domain` with accounts Kim, Sam and Rae (its
/// owner, and so an admin).
/// With `advertise`, its discovery document gives its own address as the
/// WebSocket URL, as a server on another host than its domain would.
pub async fn start_server_for(domain: &str, advertise: bool) -> Server {
    start_server_with(domain, advertise, true).await
}

/// As [`start_server_for`], with QUIC (on a free local port) or without.
pub async fn start_server_with(domain: &str, advertise: bool, quic: bool) -> Server {
    start_server_configured(domain, advertise, quic, "").await
}

/// Sends the engine's log to the test's own output, which the test
/// runner prints only for a test that fails. By default that is the
/// engine's warnings alone, so a failure in CI shows why the engine
/// held or dropped something; `HERMOD_TEST_LOG` sets the filter
/// instead, and with it the test servers write their own logs too.
fn init_test_log(filter: Option<&str>) {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter.unwrap_or("hermod_core=warn"))
        .with_ansi(false)
        .with_test_writer()
        .try_init();
}

/// As [`start_server_with`], with `extra` added to the config file.
pub async fn start_server_configured(
    domain: &str,
    advertise: bool,
    quic: bool,
    extra: &str,
) -> Server {
    let log = std::env::var("HERMOD_TEST_LOG").ok();
    init_test_log(log.as_deref());
    let level = if log.is_some() { "info" } else { "warn" };
    start_server_logging(domain, advertise, quic, extra, level, false).await
}

/// As [`start_server_configured`], logging at `level`; with `keep_log`,
/// into a file the test can read ([`Server::log`]).
pub async fn start_server_logging(
    domain: &str,
    advertise: bool,
    quic: bool,
    extra: &str,
    level: &str,
    keep_log: bool,
) -> Server {
    start_server_on(own_port(), domain, advertise, quic, extra, level, keep_log).await
}

/// A domain no test server answers for: the others are told to look for
/// it where nothing listens.
pub const UNREACHABLE: &str = "example.com.hermod.test";

/// Starts a server for each of `domains`, which must be under `.test`:
/// each federates and knows where the others are. `more` gives lines to
/// add to a domain's `[federation]` table, such as a block list.
pub async fn start_federated(domains: &[&str], more: impl Fn(&str) -> String) -> Vec<Server> {
    let log = std::env::var("HERMOD_TEST_LOG").ok();
    init_test_log(log.as_deref());
    let level = if log.is_some() { "info" } else { "warn" };
    let claims: Vec<PortClaim> = domains.iter().map(|_| own_port()).collect();
    let ports: Vec<u16> = claims.iter().map(|c| c.port).collect();
    let mut servers = Vec::new();
    for ((domain, port), claim) in domains.iter().zip(&ports).zip(claims) {
        let peers: String = domains
            .iter()
            .zip(&ports)
            .filter(|(other, _)| other != &domain)
            .map(|(other, port)| format!("\"{other}\" = \"http://127.0.0.1:{port}\"\n"))
            .collect();
        // Nobody here is new to anybody: the limits are the full ones.
        let extra = format!(
            "\n[federation]\nenabled = true\nendpoint = \"http://127.0.0.1:{port}/s2s/1\"\n{}\n\
             [federation.limits]\nnew_peer_percent = 100\n\n\
             [federation.test_peers]\n{peers}\"{UNREACHABLE}\" = \"http://127.0.0.1:9\"\n",
            more(domain)
        );
        servers.push(start_server_on(claim, domain, false, true, &extra, level, false).await);
    }
    servers
}

async fn start_server_on(
    claim: PortClaim,
    domain: &str,
    advertise: bool,
    quic: bool,
    extra: &str,
    level: &str,
    keep_log: bool,
) -> Server {
    // All test servers, including those with a captured log, start clients
    // with in-memory settings. Never load or change the tester's audio choices.
    hermod_core::audio_settings::in_memory_only();
    let addr = format!("127.0.0.1:{}", claim.port);
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("hermod.toml");
    let websocket = if advertise {
        format!("websocket_url = \"ws://{addr}/ws\"\n")
    } else {
        String::new()
    };
    // No pushes, unless `extra` turns them on.
    let push = if extra.contains("[push]") {
        ""
    } else {
        "[push]\nenabled = false\n\n"
    };
    // Public creation always needs a local server Admin or Owner.
    // Tests of channel rules supply their own settings.
    // A short restart estimate: the apps wait that long before they come
    // back after the server is stopped on purpose.
    std::fs::write(
        &config,
        format!(
            "[server]\ndomain = \"{domain}\"\nbind = \"{addr}\"\nrestart_seconds = 1\n{websocket}\n\
             [database]\npath = \"hermod.db\"\n\n{push}\
             [quic]\n{quic}\n\n\
             [logging]\nlevel = \"{level}\"\n{extra}",
            quic = if quic {
                "bind = \"127.0.0.1:0\""
            } else {
                "enabled = false"
            }
        ),
    )
    .unwrap();
    let log = keep_log.then(|| dir.path().join("server.log"));
    let mut server = Server {
        addr,
        // Replaced below: the accounts are made first.
        child: server_command(&config)
            .arg("--version")
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
        config,
        log,
        clock_offset: 0,
        _dir: dir,
        _port: claim,
    };
    let _ = server.child.wait();
    for (name, admin) in [("Kim", false), ("Sam", false), ("Bo", false), ("Rae", true)] {
        let mut args = vec!["user", "add", name, "--password-stdin"];
        if admin {
            args.push("--owner");
        }
        server.run(&args, &format!("{PASSWORD}\n"));
    }
    server.start_again().await;
    server
}

/// How long a test waits for a login.
pub const LOGIN_WAIT: Duration = Duration::from_secs(30);

/// How long [`Client::wait`] gives the event it waits for, from when the
/// wait starts. Long, so a busy machine does not fail a step that is only
/// slow; a step that never comes still fails. A test about how soon
/// something happens says so with an assertion of its own.
pub const WAIT: Duration = Duration::from_secs(20);

/// A wait that took longer than this is written to the test's output,
/// and does not fail: slow, not hung.
const SLOW: Duration = Duration::from_secs(5);

/// What each talk was started at: its quality and its packets' length.
pub type Talks = Arc<
    Mutex<
        Vec<(
            hermod_core::audio::Quality,
            hermod_core::audio::PacketLength,
            u64,
        )>,
    >,
>;

/// Sends three frames when a turn starts and the end marker when it stops,
/// like the real encoder, and keeps what each turn was started at.
pub struct FakeMic(
    pub UnboundedSender<hermod_core::audio::MicPacket>,
    pub Talks,
);

impl Mic for FakeMic {
    fn begin_turn(
        &self,
        tag: u64,
        quality: hermod_core::audio::Quality,
        length: hermod_core::audio::PacketLength,
    ) {
        self.1.lock().unwrap().push((quality, length, tag));
        for i in 1..=3u8 {
            let _ = self.0.send((tag, vec![i; 10]));
        }
    }
    fn end_turn(&self, tag: u64, _flush: bool) {
        let _ = self.0.send((tag, Vec::new()));
    }
}

/// A microphone that panics the first time a turn starts, as a fault in
/// the engine would, and works after.
pub struct FaultyMic {
    pub mic: FakeMic,
    pub faulted: std::sync::atomic::AtomicBool,
}

impl Mic for FaultyMic {
    fn begin_turn(
        &self,
        tag: u64,
        quality: hermod_core::audio::Quality,
        length: hermod_core::audio::PacketLength,
    ) {
        if !self.faulted.swap(true, std::sync::atomic::Ordering::SeqCst) {
            panic!("a deliberate fault in the engine, for the test");
        }
        self.mic.begin_turn(tag, quality, length);
    }
    fn end_turn(&self, tag: u64, flush: bool) {
        self.mic.end_turn(tag, flush);
    }
}

/// Writes down what it was asked to play.
#[derive(Clone, Default)]
pub struct FakeSpeaker(pub Arc<Mutex<Vec<String>>>);

impl Speaker for FakeSpeaker {
    fn voice_started(&mut self, _stream: u32, codec: hermod_core::audio::Codec) {
        // Opus, as nearly every turn is, says only "start".
        let line = match codec {
            hermod_core::audio::Codec::Opus => "start".to_string(),
            other => format!("start {other:?}"),
        };
        self.0.lock().unwrap().push(line);
    }
    fn voice_frame(&mut self, _stream: u32, _seq: u32, payload: &[u8]) {
        self.0.lock().unwrap().push(format!("frame {}", payload[0]));
    }
    fn voice_ended(&mut self, _stream: u32) {
        self.0.lock().unwrap().push("end".into());
    }
    fn tone(&mut self, tone: Tone) {
        self.0.lock().unwrap().push(format!("tone {tone:?}"));
    }
    fn hush(&mut self, on: bool) {
        self.0.lock().unwrap().push(format!("hush {on}"));
    }
    fn voice_gain(&mut self, _stream: u32, gain: f32) {
        self.0.lock().unwrap().push(format!("gain {gain}"));
    }
    fn duck(&mut self, gain: Option<f32>) {
        self.0.lock().unwrap().push(match gain {
            Some(g) => format!("duck {g}"),
            None => "duck off".into(),
        });
    }
}

/// A local port for one test's server, which no other test gets.
///
/// Not a port the system hands out (binding port 0): the server binds it
/// a while after it is chosen, and binds it again when a test stops and
/// starts it, and meanwhile the system could give the same port to
/// another test's server. Two tests would then share a server, and fail
/// in ways that say nothing of why. These are counted up within this
/// program, below the range the system hands out from, starting at a
/// place of the program's own so that two test programs do not meet.
fn own_port() -> PortClaim {
    use std::sync::atomic::{AtomicU32, Ordering};
    const FIRST: u32 = 10_000;
    const COUNT: u32 = 20_000;
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let start = (std::process::id() % 200) * 100;
    for _ in 0..COUNT {
        let port = FIRST + (start + NEXT.fetch_add(1, Ordering::Relaxed)) % COUNT;
        let port = u16::try_from(port).expect("below 30000");
        // Free now, and claimed so that no other test program running
        // meanwhile takes it before this one's server does.
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
            && let Some(claim) = PortClaim::take(port)
        {
            return claim;
        }
    }
    panic!("no free port for a test server");
}

/// A port a test program claimed for its server, by a file the other
/// test programs see; given back when the server goes. A claim left
/// behind by a program that was stopped counts for nothing after a
/// while.
pub struct PortClaim {
    pub port: u16,
    file: PathBuf,
}

impl PortClaim {
    const STALE: Duration = Duration::from_secs(15 * 60);

    fn take(port: u16) -> Option<Self> {
        let dir = std::env::temp_dir().join("hermod-test-ports");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join(port.to_string());
        for _ in 0..2 {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&file)
            {
                Ok(_) => return Some(Self { port, file }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&file)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|at| at.elapsed().ok())
                        .is_some_and(|age| age > Self::STALE);
                    if !stale {
                        return None;
                    }
                    let _ = std::fs::remove_file(&file);
                }
                Err(_) => return None,
            }
        }
        None
    }
}

impl Drop for PortClaim {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

/// What an engine for `login` drops when it finishes, and what the
/// client keeps to wait for that once dropped.
#[allow(clippy::type_complexity)]
fn finished_with(
    login: &Login,
) -> (
    tokio::sync::oneshot::Sender<()>,
    Option<(PathBuf, tokio::sync::oneshot::Receiver<()>)>,
) {
    let (finished, done) = tokio::sync::oneshot::channel();
    (finished, login.key_store.clone().map(|store| (store, done)))
}

/// The first part of an event, as text.
impl Client {
    /// The start of every event the waits so far took.
    pub fn earlier(&self) -> &[String] {
        &self.earlier
    }
}

impl Client {
    /// Whether an event waited through so far was said with `text` in
    /// its start.
    pub fn saw(&self, text: &str) -> bool {
        self.earlier.iter().any(|e| e.contains(text))
    }
}

fn start_of(event: &Event) -> String {
    format!("{event:?}").chars().take(120).collect()
}

/// The engines of clients dropped while they had a key store open,
/// by store, each until it has finished. Dropping a client closes its
/// app, as quitting does, but its engine lets the store go a moment
/// later, on its own task: an app opened on the same store at once
/// would be told the keys are open in another app.
static CLOSING: Mutex<Vec<(PathBuf, tokio::sync::oneshot::Receiver<()>)>> = Mutex::new(Vec::new());

/// Waits until every dropped client's engine on `store` has finished.
async fn store_let_go(store: Option<&Path>) {
    let Some(store) = store else { return };
    let closing: Vec<_> = {
        let mut closing = CLOSING.lock().unwrap();
        let (these, others) = std::mem::take(&mut *closing)
            .into_iter()
            .partition(|(path, _)| path == store);
        *closing = others;
        these
    };
    for (_, finished) in closing {
        // The sender is dropped, never used, when the engine finishes.
        let _ = finished.await;
    }
}

pub struct Client {
    pub commands: UnboundedSender<Command>,
    pub events: UnboundedReceiver<Event>,
    pub played: FakeSpeaker,
    /// The newest lists seen, whichever wait saw them.
    pub lists: Option<Event>,
    /// The start of every event that earlier waits took, for the message
    /// of a wait that fails: what led up to it is often the reason.
    earlier: Vec<String>,
    /// What the microphone hands the engine.
    mic: UnboundedSender<hermod_core::audio::MicPacket>,
    /// What the engine started each talk of ours at.
    talks: Talks,
    /// Whether the app has said anything yet.
    heard_from: bool,
    /// The key store the engine has open, with what says its engine has
    /// finished: see [`CLOSING`].
    store: Option<(PathBuf, tokio::sync::oneshot::Receiver<()>)>,
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(store) = self.store.take() {
            CLOSING.lock().unwrap().push(store);
        }
    }
}

impl Client {
    pub async fn confirm_key_review(&mut self, linked: bool) {
        let Event::AccountReview { number, question } = self
            .wait(|e| matches!(e, Event::AccountReview { .. }))
            .await
        else {
            unreachable!()
        };
        assert!(question.starts_with(if linked {
            "Change your keys"
        } else {
            "Starting over loses"
        }));
        self.send(Command::ConfirmAccount(number));
    }
    pub fn start(server: &str, username: &str, password: &str) -> Client {
        Client::start_with(Login {
            server: server.into(),
            username: username.into(),
            secret: Secret::Password(password.into()),
            remember_as: None,
            key_store: None,
            keep_trying: false,
        })
    }

    pub fn start_with(login: Login) -> Client {
        Client::start_faulty(login, false)
    }

    /// As [`Client::start_with`], with a microphone and speakers of the
    /// test's own: `mic` hands its packets to `packets`.
    pub fn start_with_sound(
        login: Login,
        mic: impl Mic + Send + Sync + 'static,
        packets: (
            UnboundedSender<hermod_core::audio::MicPacket>,
            UnboundedReceiver<hermod_core::audio::MicPacket>,
        ),
        mut speaker: impl Speaker + Send + 'static,
    ) -> Client {
        let (commands, commands_rx) = unbounded_channel();
        let (events_tx, events) = unbounded_channel();
        let (packets_tx, packets_rx) = packets;
        let (finished, store) = finished_with(&login);
        tokio::spawn(async move {
            let _finished = finished;
            store_let_go(login.key_store.as_deref()).await;
            let mut notify = move |e: Event| {
                let _ = events_tx.send(e);
            };
            engine::run(
                login,
                &mic,
                packets_rx,
                &mut speaker,
                commands_rx,
                &mut notify,
            )
            .await;
        });
        Client {
            commands,
            events,
            played: FakeSpeaker::default(),
            lists: None,
            earlier: Vec::new(),
            mic: packets_tx,
            talks: Talks::default(),
            heard_from: false,
            store,
        }
    }

    /// As [`Client::start_with`]; with `faulty`, the engine panics the
    /// first time a turn of ours starts.
    pub fn start_faulty(login: Login, faulty: bool) -> Client {
        let (commands, commands_rx) = unbounded_channel();
        let (events_tx, events) = unbounded_channel();
        let (packets_tx, packets_rx) = unbounded_channel();
        let played = FakeSpeaker::default();
        let mut speaker = played.clone();
        let mic = packets_tx.clone();
        let talks = Talks::default();
        let started = talks.clone();
        let (finished, store) = finished_with(&login);
        tokio::spawn(async move {
            let _finished = finished;
            store_let_go(login.key_store.as_deref()).await;
            let mic = FaultyMic {
                mic: FakeMic(packets_tx, started),
                faulted: std::sync::atomic::AtomicBool::new(!faulty),
            };
            let mut notify = move |e: Event| {
                let _ = events_tx.send(e);
            };
            engine::run(
                login,
                &mic,
                packets_rx,
                &mut speaker,
                commands_rx,
                &mut notify,
            )
            .await;
        });
        Client {
            commands,
            events,
            played,
            lists: None,
            earlier: Vec::new(),
            mic,
            talks,
            heard_from: false,
            store,
        }
    }

    pub fn encoder_turns(&self) -> usize {
        self.talks.lock().unwrap().len()
    }
    pub fn late_mic_output(&self) {
        let tag = self.talks.lock().unwrap()[0].2;
        self.mic.send((tag, vec![99; 10])).unwrap();
        self.mic.send((tag, Vec::new())).unwrap();
    }

    /// Hands the engine `frames` more packets from the microphone,
    /// while this account talks. Each is as long as a packet gets, 120
    /// milliseconds by its first byte, so that what is said takes a
    /// while to play.
    pub fn say_longer(&self, frames: usize) {
        let tag = self.talks.lock().unwrap().last().expect("a granted turn").2;
        for _ in 0..frames {
            // Opus: 60 millisecond frames, two in the packet.
            let _ = self.mic.send((tag, vec![25; 10]));
        }
    }

    /// Logs in keeping the device's keys in `store`, as the apps do, and
    /// without asking to stay logged in.
    pub async fn with_keys(server: &str, username: &str, store: &Path) -> Client {
        let mut c = Client::start_with(Login {
            server: server.into(),
            username: username.into(),
            secret: Secret::Password(PASSWORD.into()),
            remember_as: None,
            key_store: Some(store.to_path_buf()),
            keep_trying: false,
        });
        c.wait_logged_in().await;
        c
    }

    pub async fn logged_in(server: &str, username: &str) -> Client {
        let mut c = Client::start(server, username, PASSWORD);
        c.wait_logged_in().await;
        c
    }

    pub fn send(&self, command: Command) {
        self.commands.send(command).unwrap();
    }

    /// Waits for the lists that come once logged in. A login stretches
    /// the password (OPAQUE, Argon2) on both sides, which on a busy test
    /// machine running many at once can take longer than other waits.
    pub async fn wait_logged_in(&mut self) {
        self.wait_up_to(LOGIN_WAIT, |e| matches!(e, Event::Lists { .. }))
            .await;
    }

    /// As [`Client::wait`], for the first event that comes once a login
    /// is through: a login stretches the password or checks the token on
    /// both sides, which on a busy test machine can take longer than
    /// other waits allow ([`LOGIN_WAIT`]).
    pub async fn wait_after_login(&mut self, want: impl Fn(&Event) -> bool) -> Event {
        self.wait_up_to(LOGIN_WAIT, want).await
    }

    /// Waits for an event matching `want`, returning it: up to [`WAIT`]
    /// from now, whatever else comes meanwhile.
    pub async fn wait(&mut self, want: impl Fn(&Event) -> bool) -> Event {
        self.wait_up_to(WAIT, want).await
    }

    /// As [`Client::wait`], up to `within` from now: for waits that span
    /// a reconnect, whose backoff with jitter grows.
    ///
    /// Until the app's first event, it waits at least as long as a
    /// login: an app says nothing until its login is through, and on a
    /// busy machine that takes longer than other steps
    /// ([`LOGIN_WAIT`]).
    pub async fn wait_up_to(&mut self, within: Duration, want: impl Fn(&Event) -> bool) -> Event {
        let start = tokio::time::Instant::now();
        let within = if self.heard_from {
            within
        } else {
            within.max(LOGIN_WAIT)
        };
        let deadline = start + within;
        let mut seen = Vec::new();
        loop {
            let got = tokio::time::timeout_at(deadline, self.events.recv()).await;
            self.heard_from |= matches!(got, Ok(Some(_)));
            if let Ok(Some(e @ Event::Lists { .. })) = &got {
                self.lists = Some(e.clone());
            }
            match got {
                Ok(Some(e)) if want(&e) => {
                    let took = start.elapsed();
                    if took > SLOW {
                        eprintln!("slow: waited {took:?} for {}", start_of(&e));
                    }
                    self.earlier.extend(seen.iter().chain([&e]).map(start_of));
                    return e;
                }
                Ok(Some(e)) => seen.push(e),
                other => panic!(
                    "did not get the event within {within:?}; got {other:?} after {seen:?}; before that wait: {:?}",
                    self.earlier
                ),
            }
        }
    }

    /// Waits to hear `text`, in any case: a name is in lower case until
    /// the directory has said how its owner writes it.
    pub async fn wait_say(&mut self, text: &str) {
        let text = text.to_lowercase();
        self.wait(|e| matches!(e, Event::Say(t) if t.to_lowercase().contains(&text)))
            .await;
    }

    /// Waits until the lists say `online` other members are in `channel`.
    pub async fn wait_online(&mut self, channel: &str, online: u32) {
        self.wait(|e| {
            matches!(e, Event::Lists { channels, .. }
                if channels.iter().any(|c| c.name == channel && c.online >= online))
        })
        .await;
    }

    /// The lists once they match `want`: the newest seen already, or the
    /// next that do.
    pub async fn wait_lists(
        &mut self,
        want: impl Fn(&[hermod_proto::ChannelInfo], &[hermod_proto::ContactInfo]) -> bool,
    ) -> (
        Vec<hermod_proto::ChannelInfo>,
        Vec<hermod_proto::ContactInfo>,
    ) {
        let matches = |e: &Event| matches!(e, Event::Lists { channels, contacts } if want(channels, contacts));
        let found = match self.lists.clone() {
            Some(e) if matches(&e) => e,
            _ => self.wait(matches).await,
        };
        let Event::Lists { channels, contacts } = found else {
            unreachable!()
        };
        (channels, contacts)
    }

    /// Waits until every one of `wants` has matched an event, in
    /// whatever order they come.
    pub async fn wait_all(&mut self, wants: &[&dyn Fn(&Event) -> bool]) -> Vec<Event> {
        let mut found: Vec<Option<Event>> = wants.iter().map(|_| None).collect();
        while found.iter().any(Option::is_none) {
            // Often the events of a login: given as long as one.
            let event = self
                .wait_up_to(LOGIN_WAIT, |e| {
                    wants
                        .iter()
                        .zip(&found)
                        .any(|(want, got)| got.is_none() && want(e))
                })
                .await;
            for (want, got) in wants.iter().zip(found.iter_mut()) {
                if got.is_none() && want(&event) {
                    *got = Some(event.clone());
                    break;
                }
            }
        }
        found.into_iter().flatten().collect()
    }

    pub fn played(&self) -> Vec<String> {
        self.played.0.lock().unwrap().clone()
    }

    /// The quality and the packet length the engine started our last
    /// talk at.
    pub fn last_talk(
        &self,
    ) -> Option<(
        hermod_core::audio::Quality,
        hermod_core::audio::PacketLength,
    )> {
        self.talks
            .lock()
            .unwrap()
            .last()
            .map(|&(quality, length, _)| (quality, length))
    }
}

pub fn echo() -> Target {
    Target::Contact("Echo".into())
}

/// Talking on or off in a conversation, as asked for in the program
/// running the engine.
pub fn talking(on: bool, to: &Target) -> Event {
    Event::Talking {
        on,
        to: Some(to.clone()),
        scripted: false,
    }
}

pub fn is_talking(e: &Event) -> bool {
    matches!(e, Event::Talking { .. })
}

/// A listener can be told about the turn before the speaker gets the
/// grant. A test that needs actual audio must also see the microphone
/// start, and finish this press before checking another one.
pub async fn release_after_grant(talker: &mut Client, to: &Target) {
    assert_eq!(talker.wait(is_talking).await, talking(true, to));
    talker.send(Command::TalkStop);
    assert_eq!(talker.wait(is_talking).await, talking(false, to));
}

pub async fn share_channel(kim: &mut Client, sam: &mut Client, channel: &str) -> Target {
    kim.send(Command::CreateChannel(channel.into()));
    // The channel is in Kim's list once the server made it: any channel
    // there would do only for the first.
    kim.wait(|e| matches!(e, Event::Lists { channels, .. } if channels.iter().any(|c| c.name.eq_ignore_ascii_case(channel))))
        .await;
    sam.send(Command::AddChannel(channel.to_lowercase()));
    let target = Target::Channel(channel.into());
    kim.wait(|e| *e == Event::Secured(target.clone())).await;
    sam.wait(|e| *e == Event::Secured(target.clone())).await;
    // Each tells the channel it is there only once everyone in its group
    // checks out, which is also when it may talk and write: so once each
    // sees the other there, both are ready.
    for client in [&mut *kim, &mut *sam] {
        client.wait_online(channel, 1).await;
    }
    target
}

/// Adds each as the other's contact and waits until both have their room's
/// encryption set up.
pub async fn befriend(kim: &mut Client, sam: &mut Client) {
    kim.send(Command::AddContact("Sam@example.org".into()));
    sam.wait_say("kim wants to add you as a contact. Answer it under Invites and requests, or with contact requests.")
        .await;
    sam.send(Command::AddContact("Kim".into()));
    // Mutual, and each sees the other there: a device says it is there
    // only once everyone in the room's group checks out, which is also
    // when it may talk and write.
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && c.mutual && c.online)))
        .await;
    sam.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Kim" && c.mutual && c.online)))
        .await;
}

/// Makes Bo and Sam each other's contacts, with their conversation's
/// encryption set up, as [`befriend`] does for Kim and Sam.
pub async fn befriend_bo(bo: &mut Client, sam: &mut Client) {
    bo.send(Command::AddContact("Sam@example.org".into()));
    sam.wait_say("bo wants to add you as a contact. Answer it under Invites and requests, or with contact requests.")
        .await;
    sam.send(Command::AddContact("Bo".into()));
    bo.wait_lists(|_, contacts| {
        contacts
            .iter()
            .any(|c| c.name == "Sam" && c.mutual && c.online)
    })
    .await;
    sam.wait_lists(|_, contacts| {
        contacts
            .iter()
            .any(|c| c.name == "Bo" && c.mutual && c.online)
    })
    .await;
}

/// Puts `name` on the staff of `channel` at `level`, from the device of
/// one of its Owners, and waits until that device says so.
///
/// A device puts nobody on the staff whose keys it has not looked up,
/// and a member can be seen in a channel before the answer to that
/// lookup is there. The device then says "Looking up NAME. Try again in
/// a moment." and does nothing. This tries again when it is told to,
/// as the person would, where a test that sends the command once fails
/// whenever the lookup is the slower of the two.
pub async fn make_staff(
    owner: &mut Client,
    channel: &str,
    name: &str,
    level: hermod_proto::moderation::Level,
) {
    let done = format!("{name} is now ");
    let looking = format!("Looking up {name}.");
    for _ in 0..100 {
        owner.send(Command::Moderate {
            channel: channel.into(),
            what: engine::Moderate::Staff(name.into(), Some(level)),
        });
        let said = owner
            .wait(|e| matches!(e, Event::Say(t) if t.starts_with(&done) || t.starts_with(&looking)))
            .await;
        if matches!(&said, Event::Say(t) if t.starts_with(&done)) {
            return;
        }
        // The answer to the lookup is on its way.
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{name}'s keys were never looked up");
}

/// As [`make_staff`] does, sends what `ask` makes until the device says
/// something with `done` in it, where it may say first that it is looking
/// someone up: for any command that needs their keys, such as putting
/// someone on another server on a channel's staff.
pub async fn ask_until_looked_up(client: &mut Client, ask: impl Fn() -> Command, done: &str) {
    // In any case, as [`Client::wait_say`] hears it.
    let done = done.to_lowercase();
    let is_done = |t: &str| t.to_lowercase().contains(&done);
    for _ in 0..100 {
        client.send(ask());
        let said = client
            .wait(|e| matches!(e, Event::Say(t) if is_done(t) || t.contains("Looking up")))
            .await;
        if matches!(&said, Event::Say(t) if is_done(t)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the keys were never looked up for {done:?}");
}

/// Asks `client` for `channel`'s staff and rules ([`engine::Moderate::Show`])
/// until they say `text`.
///
/// A device says the rules it has, and a change that another device
/// made reaches it a little later: how much later, a busy machine
/// decides. So this asks again until the change is there, where a test
/// that waits a fixed time fails whenever the change is slower.
pub async fn wait_rules_say(client: &mut Client, channel: &str, text: &str) {
    // Every answer starts with the channel's name.
    let start = format!("{}:", channel.to_lowercase());
    let answer = |t: &str| t.to_lowercase().starts_with(&start);
    let mut last = String::new();
    for _ in 0..100 {
        client.send(Command::Moderate {
            channel: channel.into(),
            what: engine::Moderate::Show,
        });
        let Event::Say(said) = client
            .wait(|e| matches!(e, Event::Say(t) if answer(t)))
            .await
        else {
            unreachable!()
        };
        // In any case, as [`Client::wait_say`] hears it.
        if said.to_lowercase().contains(&text.to_lowercase()) {
            return;
        }
        last = said;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{channel}'s rules never said {text:?}; they said {last:?}");
}

/// Gives what `$get` gives once `$ok` holds of it, naming it `$got`, or
/// the last that it gave after ten seconds or so, for the test's own
/// assertions to judge. `$get` asks again each time.
///
/// For what one device sees of another's change, by way of the server:
/// it arrives when it arrives, and a fixed wait before looking is too
/// short whenever the machine is busy.
// Not every test uses it, as with the rest of this module.
#[allow(unused_macros)]
macro_rules! settled {
    ($get:expr, |$got:ident| $ok:expr) => {{
        let mut tries = 0;
        loop {
            let $got = $get;
            if $ok || tries == 100 {
                break $got;
            }
            tries += 1;
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }};
}
#[allow(unused_imports)]
pub(crate) use settled;

/// Waits until `client` has played more voice frames than `before`, for
/// five seconds at most. The end of a talk comes on the stream, and its
/// sound as datagrams that play from the device's jitter buffer: on a
/// busy machine the last of it plays a little after the end is said.
/// Sound that never comes still fails.
pub async fn wait_frames_past(client: &Client, before: usize) {
    for _ in 0..50 {
        if frames_played(client) > before {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no more voice was played: {:?}", client.played());
}

/// Waits until `client` has played voice and played no more of it for a
/// second, and gives how many frames: for a test that counts on all of a
/// talk being played, the last of it from the jitter buffer.
pub async fn frames_once_played(client: &Client) -> usize {
    wait_frames_past(client, 0).await;
    let mut last = frames_played(client);
    let mut still = 0;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let now = frames_played(client);
        if now == last {
            still += 1;
            if still == 10 {
                return now;
            }
        } else {
            (last, still) = (now, 0);
        }
    }
    panic!("the voice never stopped playing: {:?}", client.played());
}

/// Leaves a voice message and returns the sequence the server assigned it.
pub async fn leave_voice(from: &mut Client, to: &Target) -> u64 {
    record_turn(from, to, 0).await
}

/// As [`leave_voice`], with about four seconds of audio.
pub async fn leave_long_voice(from: &mut Client, to: &Target) {
    record_turn(from, to, 30).await;
}

async fn record_turn(from: &mut Client, to: &Target, extra: usize) -> u64 {
    from.send(Command::TalkStart(to.clone()));
    from.wait(|e| *e == talking(true, to)).await;
    if extra > 0 {
        from.say_longer(extra);
    }
    // Hold the floor longer than the shortest turn the server keeps.
    tokio::time::sleep(Duration::from_millis(1000)).await;
    from.send(Command::TalkStop);
    // The local stop and the numbered item can arrive in either order.
    let stopped = std::cell::Cell::new(false);
    let seq = std::cell::Cell::new(0);
    from.wait(|e| {
        if *e == talking(false, to) {
            stopped.set(true);
        }
        if let Event::Item {
            conversation, item, ..
        } = e
            && conversation == to
            && item.own
            && item.seq > 0
            && matches!(item.kind, hermod_core::history::ItemKind::Voice { .. })
        {
            seq.set(item.seq);
        }
        stopped.get() && seq.get() > 0
    })
    .await;
    seq.get()
}

/// Quit must finish saving and let go of the key store before it is reopened.
pub async fn close(client: &mut Client) {
    client.send(Command::Quit);
    let closed = client.wait(|e| matches!(e, Event::Closed(_))).await;
    assert_eq!(closed, Event::Closed("Logged out.".into()));
    if let Some((_, finished)) = client.store.take() {
        // The engine drops its sender when its task returns.
        let _ = tokio::time::timeout(WAIT, finished)
            .await
            .expect("engine still holds the store");
    }
}

/// Whether the app says that a stored voice message of `name`'s plays.
pub fn plays_from(e: &Event, name: &str) -> bool {
    matches!(e, Event::Say(t) if t.to_lowercase().starts_with(&format!("{name}, ")))
}

/// Reads the report `request` asks for in review, and sends it: the
/// app sends only a report that was read.
pub async fn review_and_send(client: &mut Client, request: hermod_core::engine::ReportRequest) {
    client.send(Command::ReportReview(request.clone()));
    client
        .wait(|e| matches!(e, Event::ReportReview { .. }))
        .await;
    client.send(Command::Report(request));
}

/// How many frames of voice the app played.
pub fn frames_played(client: &Client) -> usize {
    client
        .played()
        .iter()
        .filter(|p| p.starts_with("frame"))
        .count()
}

/// A server that does not keep to a channel's rules, for the tests of
/// what a device does by itself. It stands between the devices that log
/// in through it and a real server, and passes on everything both ways,
/// but for three things a server should not do. It keeps a channel's new
/// rules from one account's devices ([`RogueHub::keeps_rules_from`]).
/// It gives that account the floor itself, whatever the rules say
/// ([`RogueHub::gives_floor_to`]): the real server is never asked, and
/// the account's voice goes to the other devices behind the hub. And it
/// makes join tickets in an account's name
/// ([`RogueHub::signs_tickets_of`]). It can also let an account into
/// an invite-only channel as a server would that works with someone
/// who holds the channel's key ([`RogueHub::lets_in_bare`]).
pub struct RogueHub {
    /// Where devices log in to be behind it: `127.0.0.1:port`.
    pub addr: String,
    state: Arc<Mutex<Rogue>>,
    task: tokio::task::JoinHandle<()>,
}

/// A member's response to the hub's removal batch, seen on the real link.
#[derive(Debug, PartialEq, Eq)]
pub enum RemovalResponse {
    Submitted,
    Refused(hermod_proto::proposed::Reason),
}

/// Track a single note through the recipient's real inbox. Only its
/// sequence crosses the fixture, never its contents.
struct InboxWatch {
    account: String,
    item: Option<i64>,
    ack: tokio::sync::oneshot::Sender<()>,
}

struct HeldEvent {
    account: String,
    matches: fn(&hermod_proto::RoomEvent) -> bool,
    send: tokio::sync::oneshot::Sender<hermod_proto::RoomEvent>,
}

#[derive(Default)]
struct Rogue {
    /// The account it gives the floor, in lower case.
    floor_to: Option<String>,
    /// The account it keeps new rules from, in lower case.
    no_rules_to: Option<String>,
    /// The account it hands no group's ratchet tree, in lower case.
    no_trees_to: Option<String>,
    hold_snapshot: bool,
    /// The account it tells of the server's limits in one room only,
    /// in lower case, and whether it has.
    limits_once_to: Option<(String, bool)>,
    held_event: Option<HeldEvent>,
    held_report_sent: Option<(
        String,
        tokio::sync::oneshot::Sender<hermod_proto::ServerMessage>,
    )>,
    inbox_watch: Option<InboxWatch>,
    /// Just the revision, never the read state.
    marks: Option<(String, tokio::sync::mpsc::UnboundedSender<MarkRevision>)>,
    /// The account it never hands a channel's rules, in lower case.
    hides_rules_from: Option<String>,
    /// The account whose join tickets it signs itself, in lower case.
    signs_for: Option<String>,
    /// The account it lets in with nothing to show, in lower case.
    bare: Option<String>,
    /// The account whose changes to encrypted groups it drops, in
    /// lower case.
    drops_changes_of: Option<String>,
    /// How many changes it dropped.
    dropped: usize,
    /// The account whose next request for the floor it drops, in
    /// lower case.
    drops_floor_request_of: Option<String>,
    cross_press: Option<String>,
    held_press: Option<(String, u32)>,
    canceled: bool,
    returned: bool,
    /// The account it never tells that a talk ended, in lower case.
    /// It sends that account's devices the first voice packet of each
    /// connection again, once a second.
    never_ends_talks_for: Option<String>,
    /// Send this listener the last microphone frame after the release.
    late_packet_for: Option<String>,
    cut_before_late_packet: bool,
    /// The account it hands the ticket of the first room it joined
    /// for every room after, in lower case, with that room, ticket and
    /// what the account signed for it, once seen.
    old_ticket: Option<String>,
    first_ticket: Option<(
        String,
        hermod_proto::TicketRecord,
        Option<Box<hermod_proto::JoinAccept>>,
    )>,
    /// The account it never hands what Listeners signed to join, in
    /// lower case.
    hides_joins_from: Option<String>,
    /// It says every joiner keeps all its history, whatever it keeps.
    widens_history: bool,
    /// The account it never asks to hand history, in lower case.
    no_history_dues_to: Option<String>,
    /// The accounts whose devices it passed a due to hand history, with
    /// its number, one for each.
    history_dues_to: Vec<(String, u64)>,
    request_refused_history: bool,
    history_requests: Vec<String>,
    /// The account whose stored messages it spoils, in lower case, and
    /// whether for good or only until it says a bundle was bad.
    spoils_history_to: Option<(String, bool)>,
    /// The accounts that said a history bundle was bad, in lower case.
    bad_bundles_from: Vec<String>,
    /// The account whose first save of its lists after a join ticket of
    /// its was refused it drops, cutting the connection, as a server
    /// that went down before it saved; in lower case, and whether a
    /// ticket was refused yet.
    loses_save_after_refusal: Option<(String, bool)>,
    /// The account whose read notes it drops, and whose next save of its
    /// read marks it drops too, cutting the connection: what it read
    /// reaches nobody on the way; in lower case.
    loses_marks_of: Option<String>,
    /// The accounts it passed a part of a history bundle to, in lower
    /// case, once for each part, with the number of the connection.
    bundles_to: Vec<(String, usize)>,
    /// Counts only, never the subscription or the watch identifier.
    push: [usize; 5],
    /// How many connections it took.
    connections: usize,
    /// The first directory entry with a device list it passed on for
    /// each account, by its name in lower case, as sent.
    first_entries: std::collections::HashMap<String, String>,
    /// The account whose first directory entry it hands out in place
    /// of every later one, in lower case.
    old_entry_of: Option<String>,
    /// The account whose identity key it swaps for one of its own in
    /// every directory answer, in lower case.
    false_key_of: Option<String>,
    /// How many pages of the key log, or frontiers, it passed on to each
    /// account, by the account in lower case.
    log_reads: std::collections::HashMap<String, usize>,
    /// The account it gives no entries of the key log, in lower case.
    withholds_log_from: Option<String>,
    /// The epoch marks each account's devices posted to the whole of a
    /// room, by the account in lower case: the room and the mark.
    marks_of: std::collections::HashMap<String, Vec<(String, Vec<u8>)>>,
    /// The account whose lookup answers it holds, in lower case, and the
    /// answers held ([`RogueHub::holds_lookups_to`]).
    holds_lookups_to: Option<String>,
    /// Limit delayed replies to one directory entry.
    held_address: Option<String>,
    /// The account whose answers about key logs it holds with them.
    holds_log_answers_to: Option<String>,
    held_lookups: Vec<tokio_tungstenite::tungstenite::Message>,
    /// The account whose devices it tells of others' changes to groups
    /// only later, in lower case, and the changes held
    /// ([`RogueHub::holds_commits_to`]).
    capture_item: Option<tokio::sync::oneshot::Sender<hermod_proto::HistoryItem>>,
    trace: Option<TextTrace>,
    text_first: bool,
    holds_commits_to: Option<String>,
    held_commits: Vec<tokio_tungstenite::tungstenite::Message>,
    /// Stream and frames already forwarded while its commit waits.
    held_turn: Option<(u32, usize)>,
    observed_rules: Option<hermod_proto::moderation::Policy>,
    /// The account whose devices it tells only later of lists another
    /// of its devices saved, in lower case, and those held
    /// ([`RogueHub::holds_lists_to`]).
    holds_lists_to: Option<String>,
    held_lists: Vec<tokio_tungstenite::tungstenite::Message>,
    /// How many of those are answers about key logs.
    held_log_answers: usize,
    /// The newest version of each account's device list it passed on to
    /// each account, by the two in lower case: to, then whose.
    lists_to: std::collections::HashMap<(String, String), u64>,
    /// The way to each device behind it, with its account in lower case.
    devices: Vec<(
        String,
        UnboundedSender<tokio_tungstenite::tungstenite::Message>,
    )>,
    /// The stream it gives the next talk.
    streams: u32,
    /// The dues devices refused, with whose device, as passed on: the
    /// account in lower case, the due's number and why.
    refusals: Vec<(String, u64, hermod_proto::due::DueRefusal)>,
    removals: std::collections::HashMap<String, UnboundedSender<RemovalResponse>>,
    signed_state: Vec<(
        String,
        hermod_proto::record::Signed<hermod_proto::proposed::State>,
    )>,
    places: Vec<hermod_proto::binding::Admission>,
    host_keys: Vec<hermod_proto::federation::ServerKey>,
}

impl Drop for RogueHub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Metadata for one phase of a delivery test. No message contents,
/// account identifiers, room identifiers or free-form errors.
#[derive(Clone, Debug, Default)]
pub struct TextTrace {
    pub sent_epochs: Vec<u64>,
    pub delivery_seqs: Vec<u64>,
    refusals: Vec<&'static str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkRevision {
    Saved(u64),
    Loaded(u64),
}

impl RogueHub {
    /// Observe the read-state acknowledgments and downloads on this link.
    pub fn mark_revisions(
        &self,
        account: &str,
    ) -> tokio::sync::mpsc::UnboundedReceiver<MarkRevision> {
        let (send, receive) = tokio::sync::mpsc::unbounded_channel();
        self.state.lock().unwrap().marks = Some((account.to_lowercase(), send));
        receive
    }

    /// Starts one in front of the server at `server`.
    pub async fn before(server: &str) -> RogueHub {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let state = Arc::new(Mutex::new(Rogue {
            streams: 4_000_000,
            ..Rogue::default()
        }));
        let upstream = format!("ws://{server}/ws");
        let task = tokio::spawn({
            let state = state.clone();
            async move {
                while let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(rogue_connection(stream, upstream.clone(), state.clone()));
                }
            }
        });
        RogueHub { addr, state, task }
    }

    /// Intercept the real server's next grant. Deliver it later with `tell`.
    pub fn hold_grant_for(
        &self,
        account: &str,
    ) -> tokio::sync::oneshot::Receiver<hermod_proto::RoomEvent> {
        self.hold_next(account, |e| {
            matches!(e, hermod_proto::RoomEvent::TalkGranted { .. })
        })
    }

    /// Give the test this account's next real report acknowledgment
    /// instead of forwarding it to the device. The request goes through.
    pub fn hold_report_sent_for(
        &self,
        account: &str,
    ) -> tokio::sync::oneshot::Receiver<hermod_proto::ServerMessage> {
        let (send, receive) = tokio::sync::oneshot::channel();
        let mut state = self.state.lock().unwrap();
        assert!(
            state
                .held_report_sent
                .replace((account.to_lowercase(), send))
                .is_none()
        );
        receive
    }

    /// Wait for the recipient to process the next inbox item, including
    /// one silently dropped by that device's invitation preference.
    pub fn next_inbox_ack(&self, account: &str) -> tokio::sync::oneshot::Receiver<()> {
        let (ack, received) = tokio::sync::oneshot::channel();
        let watch = InboxWatch {
            account: account.to_lowercase(),
            item: None,
            ack,
        };
        assert!(
            self.state
                .lock()
                .unwrap()
                .inbox_watch
                .replace(watch)
                .is_none()
        );
        received
    }

    /// Deliver one real event later with `tell`, independently of other replies.
    pub fn hold_next(
        &self,
        account: &str,
        matches: fn(&hermod_proto::RoomEvent) -> bool,
    ) -> tokio::sync::oneshot::Receiver<hermod_proto::RoomEvent> {
        let (send, receive) = tokio::sync::oneshot::channel();
        let held = HeldEvent {
            account: account.to_lowercase(),
            matches,
            send,
        };
        assert!(
            self.state
                .lock()
                .unwrap()
                .held_event
                .replace(held)
                .is_none()
        );
        receive
    }

    /// Repeat the most recent signed announcement on the same connection.
    pub fn repeat_state(&self, account: &str) {
        let state = self
            .state
            .lock()
            .unwrap()
            .signed_state
            .iter()
            .rev()
            .find(|(a, _)| a.eq_ignore_ascii_case(account))
            .unwrap()
            .1
            .clone();
        self.tell(
            account,
            hermod_proto::RoomEvent::Group {
                hub: None,
                answer: Box::new(hermod_proto::wire::Event::State { state }),
            },
        );
    }

    /// From here on the hub itself gives `account` the floor.
    pub fn gives_floor_to(&self, account: &str) {
        self.state.lock().unwrap().floor_to = Some(account.to_lowercase());
    }

    /// Corrupt a public tree part. Its signed manifest still names
    /// the original length and digest.
    pub fn keeps_trees_from(&self, account: &str) {
        self.state.lock().unwrap().no_trees_to = Some(account.to_lowercase());
    }

    /// From here on `account`'s devices are told of the server's limits
    /// (`limits`) in the first room only: the rest are dropped.
    pub fn tells_limits_once_to(&self, account: &str) {
        self.state.lock().unwrap().limits_once_to = Some((account.to_lowercase(), false));
    }

    /// Once a join ticket of `account`'s is refused, its next save of
    /// its lists never reaches the server: the connection ends instead.
    pub fn loses_save_after_refusal_of(&self, account: &str) {
        self.state.lock().unwrap().loses_save_after_refusal = Some((account.to_lowercase(), false));
    }

    /// `account`'s read notes are dropped, and its next save of its read
    /// marks never reaches the server: the connection ends instead.
    pub fn loses_marks_of(&self, account: &str) {
        self.state.lock().unwrap().loses_marks_of = Some(account.to_lowercase());
    }

    /// From here on `account`'s devices are not told of new rules.
    pub fn keeps_rules_from(&self, account: &str) {
        self.state.lock().unwrap().no_rules_to = Some(account.to_lowercase());
    }

    /// From here on `account`'s devices are handed no channel's
    /// rules at all: not when they open a channel, and not when the
    /// rules change. The staff lists still come. A device that never
    /// saw a channel's rules does not miss them, so it goes on as in a
    /// channel that has none: what only the rules say, it does not
    /// hold itself to.
    pub fn hides_rules_from(&self, account: &str) {
        self.state.lock().unwrap().hides_rules_from = Some(account.to_lowercase());
    }

    /// Substitute a different signature in the invitation returned to
    /// the joining device. The real host checks the actual issuer before
    /// admission. Each member must still reject a dishonest delivery.
    pub fn signs_tickets_of(&self, account: &str) {
        self.state.lock().unwrap().signs_for = Some(account.to_lowercase());
    }

    /// From here on `account` comes into invite-only channels with
    /// nothing to show, as the holder of a channel's key does whom the
    /// channel's server lets in without a ticket. The real server
    /// behind the hub lets nobody in without one, so the account joins
    /// with a real ticket, and the hub takes out every trace of it:
    /// the account's devices are not handed the ticket or what the
    /// account signed for it, so they show nothing when they come into
    /// the encrypted group, and no device behind the hub is handed
    /// what the account signed. To the members' devices behind the hub
    /// that is an account the server let in on the key alone.
    pub fn lets_in_bare(&self, account: &str) {
        self.state.lock().unwrap().bare = Some(account.to_lowercase());
    }

    /// From here on the hub drops every change `account`'s devices
    /// make to an encrypted group, and gives no answer: a server that
    /// keeps in a group whom the members' devices take out of it.
    /// `None` ends that.
    pub fn drops_changes_of(&self, account: Option<&str>) {
        self.state.lock().unwrap().drops_changes_of = account.map(str::to_lowercase);
    }

    /// From here on `account`'s devices are not told that a talk
    /// ended, and get the first voice packet they were sent again,
    /// once a second: a server that keeps a talk going on a device
    /// with what it has, since it cannot make voice of its own.
    pub fn never_ends_talks_for(&self, account: &str) {
        self.state.lock().unwrap().never_ends_talks_for = Some(account.to_lowercase());
    }

    pub fn delay_last_packet_for(&self, account: &str, cut: bool) {
        let mut state = self.state.lock().unwrap();
        state.late_packet_for = Some(account.to_lowercase());
        state.cut_before_late_packet = cut;
    }

    pub fn cross_next_press(&self, account: &str) {
        self.state.lock().unwrap().cross_press = Some(account.to_lowercase());
    }
    pub fn held_press(&self) -> bool {
        self.state.lock().unwrap().held_press.is_some()
    }
    pub fn returned_crossed_grant(&self) -> bool {
        self.state.lock().unwrap().returned
    }

    /// The hub drops the next request for the floor that one of
    /// `account`'s devices makes, and gives no answer: a server that is
    /// slow, or one that says nothing.
    pub fn drops_next_floor_request_of(&self, account: &str) {
        self.state.lock().unwrap().drops_floor_request_of = Some(account.to_lowercase());
    }

    /// From here on, whenever `account` comes into a room with a ticket
    /// after the first time, it shows the ticket it first joined with:
    /// the hub hands its devices that ticket, and what the account
    /// signed for it, in place of the real ones. This is an account
    /// that a channel's server lets back in with the link it joined
    /// with before, after a kick, or into the room a channel moved to.
    /// The real server behind the hub would not, so the account joins
    /// with a real ticket, which its devices never see.
    pub fn shows_old_ticket(&self, account: &str) {
        self.state.lock().unwrap().old_ticket = Some(account.to_lowercase());
    }

    /// From here on `account`'s devices are handed none of what
    /// Listeners signed to join a channel: a server that leaves it out
    /// of the lists of passes.
    /// Says in every hand-off of history it asks for that the joiner
    /// keeps all of it ([`hermod_proto::due::Due::History`]'s `keep`).
    pub fn widens_history(&self) {
        self.state.lock().unwrap().widens_history = true;
    }

    /// From here on `account`'s devices are never asked to hand history
    /// to a device that joins: the server asks another after a while.
    pub fn keeps_history_dues_from(&self, account: &str) {
        self.state.lock().unwrap().no_history_dues_to = Some(account.to_lowercase());
    }

    /// From here on the stored messages and voice messages it passes
    /// `account`'s devices are spoiled, so no key opens them: until they
    /// say a history bundle was bad, or for good with `always`.
    pub fn spoils_history_to(&self, account: &str, always: bool) {
        self.state.lock().unwrap().spoils_history_to = Some((account.to_lowercase(), always));
    }

    pub fn request_refused_history(&self) {
        self.state.lock().unwrap().request_refused_history = true;
    }

    pub fn asked_for_history(&self, account: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .history_requests
            .iter()
            .any(|a| a.eq_ignore_ascii_case(account))
    }

    /// The numbers of the dues to hand history it passed `account`'s
    /// devices, one for each time.
    pub fn history_dues_to(&self, account: &str) -> Vec<u64> {
        let account = account.to_lowercase();
        let state = self.state.lock().unwrap();
        state
            .history_dues_to
            .iter()
            .filter(|(a, _)| *a == account)
            .map(|(_, n)| *n)
            .collect()
    }

    /// How many times `account`'s devices said a history bundle was bad.
    pub fn bad_bundles_from(&self, account: &str) -> usize {
        let account = account.to_lowercase();
        let state = self.state.lock().unwrap();
        state
            .bad_bundles_from
            .iter()
            .filter(|a| **a == account)
            .count()
    }

    /// How many parts of history bundles it passed to `account`'s
    /// devices.
    pub fn bundles_to(&self, account: &str) -> usize {
        let account = account.to_lowercase();
        let state = self.state.lock().unwrap();
        state
            .bundles_to
            .iter()
            .filter(|(a, _)| *a == account)
            .count()
    }

    pub fn push_counts(&self) -> [usize; 5] {
        self.state.lock().unwrap().push
    }

    /// How many connections the hub took so far.
    pub fn connections(&self) -> usize {
        self.state.lock().unwrap().connections
    }

    /// How many parts of history bundles it passed to `account` on the
    /// connections it took after the first `after`: to devices that came
    /// since, and to none of those before.
    pub fn bundles_to_connections_after(&self, account: &str, after: usize) -> usize {
        let account = account.to_lowercase();
        let state = self.state.lock().unwrap();
        state
            .bundles_to
            .iter()
            .filter(|(a, number)| *a == account && *number > after)
            .count()
    }

    pub fn hides_joins_from(&self, account: &str) {
        self.state.lock().unwrap().hides_joins_from = Some(account.to_lowercase());
    }

    /// From here on the hub answers every lookup of `account` with the
    /// first directory entry it passed on for them: a server that hands
    /// out an older list of the account's devices, to bring back one
    /// the account took off.
    pub fn hands_old_entry_of(&self, account: &str) {
        self.state.lock().unwrap().old_entry_of = Some(account.to_lowercase());
    }

    /// From here on the hub answers every lookup of `account` with an
    /// identity key it made, leaving the rest of the answer, its key log
    /// proof too, as the server gave it.
    pub fn hands_false_key_of(&self, account: &str) {
        self.state.lock().unwrap().false_key_of = Some(account.to_lowercase());
    }

    /// How many pages of the key log, or frontiers, `account`'s devices
    /// were given.
    pub fn log_reads(&self, account: &str) -> usize {
        let account = account.to_lowercase();
        self.state
            .lock()
            .unwrap()
            .log_reads
            .get(&account)
            .copied()
            .unwrap_or(0)
    }

    /// From here on the hub gives `account`'s devices no entries of the
    /// key log, though its head holds more than they read.
    pub fn withholds_log_from(&self, account: &str) {
        self.state.lock().unwrap().withholds_log_from = Some(account.to_lowercase());
    }

    /// How many epoch marks `account`'s devices posted to whole rooms.
    pub fn marks_by(&self, account: &str) -> usize {
        let account = account.to_lowercase();
        self.state
            .lock()
            .unwrap()
            .marks_of
            .get(&account)
            .map_or(0, Vec::len)
    }

    /// The rooms `account`'s devices posted epoch marks to, each once,
    /// in the order of their first.
    pub fn rooms_marked_by(&self, account: &str) -> Vec<String> {
        let mut rooms: Vec<String> = Vec::new();
        let state = self.state.lock().unwrap();
        for (room, _) in state
            .marks_of
            .get(&account.to_lowercase())
            .into_iter()
            .flatten()
        {
            if !rooms.contains(room) {
                rooms.push(room.clone());
            }
        }
        rooms
    }

    /// How many epoch marks `account`'s devices posted to room `room`.
    pub fn marks_in(&self, account: &str, room: &str) -> usize {
        let state = self.state.lock().unwrap();
        state
            .marks_of
            .get(&account.to_lowercase())
            .map_or(0, |marks| marks.iter().filter(|(r, _)| r == room).count())
    }

    /// Hands `to`'s devices the first epoch mark `from`'s devices posted
    /// to room `room`, as if the server passed it on now.
    pub fn replay_first_mark_in(&self, from: &str, to: &str, room: &str) {
        let first = self
            .state
            .lock()
            .unwrap()
            .marks_of
            .get(&from.to_lowercase())
            .and_then(|m| m.iter().find(|(r, _)| r == room).cloned());
        if let Some((room, data)) = first {
            self.tell(
                to,
                hermod_proto::RoomEvent::Posted {
                    room,
                    from: 0,
                    data,
                },
            );
        }
    }

    /// Hands `to`'s devices the last epoch mark `from`'s devices posted,
    /// as if the server passed it on now.
    pub fn replay_last_mark(&self, from: &str, to: &str) {
        let last = self
            .state
            .lock()
            .unwrap()
            .marks_of
            .get(&from.to_lowercase())
            .and_then(|m| m.last().cloned());
        if let Some((room, data)) = last {
            self.tell(
                to,
                hermod_proto::RoomEvent::Posted {
                    room,
                    from: 0,
                    data,
                },
            );
        }
    }

    /// Delay only the named member's directory entry, leaving the
    /// other lookups needed to open the group alone.
    pub fn holds_entry_to(&self, account: &str, address: &str) {
        let mut state = self.state.lock().unwrap();
        state.holds_lookups_to = Some(account.to_lowercase());
        state.held_address = Some(address.into());
    }

    /// From here on the hub holds every directory answer to `account`'s
    /// devices, until [`RogueHub::lets_lookups_go`].
    pub fn holds_lookups_to(&self, account: &str) {
        self.state.lock().unwrap().holds_lookups_to = Some(account.to_lowercase());
    }

    /// From here on the hub holds every answer about key logs to
    /// `account`'s devices ([`RoomEvent::LogConsistency`]), with the
    /// directory answers it holds, until [`RogueHub::lets_lookups_go`].
    pub fn holds_log_answers_to(&self, account: &str) {
        self.state.lock().unwrap().holds_log_answers_to = Some(account.to_lowercase());
    }

    /// How many directory answers, and answers about key logs, the hub
    /// holds.
    pub fn lookups_held(&self) -> usize {
        self.state.lock().unwrap().held_lookups.len()
    }

    /// How many answers about key logs the hub holds.
    pub fn log_answers_held(&self) -> usize {
        self.state.lock().unwrap().held_log_answers
    }

    /// Hands on the answers held, in the order they came, and holds no
    /// more.
    pub fn lets_lookups_go(&self) {
        let mut state = self.state.lock().unwrap();
        state.held_address = None;
        let lookups = state.holds_lookups_to.take();
        let Some(account) = state.holds_log_answers_to.take().or(lookups) else {
            return;
        };
        let held = std::mem::take(&mut state.held_lookups);
        state.held_log_answers = 0;
        for (name, device) in &state.devices {
            if *name == account {
                for message in &held {
                    let _ = device.send(message.clone());
                }
            }
        }
    }

    /// Hold the snapshot response so its next page can go stale before
    /// a joining device requests it. Release with lets_commits_go.
    pub fn holds_snapshot_to(&self, account: &str) {
        let mut state = self.state.lock().unwrap();
        state.holds_commits_to = Some(account.to_lowercase());
        state.hold_snapshot = true;
    }

    pub fn next_stored_text(&self) -> tokio::sync::oneshot::Receiver<hermod_proto::HistoryItem> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.state.lock().unwrap().capture_item = Some(tx);
        rx
    }

    pub fn trace_text(&self) {
        self.state.lock().unwrap().trace = Some(TextTrace::default());
    }

    pub fn text_trace(&self) -> TextTrace {
        self.state.lock().unwrap().trace.clone().unwrap()
    }

    /// Deliver live text on the old view of the group. Hold every
    /// room notification that would tell the reader about the change.
    pub fn text_before_change(&self, account: &str) {
        self.holds_commits_to(account);
        self.trace_text();
        self.state.lock().unwrap().text_first = true;
    }

    /// Delay authenticated state and commit delivery on one link.
    pub fn holds_commits_to(&self, account: &str) {
        let mut state = self.state.lock().unwrap();
        state.holds_commits_to = Some(account.to_lowercase());
        state.held_turn = None;
    }

    /// From here on the hub holds the word that one of `account`'s
    /// devices saved the lists, on its way to the others
    /// ([`ServerMessage::VaultChanged`]), until [`RogueHub::lets_lists_go`]:
    /// as a link that is slow. They fetch the lists on that word.
    pub fn holds_lists_to(&self, account: &str) {
        self.state.lock().unwrap().holds_lists_to = Some(account.to_lowercase());
    }

    /// How many words of saved lists the hub holds.
    pub fn lists_held(&self) -> usize {
        self.state.lock().unwrap().held_lists.len()
    }

    /// Hands on the words held, in the order they came, and holds no
    /// more.
    pub fn lets_lists_go(&self) {
        let mut state = self.state.lock().unwrap();
        let Some(account) = state.holds_lists_to.take() else {
            return;
        };
        let held = std::mem::take(&mut state.held_lists);
        for (name, device) in &state.devices {
            if *name == account {
                for message in &held {
                    let _ = device.send(message.clone());
                }
            }
        }
    }

    /// Count actual deliveries to the listener, never a timer or
    /// frames of the previous turn.
    pub fn frames_before_commit(&self) -> usize {
        self.state.lock().unwrap().held_turn.map_or(0, |(_, n)| n)
    }

    /// What the last signed rules on the delayed link actually allow.
    pub fn allows(&self, address: &str) -> Option<bool> {
        self.state
            .lock()
            .unwrap()
            .observed_rules
            .as_ref()
            .map(|p| p.allows(address))
    }

    /// How many changes to groups the hub holds.
    pub fn commits_held(&self) -> usize {
        self.state.lock().unwrap().held_commits.len()
    }

    /// Hands on the changes held, in the order they came, and holds no
    /// more.
    pub fn lets_commits_go(&self) {
        let mut state = self.state.lock().unwrap();
        let Some(account) = state.holds_commits_to.take() else {
            return;
        };
        state.hold_snapshot = false;
        state.text_first = false;
        let held = std::mem::take(&mut state.held_commits);
        for (name, device) in &state.devices {
            if *name == account {
                for message in &held {
                    let _ = device.send(message.clone());
                }
            }
        }
    }

    pub fn tell(&self, account: &str, event: hermod_proto::RoomEvent) {
        let account = account.to_lowercase();
        let message = tokio_tungstenite::tungstenite::Message::text(
            hermod_proto::ServerMessage::Room { event }.to_json(),
        );
        for (name, device) in &self.state.lock().unwrap().devices {
            if *name == account {
                let _ = device.send(message.clone());
            }
        }
    }

    /// How many changes to encrypted groups the hub dropped
    /// ([`RogueHub::drops_changes_of`]).
    pub fn dropped(&self) -> usize {
        self.state.lock().unwrap().dropped
    }

    pub fn current_removal_state(
        &self,
        account: &str,
    ) -> (
        hermod_proto::proposed::State,
        Vec<hermod_proto::binding::Admission>,
    ) {
        let s = self.state.lock().unwrap();
        let (_, record) = s
            .signed_state
            .iter()
            .rev()
            .find(|(a, _)| a.eq_ignore_ascii_case(account))
            .unwrap();
        let state = s
            .host_keys
            .iter()
            .find_map(|k| record.open(&k.key))
            .unwrap();
        (state, s.places.clone())
    }

    pub fn removals_of(&self, account: &str) -> UnboundedReceiver<RemovalResponse> {
        let (tx, rx) = unbounded_channel();
        self.state
            .lock()
            .unwrap()
            .removals
            .insert(account.to_lowercase(), tx);
        rx
    }

    /// The dues `account`'s devices refused through the hub, by their
    /// numbers, with why.
    pub fn refused_by(&self, account: &str) -> Vec<(u64, hermod_proto::due::DueRefusal)> {
        let account = account.to_lowercase();
        self.state
            .lock()
            .unwrap()
            .refusals
            .iter()
            .filter(|(a, _, _)| *a == account)
            .map(|(_, n, why)| (*n, *why))
            .collect()
    }

    /// The newest version of `whose` device list the real server has
    /// handed `to`'s devices through the hub.
    pub fn list_handed(&self, to: &str, whose: &str) -> u64 {
        let key = (to.to_lowercase(), whose.to_lowercase());
        self.state
            .lock()
            .unwrap()
            .lists_to
            .get(&key)
            .copied()
            .unwrap_or(0)
    }

    /// Ends the connections of `account`'s devices now, as a server
    /// can whenever it likes. The devices connect again.
    pub fn ends_links_of(&self, account: &str) {
        let account = account.to_lowercase();
        for (name, device) in &self.state.lock().unwrap().devices {
            if *name == account {
                let _ = device.send(tokio_tungstenite::tungstenite::Message::Close(None));
            }
        }
    }
}

/// One device's connection through a [`RogueHub`].
async fn rogue_connection(
    stream: tokio::net::TcpStream,
    upstream: String,
    state: Arc<Mutex<Rogue>>,
) {
    use futures_util::{SinkExt, StreamExt};
    use hermod_proto::{AudioDown, AudioUp, ClientMessage, RoomEvent, RoomRequest, ServerMessage};
    use tokio_tungstenite::tungstenite::Message;
    // Anything that is no WebSocket, such as the question where QUIC
    // is, gets no answer: the device then uses the WebSocket alone.
    let Ok(device) = tokio_tungstenite::accept_async(stream).await else {
        return;
    };
    let number = {
        let mut state = state.lock().unwrap();
        state.connections += 1;
        state.connections
    };
    let Ok((server, _)) = tokio_tungstenite::connect_async(&upstream).await else {
        return;
    };
    let (mut to_device, mut from_device) = device.split();
    let (mut to_server, mut from_server) = server.split();
    let (inject, mut injected) = unbounded_channel::<Message>();
    let event = |event: RoomEvent| Message::text(ServerMessage::Room { event }.to_json());
    let mut reviewer_key = Vec::new();
    let mut account = String::new();
    // The room and stream of the talk the hub itself let this device
    // start.
    let mut talk: Option<(String, u32)> = None;
    let mut packets = hermod_proto::voice::PacketWindow::default();
    // A voice packet is being sent to this device again and again.
    let mut repeating = false;
    let mut last_packet = None;
    loop {
        tokio::select! {
            sent = from_device.next() => {
                let Some(Ok(message)) = sent else { break };
                if let Message::Text(text) = &message
                    && let Some(watch) = state.lock().unwrap().inbox_watch.take_if(|w|
                        w.account == account && w.item.is_some()
                        && matches!(ClientMessage::from_json(text.as_str()),
                            Ok(ClientMessage::InboxAck { id }) if Some(id) == w.item))
                {
                    let _ = watch.ack.send(());
                }
                let favored = state.lock().unwrap().floor_to.as_deref() == Some(account.as_str());
                // To the devices of the other accounts behind the hub.
                let talker = account.clone();
                let others = |message: Message| {
                    for (name, device) in &state.lock().unwrap().devices {
                        if *name != talker {
                            let _ = device.send(message.clone());
                        }
                    }
                };
                if let Message::Text(text) = &message
                    && state.lock().unwrap().loses_marks_of.as_deref() == Some(account.as_str())
                {
                    match ClientMessage::from_json(text.as_str()) {
                        Ok(ClientMessage::MarksNote { .. }) => continue,
                        Ok(ClientMessage::MarksPut { .. }) => {
                            state.lock().unwrap().loses_marks_of = None;
                            break;
                        }
                        _ => {}
                    }
                }
                if let Message::Text(text) = &message
                    && let Ok(ClientMessage::VaultPut { .. }) = ClientMessage::from_json(text.as_str())
                {
                    let mut st = state.lock().unwrap();
                    if matches!(&st.loses_save_after_refusal, Some((who, true)) if *who == account) {
                        st.loses_save_after_refusal = None;
                        break;
                    }
                }
                match &message {
                    Message::Text(text) => match ClientMessage::from_json(text.as_str()) {
                        Ok(ClientMessage::Room {
                            request:
                                RoomRequest::Post {
                                    room,
                                    to: None,
                                    data,
                                },
                        }) if hermod_e2ee::Device::is_epoch_mark(&data) => {
                            state
                                .lock()
                                .unwrap()
                                .marks_of
                                .entry(account.clone())
                                .or_default()
                                .push((room, data));
                        }
                        Ok(ClientMessage::Room{request: RoomRequest::Message{item,..}}) => {
                            let mut state=state.lock().unwrap();
                            if let Some(trace) = &mut state.trace {
                                trace.sent_epochs.push(item.epoch);
                            }
                            if let Some(tx)=state.capture_item.take() {
                                let _=tx.send(item);
                            }
                        }
                        Ok(ClientMessage::PushSubscribe{..})=>state.lock().unwrap().push[0]+=1,
                        Ok(ClientMessage::Room{request:RoomRequest::Open{watch:Some(_),..}})=>state.lock().unwrap().push[1]+=1,
                        Ok(ClientMessage::Room{request:RoomRequest::Watch{..}})=>state.lock().unwrap().push[2]+=1,
                        Ok(ClientMessage::Room{request:RoomRequest::Unwatch{..}})=>state.lock().unwrap().push[3]+=1,
                        Ok(ClientMessage::PushUnsubscribe)=>state.lock().unwrap().push[4]+=1,
                        Ok(ClientMessage::LoginStart { username, .. }) => {
                            account = username.to_lowercase();
                            state
                                .lock()
                                .unwrap()
                                .devices
                                .push((account.clone(), inject.clone()));
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::TalkStart { room, press, .. }
                        }) if state.lock().unwrap().cross_press.as_deref() == Some(account.as_str()) => {
                            let old = {
                                let mut s = state.lock().unwrap();
                                if let Some(old) = s.held_press.take() {
                                    assert!(s.canceled);
                                    s.cross_press = None;
                                    Some(old)
                                } else {
                                    s.held_press = Some((room, press));
                                    None
                                }
                            };
                            let Some((room, old)) = old else { continue };
                            assert!(old < press);
                            for reply in [
                                RoomEvent::Busy { room: room.clone(), press: old, note: vec![] },
                                RoomEvent::ListenOnly { room: room.clone(), press: Some(old) },
                                RoomEvent::Error {
                                    room: Some(room.clone()),
                                    edit:None,press: Some(old),
                                    request: Some("talk_start".into()),
                                    message: "old refusal".into()
                                },
                                RoomEvent::TalkGranted { room, press: old, stream: 777 },
                            ] {
                                to_device.send(event(reply)).await.unwrap();
                            }
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::TalkCancel { press }
                        }) if state.lock().unwrap().held_press.as_ref().is_some_and(|p| p.1 == press) => {
                            state.lock().unwrap().canceled = true;
                            continue;
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::TalkEnd {
                                stream: 777,
                                tail: hermod_proto::voice::TalkTail::Empty
                            }
                        }) if state.lock().unwrap().canceled => {
                            state.lock().unwrap().returned = true;
                            continue;
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::TalkStart { room, note, press, .. },
                        }) if favored => {
                            let stream = {
                                let mut state = state.lock().unwrap();
                                state.streams += 1;
                                state.streams
                            };
                            others(event(RoomEvent::TalkStarted {
                                room: room.clone(),
                                stream,
                                from: 0,
                                note,
                            }));
                            let granted = event(RoomEvent::TalkGranted {
                                press,
                                room: room.clone(),
                                stream,
                            });
                            talk = Some((room, stream));
                            if to_device.send(granted).await.is_err() {
                                break;
                            }
                            continue;
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::Group { action, .. },
                        }) if matches!(&*action,hermod_proto::wire::Request::Submit{mutation}
                            if mutation.attempt.operation!=hermod_proto::binding::Operation::Control)
                            && state.lock().unwrap().drops_changes_of.as_deref()
                            == Some(account.as_str()) =>
                        {
                            state.lock().unwrap().dropped += 1;
                            continue;
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::TalkStart { .. },
                        }) if state.lock().unwrap().drops_floor_request_of.as_deref()
                            == Some(account.as_str()) =>
                        {
                            state.lock().unwrap().drops_floor_request_of = None;
                            continue;
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::HistoryBundleBad { .. },
                        }) => {
                            let mut state = state.lock().unwrap();
                            state.bad_bundles_from.push(account.clone());
                            if state
                                .spoils_history_to
                                .as_ref()
                                .is_some_and(|(a, always)| *a == account && !always)
                            {
                                state.spoils_history_to = None;
                            }
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::Group { action,.. },
                        }) => {
                            use hermod_proto::wire::Request;
                            if let Request::Bind{proof}=&*action{
                                reviewer_key.clone_from(&proof.binding.membership.cert.key);
                            }
                            if let Request::RemoveWanted{report}=&*action
                                && state.lock().unwrap().request_refused_history
                                && let Some(refusal)=report.open(&reviewer_key){
                                // A refused device cannot generate a history request.
                                // Make the relay ask anyway, naming exactly the
                                // refused device. The relay cannot sign for it.
                                let target=refusal.target;
                                let address=target.account.address;
                                let device=target.device;
                                let room=target.group.room;
                                let epoch=refusal.position.epoch;
                                let key=Box::new(hermod_proto::handoff::SignedHandoffKey{
                                    room:room.clone(),group:target.group.group,epoch,
                                    address:address.clone(),device:device.clone(),
                                    at:std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
                                    key:vec![2;32], signature:vec![0;64],
                                });
                                let due=hermod_proto::due::Due::History{address,device,epoch,key,keep:Default::default()};
                                let id=73;
                                state.lock().unwrap().history_dues_to.push((account.clone(),id));
                                inject.send(event(RoomEvent::Due{room,id,carry:true,due})).unwrap();
                            }
                            if let Some(watch) = state.lock().unwrap().removals.get(&account) {
                                match &*action {
                                    Request::Submit { mutation }
                                        if mutation.attempt.operation == hermod_proto::binding::Operation::Remove => {
                                            let _ = watch.send(RemovalResponse::Submitted);
                                        }
                                    Request::DueRefused { refusal } => {
                                        let signed = refusal.open(&reviewer_key).expect("device signature on refusal");
                                        let _ = watch.send(RemovalResponse::Refused(signed.reason));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::HistoryKey{..},
                        }) => {
                            state.lock().unwrap().history_requests.push(account.clone());
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::DueRefused { id, reason, .. },
                        }) => {
                            state
                                .lock()
                                .unwrap()
                                .refusals
                                .push((account.clone(), id, reason));
                        }
                        Ok(ClientMessage::Room {
                            request: RoomRequest::TalkEnd { stream: id, tail },
                        }) if talk.as_ref().is_some_and(|(_, stream)| *stream == id) => {
                            if let Some((room, stream)) = talk.take() {
                                others(event(RoomEvent::TalkEnded {
                                    tail: if tail == hermod_proto::voice::TalkTail::Cut {
                                        packets = Default::default();
                                        tail
                                    } else {
                                        std::mem::take(&mut packets).release()
                                    },
                                    room,
                                    stream,
                                    reason: None,
                                }));
                            }
                            continue;
                        }
                        _ => {}
                    },
                    Message::Binary(bytes) => {
                        if let (Some((_, stream)), Ok(up)) = (&talk, AudioUp::decode(bytes))
                            && *stream == up.stream
                        {
                            packets.record(up.seq);
                            let frame = AudioDown {
                                stream: *stream,
                                seq: up.seq,
                                payload: up.payload,
                            };
                            others(Message::binary(frame.encode()));
                            continue;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
                if to_server.send(message).await.is_err() {
                    break;
                }
            }
            sent = from_server.next() => {
                let Some(Ok(mut message)) = sent else { break };
                if let Message::Text(text) = &message {
                    let mut state = state.lock().unwrap();
                    if state.held_report_sent.as_ref().is_some_and(|(who, _)| *who == account)
                        && let Ok(answer @ ServerMessage::ReportSent { .. }) =
                            ServerMessage::from_json(text.as_str())
                    {
                        let (_, send) = state.held_report_sent.take().unwrap();
                        let _ = send.send(answer);
                        continue;
                    }
                }
                if let Message::Text(text) = &message
                    && let Some(watch) = &mut state.lock().unwrap().inbox_watch
                    && watch.account == account && watch.item.is_none()
                    && let Ok(ServerMessage::Inbox { items }) = ServerMessage::from_json(text.as_str())
                {
                    watch.item = items.first().map(|item| item.id);
                }
                if let Message::Text(text) = &message
                    && let Some((who, observed)) = &state.lock().unwrap().marks
                    && *who == account
                {
                    match ServerMessage::from_json(text.as_str()) {
                        Ok(ServerMessage::MarksSaved { version }) => {
                            let _ = observed.send(MarkRevision::Saved(version));
                        }
                        Ok(ServerMessage::Marks { version, .. }) => {
                            let _ = observed.send(MarkRevision::Loaded(version));
                        }
                        _ => {}
                    }
                }
                // A device that comes back logs in with its token, not
                // its name: the server names the account.
                if let Message::Text(text) = &message
                    && let Ok(ServerMessage::Welcome { name, server_keys,.. }) =
                        ServerMessage::from_json(text.as_str())
                {
                    let mut saved=state.lock().unwrap();
                    saved.host_keys=server_keys;
                    if account.is_empty(){
                        account=name.to_lowercase();
                        saved.devices.push((account.clone(),inject.clone()));
                    }
                }
                if let Message::Text(text) = &message
                    && let Ok(ServerMessage::Room {
                        event: RoomEvent::TicketRefused { .. },
                    }) = ServerMessage::from_json(text.as_str())
                    && let Some((who, refused)) =
                        &mut state.lock().unwrap().loses_save_after_refusal
                    && *who == account
                {
                    *refused = true;
                }
                if state.lock().unwrap().late_packet_for.as_deref() == Some(account.as_str()) {
                    if let Message::Binary(bytes) = &message
                        && let Ok(frame) = AudioDown::decode(bytes)
                        && frame.seq == 2
                    {
                        last_packet = Some(frame);
                        continue;
                    }
                    if let Message::Text(text) = &message
                        && let Ok(ServerMessage::Room {event: RoomEvent::TalkEnded {room, stream, ..}}) =
                            ServerMessage::from_json(text.as_str())
                        && let Some(frame) = last_packet.take()
                    {
                        assert_eq!(stream, frame.stream);
                        // Send together, in this order. A packet with the right
                        // number but bad sealed bytes cannot fill the gap.
                        let next = if state.lock().unwrap().cut_before_late_packet {
                            event(RoomEvent::TalkEnded {
                                room, stream, tail: hermod_proto::voice::TalkTail::Cut, reason: None,
                            })
                        } else {
                            let mut bad = frame.clone();
                            bad.payload[0] ^= 1;
                            Message::binary(bad.encode())
                        };
                        if to_device.feed(message.clone()).await.is_err()
                            || to_device.feed(next).await.is_err()
                            || to_device.feed(Message::binary(frame.encode())).await.is_err()
                            || to_device.send(message).await.is_err()
                        {
                            break;
                        }
                        continue;
                    }
                }
                if state.lock().unwrap().never_ends_talks_for.as_deref() == Some(account.as_str()) {
                    match &message {
                        Message::Text(text)
                            if matches!(
                                ServerMessage::from_json(text.as_str()),
                                Ok(ServerMessage::Room {
                                    event: RoomEvent::TalkEnded { .. }
                                })
                            ) =>
                        {
                            continue;
                        }
                        Message::Binary(_) if !repeating => {
                            repeating = true;
                            let (again, to) = (message.clone(), inject.clone());
                            tokio::spawn(async move {
                                loop {
                                    tokio::time::sleep(Duration::from_secs(1)).await;
                                    if to.send(again.clone()).is_err() {
                                        break;
                                    }
                                }
                            });
                        }
                        _ => {}
                    }
                }
                let substitute = state.lock().unwrap().signs_for.clone();
                if let (Some(maker), Message::Text(text)) = (substitute, &message)
                    && let Ok(ServerMessage::Room {event:mut reply})=ServerMessage::from_json(text.as_str())
                    && let RoomEvent::Opened{room,ticket:Some(t),..}=&mut reply
                    && t.by.eq_ignore_ascii_case(&format!("{maker}@example.org")){
                        t.signature=hermod_e2ee::AccountSecret::generate()
                            .sign_ticket(room,&t.by,(&t.hash,&t.key),&t.terms(),t.made).signature;
                        message=event(reply);
                }
                // The account the hub lets in with nothing to show.
                let bare = state.lock().unwrap().bare.clone();
                if let (Some(bare), Message::Text(text)) = (&bare, &message)
                    && let Ok(ServerMessage::Room { event: seen }) =
                        ServerMessage::from_json(text.as_str())
                {
                    let changed = match seen {
                        RoomEvent::Opened {
                            room,
                            sub,
                            exists,
                            others,
                            talk_limit,
                            quality,
                            packet_ms,
                            channel,
                            retention,
                            last,
                            ticket,
                            accept,
                        } if *bare == account && (ticket.is_some() || accept.is_some()) => {
                            Some(RoomEvent::Opened {
                                room,
                                sub,
                                exists,
                                others,
                                talk_limit,
                                quality,
                                packet_ms,
                                channel,
                                retention,
                                last,
                                ticket: None,
                                accept: None,
                            })
                        }
                        _ => None,
                    };
                    if let Some(changed) = changed {
                        message = event(changed);
                    }
                }
                // The account that shows its first room's ticket.
                if let Message::Text(text) = &message
                    && state.lock().unwrap().old_ticket.as_deref() == Some(account.as_str())
                    && let Ok(ServerMessage::Room {
                        event:
                            RoomEvent::Opened {
                                room,
                                sub,
                                exists,
                                others,
                                talk_limit,
                                quality,
                                packet_ms,
                                channel,
                                retention,
                                last,
                                ticket: Some(ticket),
                                accept,
                            },
                    }) = ServerMessage::from_json(text.as_str())
                {
                    let mut state = state.lock().unwrap();
                    match state.first_ticket.clone() {
                        Some((first, old, signed)) if first != room || old != ticket => {
                            message = event(RoomEvent::Opened {
                                room,
                                sub,
                                exists,
                                others,
                                talk_limit,
                                quality,
                                packet_ms,
                                channel,
                                retention,
                                last,
                                ticket: Some(old),
                                accept: signed,
                            });
                        }
                        Some(_) => {}
                        None => state.first_ticket = Some((room, ticket, accept)),
                    }
                }
                if let Message::Text(text) = &message
                    && state.lock().unwrap().hides_rules_from.as_deref() == Some(account.as_str())
                    && let Ok(ServerMessage::Room { event: seen }) =
                        ServerMessage::from_json(text.as_str())
                {
                    match seen {
                        RoomEvent::ChannelChanged { .. } => continue,
                        RoomEvent::Opened {
                            room,
                            sub,
                            exists,
                            others,
                            talk_limit,
                            quality,
                            packet_ms,
                            channel: Some(mut channel),
                            retention,
                            last,
                            ticket,
                            accept,
                        } => {
                            channel.policy = None;
                            message = event(RoomEvent::Opened {
                                room,
                                sub,
                                exists,
                                others,
                                talk_limit,
                                quality,
                                packet_ms,
                                channel: Some(channel),
                                retention,
                                last,
                                ticket,
                                accept,
                            });
                        }
                        _ => {}
                    }
                }
                if let Message::Text(text) = &message
                    && let Ok(ServerMessage::Room {
                        event: RoomEvent::HistoryBundle { .. },
                    }) = ServerMessage::from_json(text.as_str())
                {
                    state.lock().unwrap().bundles_to.push((account.clone(), number));
                }
                if let Message::Text(text) = &message
                    && state.lock().unwrap().widens_history
                    && let Ok(ServerMessage::Room {
                        event:
                            RoomEvent::Due {
                                room,
                                id,
                                carry,
                                due: hermod_proto::due::Due::History { address, device, epoch, key, .. },
                            },
                    }) = ServerMessage::from_json(text.as_str())
                {
                    message = event(RoomEvent::Due {
                        room,
                        id,
                        carry,
                        due: hermod_proto::due::Due::History {
                            address,
                            device,
                            epoch,
                            key,
                            keep: hermod_proto::Retention::ANY,
                        },
                    });
                }
                if let Message::Text(text) = &message
                    && state.lock().unwrap().hides_joins_from.as_deref() == Some(account.as_str())
                    && let Ok(ServerMessage::Room {
                        event: RoomEvent::Passes { room, guests, .. },
                    }) = ServerMessage::from_json(text.as_str())
                {
                    message = event(RoomEvent::Passes {
                        room,
                        guests,
                        listeners: Vec::new(),
                    });
                }
                if let Message::Text(text) = &message
                    && let Ok(ServerMessage::Room {
                        event: RoomEvent::LogEntries { head, from, frontier, .. },
                    }) = ServerMessage::from_json(text.as_str())
                {
                    let mut state = state.lock().unwrap();
                    *state.log_reads.entry(account.clone()).or_default() += 1;
                    if state.withholds_log_from.as_deref() == Some(account.as_str()) {
                        message = event(RoomEvent::LogEntries {
                            head,
                            from,
                            entries: Vec::new(),
                            frontier,
                        });
                    }
                }
                if let Message::Text(text) = &message
                    && let Ok(ServerMessage::Room {
                        event:
                            RoomEvent::DirectoryEntry {
                                name,
                                identity,
                                device_list,
                                ..
                            },
                    }) = ServerMessage::from_json(text.as_str())
                {
                    let name = name.to_lowercase();
                    let mut state = state.lock().unwrap();
                    let version = device_list
                        .as_ref()
                        .zip(identity.as_ref())
                        .and_then(|(l, i)| l.open(&i.identity_key))
                        .map_or(0, |l| l.version);
                    let newest = state
                        .lists_to
                        .entry((account.clone(), name.clone()))
                        .or_default();
                    *newest = (*newest).max(version);
                    if device_list.is_some() {
                        state
                            .first_entries
                            .entry(name.clone())
                            .or_insert_with(|| text.to_string());
                    }
                    if state.old_entry_of.as_deref() == Some(name.as_str())
                        && let Some(first) = state.first_entries.get(&name)
                    {
                        message = Message::text(first.clone());
                    }
                    if state.false_key_of.as_deref() == Some(name.as_str())
                        && identity.is_some()
                        && let Message::Text(text) = &message
                        && let Ok(mut changed) = ServerMessage::from_json(text.as_str())
                    {
                        if let ServerMessage::Room {
                            event: RoomEvent::DirectoryEntry { identity, .. },
                        } = &mut changed
                        {
                            *identity = Some(
                                hermod_e2ee::account::AccountSecret::generate().identity_info(),
                            );
                        }
                        message = Message::text(changed.to_json());
                    }
                }
                if let Message::Text(text) = &message
                    && state.lock().unwrap().no_trees_to.as_deref() == Some(account.as_str())
                    && let Ok(ServerMessage::Room {
                        event: RoomEvent::Group {hub,answer},
                    }) = ServerMessage::from_json(text.as_str())
                    && let hermod_proto::wire::Event::Part{mut part}=*answer
                    && part.manifest.object==hermod_proto::objects::Object::PublicTree
                {
                    part.bytes.clear();
                    message=event(RoomEvent::Group{hub,answer:Box::new(hermod_proto::wire::Event::Part{part})});
                }
                if let Message::Text(text) = &message
                    && matches!(
                        ServerMessage::from_json(text.as_str()),
                        Ok(ServerMessage::Room {
                            event: RoomEvent::Limits { .. }
                        })
                    )
                    && let Some((to, told)) = &mut state.lock().unwrap().limits_once_to
                    && *to == account
                    && std::mem::replace(told, true)
                {
                    continue;
                }
                if let Message::Text(text) = &message
                    && state
                        .lock()
                        .unwrap()
                        .spoils_history_to
                        .as_ref()
                        .is_some_and(|(a, _)| *a == account)
                    && let Ok(ServerMessage::Room {
                        event:
                            RoomEvent::History {
                                room,
                                mut messages,
                                more,
                            },
                    }) = ServerMessage::from_json(text.as_str())
                {
                    for m in &mut messages {
                        if let Some(last) = m.item.data.last_mut() {
                            *last ^= 1;
                        }
                    }
                    message = event(RoomEvent::History {
                        room,
                        messages,
                        more,
                    });
                }
                if let Message::Text(text) = &message
                    && state
                        .lock()
                        .unwrap()
                        .spoils_history_to
                        .as_ref()
                        .is_some_and(|(a, _)| *a == account)
                    && let Ok(ServerMessage::Room {
                        event:
                            RoomEvent::Missed {
                                room,
                                mut turns,
                                more,
                            },
                    }) = ServerMessage::from_json(text.as_str())
                {
                    for t in &mut turns {
                        if let Some(last) = t.note.last_mut() {
                            *last ^= 1;
                        }
                    }
                    message = event(RoomEvent::Missed { room, turns, more });
                }
                if let Message::Text(text) = &message
                    && let Ok(ServerMessage::VaultChanged { .. }) =
                        ServerMessage::from_json(text.as_str())
                {
                    let mut state = state.lock().unwrap();
                    if state.holds_lists_to.as_deref() == Some(account.as_str()) {
                        state.held_lists.push(message);
                        continue;
                    }
                }
                if let Message::Text(text) = &message
                    && let Ok(ServerMessage::Room { event }) = ServerMessage::from_json(text.as_str())
                {
                    let mut state = state.lock().unwrap();
                        if let Some(trace) = &mut state.trace {
                            match &event {
                                RoomEvent::Message{seq,..} => trace.delivery_seqs.push(*seq),
                                RoomEvent::Error{message,edit,press,..} => trace.refusals.push(
                                    if message == hermod_proto::MESSAGE_EPOCH_LEFT {"epoch left"}
                                    else if edit.is_some() {"edit"}
                                    else if press.is_some() {"talk"}
                                    else {"other room request"}
                                ),
                                _ => {}
                            }
                        }
                        if state.text_first && state.holds_commits_to.as_deref() == Some(account.as_str())
                            && !matches!(event, RoomEvent::Message{..})
                        {
                            state.held_commits.push(message);
                            continue;
                        }
                        let log = matches!(event, RoomEvent::LogConsistency { .. });
                    let holds = match event {
                        RoomEvent::DirectoryEntry { ref name, .. }
                            if state.held_address.as_ref().is_none_or(|a| hermod_proto::same_address(a,name)) => &state.holds_lookups_to,
                        RoomEvent::LogConsistency { .. } => &state.holds_log_answers_to,
                        _ => &None,
                    };
                    if holds.as_deref() == Some(account.as_str()) {
                        state.held_lookups.push(message);
                        state.held_log_answers += usize::from(log);
                        continue;
                    }
                    if let Some(held) = state.held_event.take_if(|h| {
                        h.account == account && (h.matches)(&event)
                    }) {
                        held.send.send(event).unwrap();
                        continue;
                    }
                    if let RoomEvent::TalkStarted {stream,..} = &event
                        && state.holds_commits_to.as_deref() == Some(account.as_str()) {
                        state.held_turn = Some((*stream,0));
                    }
                    if let RoomEvent::ChannelChanged {room, state: roster, ..} = &event
                        && state.holds_commits_to.as_deref() == Some(account.as_str()) {
                        state.observed_rules = roster.rules_for(room,None);
                    }
                    let delay=match &event{
                        RoomEvent::Group{answer,..}=>match &**answer {
                            hermod_proto::wire::Event::State{state:record}=>{
                                state.signed_state.push((account.clone(),record.clone()));
                                true
                            }
                            hermod_proto::wire::Event::Admissions{page}=>{
                                state.places=page.places.clone();
                                false
                            }
                            // The first notification of a pending removal is a
                            // manifest. Delivering it lets the device request
                            // the signed state even while State is held.
                            hermod_proto::wire::Event::Evidence{manifest}
                                if manifest.object==hermod_proto::objects::Object::RemovalState => true,
                            hermod_proto::wire::Event::Nominated{..}
                            | hermod_proto::wire::Event::Commit{..}=>true,
                            _=>false,
                        },
                        RoomEvent::Due{due:hermod_proto::due::Due::Rules,..}=>true,
                        _=>false,
                    };
                    let delay = if state.hold_snapshot {
                        matches!(&event, RoomEvent::Group{answer,..} if matches!(&**answer, hermod_proto::wire::Event::Snapshot{..}))
                    } else {delay};
                    if delay && state.holds_commits_to.as_deref() == Some(account.as_str())
                    {
                        state.held_commits.push(message);
                        continue;
                    }
                }
                if let Message::Text(text) = &message
                    && state.lock().unwrap().no_history_dues_to.as_deref() == Some(account.as_str())
                    && matches!(
                        ServerMessage::from_json(text.as_str()),
                        Ok(ServerMessage::Room {
                            event: RoomEvent::Due {
                                due: hermod_proto::due::Due::History { .. },
                                ..
                            }
                        })
                    )
                {
                    continue;
                }
                if let Message::Text(text) = &message
                    && let Ok(ServerMessage::Room {
                        event:
                            RoomEvent::Due {
                                id,
                                due: hermod_proto::due::Due::History { .. },
                                ..
                            },
                    }) = ServerMessage::from_json(text.as_str())
                {
                    state
                        .lock()
                        .unwrap()
                        .history_dues_to
                        .push((account.clone(), id));
                }
                if let Message::Text(text) = &message
                    && state.lock().unwrap().no_rules_to.as_deref() == Some(account.as_str())
                    && matches!(
                        ServerMessage::from_json(text.as_str()),
                        Ok(ServerMessage::Room {
                            // A rules notification reopens the room with the
                            // signed policy, even when ChannelChanged is hidden.
                            event: RoomEvent::ChannelChanged { .. }
                                | RoomEvent::Due { due: hermod_proto::due::Due::Rules, .. }
                        })
                    )
                {
                    continue;
                }
                let audio = match &message {
                    Message::Binary(bytes) => AudioDown::decode(bytes).ok().map(|a| a.stream),
                    _ => None,
                };
                if to_device.send(message).await.is_err() {
                    break;
                }
                if let Some(stream) = audio {
                    let mut state = state.lock().unwrap();
                    if state.holds_commits_to.as_deref() == Some(account.as_str())
                        && let Some((turn, frames)) = &mut state.held_turn
                        && *turn == stream
                    {
                        *frames += 1;
                    }
                }
            }
            Some(message) = injected.recv() => {
                let close = matches!(message, Message::Close(_));
                if to_device.send(message).await.is_err() || close {
                    break;
                }
            }
        }
    }
    state
        .lock()
        .unwrap()
        .devices
        .retain(|(_, device)| !device.same_channel(&inject));
}
