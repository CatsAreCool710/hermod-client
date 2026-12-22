//! Drives the client engine against a real server, with a fake microphone
//! and speaker.

mod common;

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use common::*;
use hermod_core::engine::{
    self, Command, Event, Hidden, Login, Moderate, Refusal, Secret, VoiceAhead,
};
use hermod_e2ee::RoomKey;
use hermod_proto::moderation::{QualityRange, VoiceQuality};
use hermod_proto::{AdminRequest, Availability, ClientMessage, Retention, Status, Target};

#[test]
fn preparation_accepts_an_empty_generation_without_a_conversion_snapshot() {
    for hub in [None, Some("example.net")] {
        let mut message = serde_json::json!({
            "type":"room",
            "event":{"type":"group","hub":hub,"answer":{
                "event":"preparation","room":"r","channel":null,
                "generation":1,"revision":0,"control_revision":0
            }}
        });
        assert!(hermod_proto::ServerMessage::from_json(&message.to_string()).is_ok());
        message["event"]["answer"]["frozen"] = serde_json::Value::Null;
        assert!(hermod_proto::ServerMessage::from_json(&message.to_string()).is_err());
    }
}

/// Only tests where Kim creates public channels grant her this
/// server role. Refusal and ordinary-account fixtures stay unchanged.
async fn start_server_for_public_creation() -> Server {
    let server = start_server().await;
    server.run(&["user", "make-admin", "Kim"], "");
    server
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_password_closes_with_the_reason() {
    let server = start_server().await;
    let mut c = Client::start(&server, "Kim", "wrong password");
    let Event::Closed(reason) = c.wait(|e| matches!(e, Event::Closed(_))).await else {
        unreachable!()
    };
    assert!(reason.contains("Wrong address or password"), "{reason}");
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_server_is_reported() {
    let mut c = Client::start("127.0.0.1:1", "Kim", PASSWORD);
    let Event::Closed(reason) = c.wait(|e| matches!(e, Event::Closed(_))).await else {
        unreachable!()
    };
    assert!(reason.contains("Could not connect"), "{reason}");
}

#[tokio::test(flavor = "multi_thread")]
async fn login_shows_address_and_echo() {
    let server = start_server().await;
    let mut c = Client::start(&server, "kim", PASSWORD);
    let connected = c.wait(|e| matches!(e, Event::Connected { .. })).await;
    assert!(
        matches!(&connected, Event::Connected { name, address, role: None, .. } if name == "Kim" && address == "Kim@example.org"),
        "{connected:?}"
    );
    let Event::Lists { channels, contacts } = c
        .wait_up_to(LOGIN_WAIT, |e| matches!(e, Event::Lists { .. }))
        .await
    else {
        unreachable!()
    };
    assert!(channels.is_empty());
    assert_eq!(contacts[0].name, "Echo");
}

/// A callback crossing the grant and one delayed until after release.
/// Keep both markers from the turn through Opus, the real Echo relay
/// and decoding. Nothing before the grant or after key-up belongs.
#[tokio::test(flavor = "multi_thread")]
async fn echo_keeps_the_first_and_last_markers_of_a_delayed_turn() {
    use engine::{Mic, Speaker};
    use hermod_core::audio::{
        CaptureWindow, Codec, MicEncoder, MicPacket, PacketLength, Quality, StreamDecoder, Tone,
    };
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    struct Markers {
        rate: u32,
        tx: UnboundedSender<MicPacket>,
        encoder: Mutex<Option<MicEncoder>>,
        waiting: AtomicBool,
    }
    impl Markers {
        fn deliver(&self, tag: u64, window: &CaptureWindow, block: usize) {
            let mut enc = self.encoder.lock().unwrap();
            let enc = enc.as_mut().unwrap();
            let rate = self.rate as usize;
            let signal: Vec<_> = (block * rate / 100..(block + 1) * rate / 100)
                .map(|n| {
                    let hz = match n * 1000 / rate {
                        15..35 => 500.0,
                        35..95 => return 0.0,
                        95..115 => 1000.0,
                        _ => 2000.0,
                    };
                    (std::f32::consts::TAU * hz * n as f32 / rate as f32).sin() * 0.5
                })
                .collect();
            let (part, done) =
                window.samples(Duration::from_millis(block as u64 * 10), self.rate, &signal);
            for packet in enc.push(part) {
                self.tx.send((tag, packet)).unwrap();
            }
            if done {
                for packet in enc.flush() {
                    self.tx.send((tag, packet)).unwrap();
                }
                self.tx.send((tag, Vec::new())).unwrap();
            }
        }
    }
    impl Mic for Markers {
        fn prepare(&self, waiting: bool) {
            self.waiting
                .store(waiting, std::sync::atomic::Ordering::SeqCst);
        }
        fn begin_turn(&self, tag: u64, q: Quality, l: PacketLength) {
            assert!(self.waiting.load(std::sync::atomic::Ordering::SeqCst));
            *self.encoder.lock().unwrap() = Some(MicEncoder::with_quality(self.rate, q, l));
            let window = CaptureWindow::granted(Duration::from_millis(15));
            for block in 0..9 {
                self.deliver(tag, &window, block);
            }
        }
        fn end_turn(&self, tag: u64, flush: bool) {
            if !flush {
                return;
            }
            let mut window = CaptureWindow::granted(Duration::from_millis(15));
            window.release(Duration::from_millis(115));
            for block in 9..12 {
                self.deliver(tag, &window, block);
            }
        }
    }
    struct Listen(Option<StreamDecoder>, Arc<Mutex<Vec<f32>>>);
    impl Speaker for Listen {
        fn voice_started(&mut self, _stream: u32, codec: Codec) {
            self.0 = Some(StreamDecoder::new(48_000, codec));
        }
        fn voice_frame(&mut self, _stream: u32, seq: u32, payload: &[u8]) {
            self.1
                .lock()
                .unwrap()
                .extend(self.0.as_mut().unwrap().decode(seq, payload));
        }
        fn voice_ended(&mut self, _stream: u32) {
            self.1
                .lock()
                .unwrap()
                .extend(self.0.take().unwrap().flush());
        }
        fn tone(&mut self, _tone: Tone) {}
    }
    let server = start_server().await;
    for (name, rate) in [("Kim", 16_000), ("Sam", 44_100), ("Bo", 48_000)] {
        let (tx, rx) = unbounded_channel();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let mut client = Client::start_with_sound(
            Login {
                server: server.to_string(),
                username: name.into(),
                secret: Secret::Password(PASSWORD.into()),
                remember_as: None,
                key_store: None,
                keep_trying: false,
            },
            Markers {
                rate,
                tx: tx.clone(),
                encoder: Mutex::new(None),
                waiting: AtomicBool::new(false),
            },
            (tx, rx),
            Listen(None, heard.clone()),
        );
        client.wait_logged_in().await;
        client.send(Command::TalkStart(echo()));
        assert_eq!(client.wait(is_talking).await, talking(true, &echo()));
        client.send(Command::TalkStop);
        assert_eq!(client.wait(is_talking).await, talking(false, &echo()));
        client.wait_say("Echo done").await;
        let samples = heard.lock().unwrap();
        let peak = |hz: f32| {
            samples
                .windows(240)
                .step_by(24)
                .map(|piece| {
                    let mut re = 0.0;
                    let mut im = 0.0;
                    for (i, sample) in piece.iter().enumerate() {
                        let (sin, cos) =
                            (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin_cos();
                        re += sample * cos;
                        im += sample * sin;
                    }
                    re.hypot(im) / 120.0
                })
                .fold(0.0, f32::max)
        };
        assert!(peak(500.0) > 0.15, "first marker missing at {rate}");
        assert!(peak(1000.0) > 0.15, "last marker missing at {rate}");
        assert!(peak(2000.0) < 0.10, "sound outside the turn at {rate}");
    }
}

/// An input stream can open successfully and then provide no usable
/// samples. Finish that turn, explain the silence and allow another try.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_echo_turn_is_explained_and_the_next_one_plays() {
    use hermod_core::audio::{MicPacket, PacketLength, Quality};
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    struct Input(UnboundedSender<MicPacket>, AtomicBool);
    impl engine::Mic for Input {
        fn begin_turn(&self, tag: u64, _: Quality, _: PacketLength) {
            if self.1.swap(true, std::sync::atomic::Ordering::Relaxed) {
                self.0.send((tag, vec![1; 10])).unwrap();
            }
        }
        fn end_turn(&self, tag: u64, flush: bool) {
            if flush {
                self.0.send((tag, Vec::new())).unwrap();
            }
        }
    }
    let server = start_server().await;
    let (tx, rx) = unbounded_channel();
    let speaker = FakeSpeaker::default();
    let mut kim = Client::start_with_sound(
        Login {
            server: server.to_string(),
            username: "Kim".into(),
            secret: Secret::Password(PASSWORD.into()),
            remember_as: None,
            key_store: None,
            keep_trying: false,
        },
        Input(tx.clone(), AtomicBool::new(false)),
        (tx, rx),
        speaker.clone(),
    );
    kim.wait_logged_in().await;
    for expected in ["No audio was sent.", "Echo done"] {
        kim.send(Command::TalkStart(echo()));
        assert_eq!(kim.wait(is_talking).await, talking(true, &echo()));
        kim.send(Command::TalkStop);
        assert_eq!(kim.wait(is_talking).await, talking(false, &echo()));
        kim.wait_say(expected).await;
    }
    assert_eq!(
        speaker
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.starts_with("frame "))
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn echo_round_trip() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;

    kim.send(Command::TalkStart(echo()));
    assert_eq!(kim.wait(is_talking).await, talking(true, &echo()));
    kim.send(Command::TalkStop);
    assert_eq!(kim.wait(is_talking).await, talking(false, &echo()));

    kim.wait_say("Echo done").await;
    // The encoder handed over all three packets before release.
    let played = kim.played();
    // The three frames come back in order, between start and end.
    let voice: Vec<&str> = played
        .iter()
        .map(String::as_str)
        .filter(|p| !p.starts_with("tone") && !p.starts_with("duck"))
        .collect();
    assert_eq!(
        voice,
        ["start", "frame 1", "frame 2", "frame 3", "end"],
        "{played:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn talk_goes_to_the_chosen_conversation_or_whoever_talked_last() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;

    // Nothing chosen, no one heard: said, not talked.
    kim.send(Command::Talk);
    kim.wait_say("No conversation is selected").await;
    kim.send(Command::TalkReply);
    kim.wait_say("No one has talked to you yet").await;

    // Chosen: told back for scripts, and talk goes there.
    kim.send(Command::Select(Some(echo())));
    let targets = kim.wait(|e| matches!(e, Event::TalkTargets { .. })).await;
    assert_eq!(
        targets,
        Event::TalkTargets {
            mode: engine::TalkMode::Selected,
            selected: Some(echo()),
            last_heard: None,
            held: None,
        }
    );
    kim.send(Command::TalkToggle);
    assert_eq!(kim.wait(is_talking).await, talking(true, &echo()));
    kim.send(Command::TalkToggle);
    assert_eq!(kim.wait(is_talking).await, talking(false, &echo()));

    // Echo's turn coming back makes it the one last heard: reply goes there.
    let heard = kim
        .wait(|e| {
            matches!(
                e,
                Event::TalkTargets {
                    last_heard: Some(_),
                    ..
                }
            )
        })
        .await;
    assert!(
        matches!(&heard, Event::TalkTargets { last_heard: Some(t), .. } if *t == echo()),
        "{heard:?}"
    );
    kim.wait_say("Echo done").await;
    kim.send(Command::SetTalkMode(engine::TalkMode::LastHeard));
    kim.wait(|e| {
        matches!(
            e,
            Event::TalkTargets {
                mode: engine::TalkMode::LastHeard,
                ..
            }
        )
    })
    .await;
    kim.send(Command::Scripted(Box::new(Command::TalkReply)));
    assert_eq!(
        kim.wait(is_talking).await,
        Event::Talking {
            on: true,
            to: Some(echo()),
            scripted: true,
        }
    );
    kim.send(Command::TalkStop);
    kim.wait(is_talking).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hands_free_talks_while_you_speak_but_never_ends_a_key_turn() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    kim.send(Command::Select(Some(echo())));
    kim.wait(|e| matches!(e, Event::TalkTargets { .. })).await;

    // Off: speaking starts nothing.
    kim.send(Command::SetVox(false));
    kim.wait(|e| matches!(e, Event::Vox(false))).await;
    kim.send(Command::VoiceHeard(true));
    kim.send(Command::VoiceHeard(false));

    // On: a turn while you speak.
    kim.send(Command::SetVox(true));
    kim.wait(|e| matches!(e, Event::Vox(true))).await;
    kim.wait_say("Voice activity on").await;
    kim.send(Command::VoiceHeard(true));
    assert_eq!(kim.wait(is_talking).await, talking(true, &echo()));
    kim.send(Command::VoiceHeard(false));
    assert_eq!(kim.wait(is_talking).await, talking(false, &echo()));
    kim.wait_say("Echo done").await;

    // A turn of the talk key's: speaking and stopping leave it on.
    kim.send(Command::TalkToggle);
    assert_eq!(kim.wait(is_talking).await, talking(true, &echo()));
    kim.send(Command::VoiceHeard(true));
    kim.send(Command::VoiceHeard(false));
    kim.send(Command::TalkToggle);
    assert_eq!(kim.wait(is_talking).await, talking(false, &echo()));

    kim.send(Command::SetVox(false));
    kim.wait_say("Voice activity off").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_server_the_address_needs_a_domain() {
    let mut c = Client::start("", "kim", PASSWORD);
    let Event::Closed(reason) = c.wait(|e| matches!(e, Event::Closed(_))).await else {
        unreachable!()
    };
    assert!(reason.contains("full address"), "{reason}");
}

#[tokio::test(flavor = "multi_thread")]
async fn discovery_finds_the_server_for_a_domain() {
    // Users are kim@example.net; the server answers somewhere else.
    let addr = start_server_for("example.net", true).await;
    let doc = engine::discover_at(&format!("http://{addr}/.well-known/hermod"))
        .await
        .unwrap();
    assert_eq!(doc.domain, "example.net");
    assert_eq!(doc.websocket, format!("ws://{addr}/ws"));

    // Logging in at the discovered address with the full address works.
    let mut c = Client::start(&doc.websocket, "kim@example.net", PASSWORD);
    let connected = c.wait(|e| matches!(e, Event::Connected { .. })).await;
    assert!(
        matches!(&connected, Event::Connected { address, .. } if address == "Kim@example.net"),
        "{connected:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_that_is_not_hermod_is_refused() {
    let addr = start_server().await;
    // The server's root page is plain text, not a discovery document.
    assert!(
        engine::discover_at(&format!("http://{addr}/"))
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn staying_logged_in_uses_a_device_token() {
    let server = start_server().await;
    let mut c = Client::start_with(Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Test laptop".into()),
        key_store: None,
        keep_trying: false,
    });
    let Event::DeviceToken(token) = c.wait(|e| matches!(e, Event::DeviceToken(_))).await else {
        unreachable!()
    };
    c.wait(|e| matches!(e, Event::Connected { .. })).await;
    // Closed before the next starts: while both are open, both could set
    // the account's keys up, and the one that did last shuts the other out.
    c.send(Command::Quit);
    c.wait(|e| matches!(e, Event::Closed(_))).await;

    // Next start: no password, just the saved token.
    let token_login = |token: &Hidden| Login {
        server: server.to_string(),
        username: String::new(),
        secret: Secret::Token(token.clone()),
        remember_as: None,
        key_store: None,
        keep_trying: false,
    };
    let mut again = Client::start_with(token_login(&token));
    let connected = again.wait(|e| matches!(e, Event::Connected { .. })).await;
    assert!(matches!(&connected, Event::Connected { name, .. } if name == "Kim"));

    // Logging out for good revokes it, and the app hears so next time.
    again.send(Command::Send(ClientMessage::ForgetDevice { device: None }));
    again.wait_say("This device is logged out").await;
    let mut third = Client::start_with(token_login(&token));
    third
        .wait(|e| matches!(e, Event::LoginRefused(Refusal::Invalid)))
        .await;
}

/// What a person does in their browser: log in on the server's page and
/// allow the app. Returns the code the page shows.
async fn approve_in_browser(server: &str, url: &str, name: &str) -> String {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let cookie = web_session(server, name).await;
    let page = http
        .get(url)
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let csrf = form_value(&page, "csrf");
    let res = http
        .post(url)
        .header("cookie", &cookie)
        .form(&[("csrf", csrf.as_str()), ("decision", "allow")])
        .send()
        .await
        .unwrap();
    // Back to the app's listener on this computer.
    res.headers()["location"].to_str().unwrap().to_string()
}

/// A value in a form on a page: `<input ... name="NAME" value="...">`.
fn form_value(page: &str, name: &str) -> String {
    let needle = format!("name=\"{name}\" value=\"");
    let at = page.find(&needle).expect("the form field") + needle.len();
    page[at..at + page[at..].find('"').unwrap()].to_string()
}

/// A browser's session cookie for `name`'s account on the web pages, from
/// the login form. The session cookie is Secure, so it is carried by hand
/// over plain HTTP.
async fn web_session(server: &str, name: &str) -> String {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let (login_id, finalization) = web_proof(&http, server, name).await;
    let res = http
        .post(format!("http://{server}/login"))
        .form(&[
            ("username", name),
            ("login_id", login_id.as_str()),
            ("finalization", finalization.as_str()),
        ])
        .send()
        .await
        .unwrap();
    res.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

async fn web_proof(http: &reqwest::Client, server: &str, name: &str) -> (String, String) {
    // As the browser does, use a fresh OPAQUE login for each action.
    let (login, request) = hermod_opaque::login_start(PASSWORD).unwrap();
    let body = format!(
        r#"{{"username":"{name}","request":"{}"}}"#,
        hermod_proto::to_b64(&request)
    );
    let answer = http
        .post(format!("http://{server}/login/start"))
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    let response = hermod_proto::from_b64(answer["response"].as_str().unwrap()).unwrap();
    let finalization = hermod_proto::to_b64(&login.finish(PASSWORD, &response).unwrap());
    (answer["id"].as_str().unwrap().to_owned(), finalization)
}

#[tokio::test(flavor = "multi_thread")]
async fn every_device_hears_about_web_closure_and_the_other_device_can_stop_it() {
    use hermod_proto::email::{Event as Mail, Kind, Request};
    let server = start_server().await;
    let mut phone = Client::logged_in(&server, "Kim").await;
    let mut laptop = Client::start(&server, "Kim", PASSWORD);
    laptop.wait(|e| matches!(e, Event::Connected { .. })).await;
    let http = reqwest::Client::new();
    let cookie = web_session(&server, "Kim").await;
    let url = format!("http://{server}/account");
    let account = http
        .get(&url)
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let csrf = form_value(&account, "csrf");
    let request = || http.post(format!("{url}/delete")).header("cookie", &cookie);
    let review = request()
        .form(&[("action", "review"), ("csrf", csrf.as_str())])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let (id, proof) = web_proof(&http, &server, "Kim").await;
    let reply = request()
        .form(&[
            ("action", "delete"),
            ("csrf", csrf.as_str()),
            ("username", "Kim"),
            ("review", &form_value(&review, "review")),
            ("login_id", &id),
            ("finalization", &proof),
        ])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(reply.contains("Deletion requested"));
    let notice = |e: &Event| matches!(e,Event::Email(Mail::Notice{pending}) if pending.kind==Kind::Closure && pending.applies_at.is_some());
    let first = phone.wait(notice).await;
    let other = laptop.wait(notice).await;
    assert!(first == other);
    let Event::Email(Mail::Notice { pending }) = other else {
        panic!()
    };
    laptop.send(Command::Email(Request::Stop {
        kind: Kind::Closure,
        id: pending.id,
    }));
    let settled =
        |e: &Event| matches!(e,Event::Email(Mail::Status{status}) if status.pending.is_empty());
    phone.wait(settled).await;
    laptop.wait(settled).await;
    let account = http
        .get(&url)
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(account.contains("Delete your account") && !account.contains("Stop it"));
}

/// Pressing talk again while a turn is on leaves the turn on, and says so,
/// so it can still be stopped.
#[tokio::test(flavor = "multi_thread")]
async fn starting_while_talking_keeps_the_turn_on() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;

    kim.send(Command::TalkStart(echo()));
    assert_eq!(kim.wait(is_talking).await, talking(true, &echo()));
    kim.send(Command::TalkStart(Target::Contact(
        "Sam@example.org".into(),
    )));
    // The turn on now, to where it is: not talking off.
    assert_eq!(kim.wait(is_talking).await, talking(true, &echo()));
    kim.wait_say("Already talking to Echo").await;
    kim.send(Command::TalkStop);
    assert_eq!(kim.wait(is_talking).await, talking(false, &echo()));
    kim.wait_say("Echo done").await;
}

/// A turn a script starts through the control socket says so, and what
/// only the program running Hermod may do is refused.
#[tokio::test(flavor = "multi_thread")]
async fn scripted_turns_are_marked_and_account_commands_refused() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;

    kim.send(Command::Scripted(Box::new(Command::TalkStart(echo()))));
    assert_eq!(
        kim.wait(is_talking).await,
        Event::Talking {
            on: true,
            to: Some(echo()),
            scripted: true
        }
    );
    kim.send(Command::Scripted(Box::new(Command::TalkStop)));
    assert_eq!(
        kim.wait(is_talking).await,
        Event::Talking {
            on: false,
            to: Some(echo()),
            scripted: true
        }
    );
    kim.send(Command::Scripted(Box::new(Command::ChangeKeys)));
    kim.wait_say(hermod_core::control::ONLY_WHERE_RUNNING).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn quic_first_and_the_websocket_without_it() {
    for quic in [true, false] {
        let server = start_server_with("example.org", false, quic).await;
        let mut c = Client::start(&server, "Kim", PASSWORD);
        let connected = c.wait(|e| matches!(e, Event::Connected { .. })).await;
        assert!(
            matches!(connected, Event::Connected { quic: q, .. } if q == quic),
            "with QUIC {quic}: {connected:?}"
        );
        // Echo plays back either way: audio as datagrams, or WebSocket frames.
        c.send(Command::TalkStart(echo()));
        c.wait(|e| matches!(e, Event::Talking { on: true, .. }))
            .await;
        c.send(Command::TalkStop);
        c.wait(|e| matches!(e, Event::Talking { on: false, .. }))
            .await;
        c.wait_say("Echo done").await;
        let voice = c
            .played()
            .iter()
            .filter(|p| !p.starts_with("tone") && !p.starts_with("duck"))
            .count();
        assert!(voice >= 3, "with QUIC {quic}: {:?}", c.played());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn android_callback_opens_the_approved_profile_and_token_works_once() {
    use hermod_core::oauth::{BrowserLogin, approved_address};
    let server = start_server().await;
    let addr = server.to_string();
    let (login, receiver) = tokio::task::spawn_blocking(move || {
        BrowserLogin::android(&addr, "sam@example.org", "Test phone", false)
    })
    .await
    .unwrap()
    .unwrap();
    let back = approve_in_browser(&server, &login.url, "Kim").await;
    assert!(receiver.receive(&back));
    assert!(!receiver.receive(&back));
    let (address, token) = tokio::task::spawn_blocking(move || {
        let socket = login.websocket.clone();
        let token = login
            .finish(&AtomicBool::new(false), Duration::from_secs(10))
            .unwrap();
        (approved_address(&socket, &token).unwrap(), token)
    })
    .await
    .unwrap();
    assert!(address.to_lowercase().starts_with("kim@"));
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::start_with(Login {
        server: server.to_string(),
        username: address,
        secret: Secret::Token(token),
        remember_as: None,
        key_store: Some(dir.path().join("kim.db")),
        keep_trying: false,
    });
    let connected = c.wait(|e| matches!(e, Event::Connected { .. })).await;
    assert!(matches!(&connected,Event::Connected{name,..} if name=="Kim"));
}

#[tokio::test(flavor = "multi_thread")]
async fn logging_in_through_the_web_page() {
    use hermod_core::oauth::BrowserLogin;
    let server = start_server().await;
    let addr = server.to_string();
    let login = tokio::task::spawn_blocking(move || {
        BrowserLogin::start(&addr, "kim@example.org", "Test terminal")
    })
    .await
    .unwrap()
    .unwrap();
    assert!(login.url.contains("/oauth/authorize?"), "{}", login.url);
    let back = approve_in_browser(&server, &login.url, "Kim").await;
    assert!(back.starts_with("http://127.0.0.1:"));
    let waiting = tokio::task::spawn_blocking(move || {
        login.finish(&AtomicBool::new(false), Duration::from_secs(10))
    });
    // The browser follows the redirect to the app.
    let page = reqwest::get(&back).await.unwrap().text().await.unwrap();
    assert!(page.contains("close this tab"), "{page}");
    let token = waiting.await.unwrap().unwrap();

    // The account's first device: logging in through the browser sets up
    // its keys, as a password login does, and the conversations open.
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::start_with(Login {
        server: server.to_string(),
        username: String::new(),
        secret: Secret::Token(token),
        remember_as: None,
        key_store: Some(dir.path().join("kim.db")),
        keep_trying: false,
    });
    let connected = c.wait(|e| matches!(e, Event::Connected { .. })).await;
    assert!(matches!(&connected, Event::Connected { name, .. } if name == "Kim"));
    let Event::Lists { contacts, .. } = c
        .wait_up_to(LOGIN_WAIT, |e| matches!(e, Event::Lists { .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(contacts[0].name, "Echo");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_login_kept_on_this_device_gets_a_login_to_save() {
    use hermod_core::oauth::BrowserLogin;
    let server = start_server().await;
    let addr = server.to_string();
    let login = tokio::task::spawn_blocking(move || {
        BrowserLogin::start(&addr, "kim@example.org", "Test terminal")
    })
    .await
    .unwrap()
    .unwrap();
    let back = approve_in_browser(&server, &login.url, "Kim").await;
    let waiting = tokio::task::spawn_blocking(move || {
        login.finish(&AtomicBool::new(false), Duration::from_secs(10))
    });
    reqwest::get(&back).await.unwrap().text().await.unwrap();
    let token = waiting.await.unwrap().unwrap();

    // Asked to stay logged in: the browser's login is used up, and the
    // app is handed the login to save in its place.
    let dir = tempfile::tempdir().unwrap();
    let login = |token, remember: bool| Login {
        server: server.to_string(),
        username: String::new(),
        secret: Secret::Token(token),
        remember_as: remember.then(|| "Test computer".to_string()),
        key_store: Some(dir.path().join("kim.db")),
        keep_trying: false,
    };
    let mut c = Client::start_with(login(token.clone(), true));
    let Event::DeviceToken(saved) = c
        .wait_after_login(|e| matches!(e, Event::DeviceToken(_)))
        .await
    else {
        unreachable!()
    };
    c.wait(|e| matches!(e, Event::Connected { .. })).await;
    assert_ne!(saved.expose(), token.expose());
    drop(c);

    // Next time, the saved login gets in; the browser's does not.
    let mut again = Client::start_with(login(saved, false));
    again
        .wait_after_login(|e| matches!(e, Event::Connected { .. }))
        .await;
    drop(again);
    let mut used = Client::start_with(login(token, false));
    used.wait_after_login(|e| matches!(e, Event::LoginRefused(_)))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_login_link_for_a_phone_logs_it_in_once() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    kim.send(Command::Send(ClientMessage::LoginLink));
    let Event::LoginLink { link, seconds } =
        kim.wait(|e| matches!(e, Event::LoginLink { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(seconds, 600);
    let read = engine::parse_login_link(link.expose()).expect("a login link");
    assert_eq!(read.address, "Kim@example.org");
    // The WebSocket address this app is connected to.
    assert_eq!(read.server, format!("ws://{server}/ws"));

    // The phone logs in with it, as Kim.
    let dir = tempfile::tempdir().unwrap();
    let mut phone = Client::start_with(Login {
        server: read.server,
        username: String::new(),
        secret: Secret::Token(read.token),
        remember_as: None,
        key_store: Some(dir.path().join("phone.db")),
        keep_trying: false,
    });
    let connected = phone.wait(|e| matches!(e, Event::Connected { .. })).await;
    assert!(matches!(&connected, Event::Connected { name, .. } if name == "Kim"));
}

/// A server's Owner sets the highest voice quality. Every device in a
/// conversation there hears, once; a talk comes down to it whatever
/// the device and the channel chose; and a channel's staff choose
/// within it.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_talks_above_the_servers_highest_voice_quality() {
    let server = start_server_for_public_creation().await;
    let mut root = Client::logged_in(&server, "Rae").await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let moderate = |what| Command::Moderate {
        channel: "Den".into(),
        what,
    };
    let set = |quality| {
        Command::Send(ClientMessage::Admin(AdminRequest::SetSettings {
            change: hermod_proto::SettingsChange {
                voice_quality: Some(quality),
                ..Default::default()
            },
        }))
    };

    // As a server starts, any quality goes: the talk is Opus, which
    // the speakers of these tests write as a bare "start".
    kim.send(Command::TalkStart(den.clone()));
    sam.wait_say("Kim talking in Den").await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
    let started = |client: &Client| {
        let played = client.played();
        played.iter().rfind(|p| p.starts_with("start")).cloned()
    };
    assert_eq!(started(&sam).as_deref(), Some("start"));

    // The Owner allows ultra low and no more. Kim and Sam are in two
    // channels there, and hear it once.
    root.send(set(VoiceQuality::UltraLow));
    root.wait_say("Highest voice quality is now ultra low.")
        .await;
    for who in [&mut kim, &mut sam] {
        who.wait_say("The highest voice quality on example.org is now ultra low.")
            .await;
        who.wait_lists(|channels, _| {
            channels
                .iter()
                .all(|c| c.most_quality == Some(VoiceQuality::UltraLow))
        })
        .await;
    }
    // Kim's next talk is at ultra low, in either channel: its signed
    // note says Codec2.
    for (to, name) in [(&den, "Den"), (&lobby, "Lobby")] {
        kim.send(Command::TalkStart(to.clone()));
        sam.wait_say(&format!("Kim talking in {name}")).await;
        kim.send(Command::TalkStop);
        sam.wait_say("Kim done").await;
        assert_eq!(started(&sam).as_deref(), Some("start Codec2"));
    }
    // The channel's staff choose within the server's limit: a range
    // above it is refused, and the channel says what its server takes.
    kim.send(moderate(Moderate::Quality(Some(QualityRange {
        lowest: VoiceQuality::Low,
        highest: VoiceQuality::Standard,
    }))));
    kim.wait_say(
        "The highest voice quality on example.org is ultra low. Choose a highest quality for Den that is no higher.",
    )
    .await;
    kim.send(moderate(Moderate::Show));
    kim.wait_say("Its server takes voice up to ultra low quality.")
        .await;
    // The new limit was said once, not once a channel.
    let told = |said: &&String| said.contains("example.org is now ultra low");
    assert_eq!(kim.earlier().iter().filter(told).count(), 1);

    // High allows the old range. Only UHQ opens the entire range.
    root.send(set(VoiceQuality::High));
    kim.wait_say("The highest voice quality on example.org is now high.")
        .await;
    kim.wait_lists(|channels, _| {
        channels
            .iter()
            .all(|c| c.most_quality == Some(VoiceQuality::High))
    })
    .await;
    root.send(set(VoiceQuality::Uhq));
    kim.wait_say("The highest voice quality on example.org is now uhq.")
        .await;
    kim.wait_lists(|channels, _| channels.iter().all(|c| c.most_quality.is_none()))
        .await;
    kim.send(moderate(Moderate::Quality(Some(QualityRange {
        lowest: VoiceQuality::Low,
        highest: VoiceQuality::Standard,
    }))));
    sam.wait_say("Voice in Den is now sent at low to standard quality")
        .await;
}

/// Voice at standard quality goes in 10 ms packets unless the person
/// chose 20 ms ones. A server's Owner may allow only 20 ms: every
/// device in a conversation there hears, once, and its next talk is in
/// 20 ms packets whatever the person chose.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_sends_shorter_voice_packets_than_the_server_allows() {
    use hermod_core::audio::PacketLength;
    let server = start_server_for_public_creation().await;
    let mut root = Client::logged_in(&server, "Rae").await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let set = |length| {
        Command::Send(ClientMessage::Admin(AdminRequest::SetSettings {
            change: hermod_proto::SettingsChange {
                voice_packet_ms: Some(length),
                ..Default::default()
            },
        }))
    };
    let talk = async |kim: &mut Client, sam: &mut Client| {
        kim.send(Command::TalkStart(den.clone()));
        sam.wait_say("Kim talking in Den").await;
        release_after_grant(kim, &den).await;
        sam.wait_say("Kim done").await;
        kim.last_talk().unwrap()
    };
    // As a server and an app start: 10 ms.
    assert_eq!(
        talk(&mut kim, &mut sam).await,
        (VoiceQuality::Standard, PacketLength::Ms10)
    );

    root.send(set(PacketLength::Ms20));
    root.wait_say("Shortest voice packets are now 20 ms.").await;
    for who in [&mut kim, &mut sam] {
        who.wait_say("The shortest voice packets on example.org are now 20 ms.")
            .await;
    }
    assert_eq!(
        talk(&mut kim, &mut sam).await,
        (VoiceQuality::Standard, PacketLength::Ms20)
    );
    // Said once, not once a channel.
    let told = |said: &&String| said.contains("packets on example.org are now 20 ms");
    assert_eq!(kim.earlier().iter().filter(told).count(), 1);
    // A conversation opened now is held to it too.
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    release_after_grant(&mut kim, &lobby).await;
    sam.wait_say("Kim done").await;
    assert_eq!(kim.last_talk().unwrap().1, PacketLength::Ms20);

    root.send(set(PacketLength::Ms10));
    kim.wait_say("The shortest voice packets on example.org are now 10 ms.")
        .await;
    assert_eq!(talk(&mut kim, &mut sam).await.1, PacketLength::Ms10);
}

#[tokio::test(flavor = "multi_thread")]
async fn desktop_lock_keeps_the_same_echo_grant_until_the_stop_press() {
    use hermod_core::talk_latch::{Do, Latch, Mode};
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut key = Latch::default();
    let ms = Duration::from_millis;
    let t = std::time::Instant::now();
    let press =
        |key: &mut Latch, live, at| key.key_down(Mode::Hold, live, t + ms(at), false, Some(echo()));

    assert_eq!(press(&mut key, false, 0), Do::Start);
    kim.send(Command::TalkStart(echo()));
    assert_eq!(kim.wait(is_talking).await, talking(true, &echo()));
    assert!(key.accepts_turn(true));
    assert_eq!(
        key.up(
            Mode::Hold,
            true,
            t + ms(70),
            ms(200),
            std::time::Duration::ZERO
        ),
        Do::Wait
    );
    assert_eq!(press(&mut key, true, 150), Do::Lock);
    assert_eq!(
        key.up(
            Mode::Hold,
            true,
            t + ms(180),
            ms(200),
            std::time::Duration::ZERO
        ),
        Do::Nothing
    );
    assert_eq!(key.wait_over(), Do::Nothing);
    assert_eq!(press(&mut key, true, 900), Do::Stop);
    kim.send(Command::TalkStop);
    assert_eq!(kim.wait(is_talking).await, talking(false, &echo()));
    assert!(key.accepts_turn(false));
    kim.wait_say("Echo done").await;
    assert_eq!(kim.encoder_turns(), 1);
    assert_eq!(frames_played(&kim), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_granted_request_can_lock_across_a_late_first_grant() {
    use hermod_core::talk_latch::{Do, Latch, Mode};
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let mut key = Latch::default();
    let t = std::time::Instant::now();
    let ms = Duration::from_millis;
    hub.cross_next_press("Kim");
    assert_eq!(
        key.key_down(Mode::Hold, false, t, false, Some(lobby.clone())),
        Do::Start
    );
    kim.send(Command::TalkStart(lobby.clone()));
    hub_reaches("first request", || hub.held_press()).await;
    assert_eq!(
        key.up(
            Mode::Hold,
            false,
            t + ms(40),
            ms(200),
            std::time::Duration::ZERO
        ),
        Do::Stop
    );
    kim.send(Command::TalkStop);
    assert_eq!(
        key.key_down(Mode::Hold, false, t + ms(130), false, Some(lobby.clone())),
        Do::Start
    );
    kim.send(Command::TalkStart(lobby.clone()));
    assert_eq!(kim.wait(is_talking).await, talking(false, &lobby));
    assert!(!key.accepts_turn(false));
    assert!(!key.locked());
    assert_eq!(kim.wait(is_talking).await, talking(true, &lobby));
    assert!(key.accepts_turn(true));
    assert_eq!(
        key.up(
            Mode::Hold,
            true,
            t + ms(165),
            ms(200),
            std::time::Duration::ZERO
        ),
        Do::Wait
    );
    assert_eq!(
        key.key_down(Mode::Hold, true, t + ms(220), false, Some(lobby.clone())),
        Do::Lock
    );
    assert!(key.locked());
    hub_reaches("old grant returned", || hub.returned_crossed_grant()).await;
    assert_eq!(kim.encoder_turns(), 1);
    assert_eq!(key.wait_over(), Do::Nothing);
    sam.wait_say("Kim talking in Lobby").await;
    assert_eq!(
        key.key_down(Mode::Hold, true, t + ms(500), false, Some(lobby.clone())),
        Do::Stop
    );
    kim.send(Command::TalkStop);
    assert_eq!(kim.wait(is_talking).await, talking(false, &lobby));
    assert!(key.accepts_turn(false));
    assert!(!key.locked());
    sam.wait_say("Kim done").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_start_cannot_announce_a_held_grant() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let grant = hub.hold_grant_for("Kim");
    kim.send(Command::TalkStart(den.clone()));
    let grant = tokio::time::timeout(WAIT, grant).await.unwrap().unwrap();
    kim.send(Command::TalkStart(den.clone()));
    kim.send(Command::TalkStart(den.clone()));
    kim.send(Command::History(den.clone()));
    let waiting = std::cell::Cell::new(0);
    kim.wait(|e| {
        assert!(!is_talking(e), "announced a held grant");
        if matches!(e,Event::Say(s) if s=="Still waiting to talk.") {
            waiting.set(waiting.get() + 1);
        }
        matches!(e, Event::History { .. })
    })
    .await;
    assert_eq!(waiting.get(), 1);
    assert!(kim.last_talk().is_none());
    hub.tell("Kim", grant);
    assert_eq!(kim.wait(is_talking).await, talking(true, &den));
    kim.send(Command::TalkStop);
    assert_eq!(kim.wait(is_talking).await, talking(false, &den));
}

/// The grant travels to the speaker independently of the announcement
/// to listeners. Let a server limit change overtake the real grant.
#[tokio::test(flavor = "multi_thread")]
async fn a_packet_length_change_before_the_grant_uses_the_new_length() {
    use hermod_core::audio::PacketLength;
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let root = Client::logged_in(&server, "Rae").await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let grant = hub.hold_grant_for("Kim");
    kim.send(Command::TalkStart(den.clone()));
    let grant = tokio::time::timeout(WAIT, grant).await.unwrap().unwrap();
    sam.wait_say("Kim talking in Den").await;
    root.send(Command::Send(ClientMessage::Admin(
        AdminRequest::SetSettings {
            change: hermod_proto::SettingsChange {
                voice_packet_ms: Some(PacketLength::Ms20),
                ..Default::default()
            },
        },
    )));
    kim.wait_say("The shortest voice packets on example.org are now 20 ms.")
        .await;
    assert_eq!(kim.last_talk(), None);
    hub.tell("Kim", grant);
    assert_eq!(kim.wait(is_talking).await, talking(true, &den));
    assert_eq!(
        kim.last_talk(),
        Some((VoiceQuality::Standard, PacketLength::Ms20))
    );
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
    assert!(sam.played().iter().any(|p| p == "frame 3"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quality_change_before_the_grant_still_returns_the_floor() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let root = Client::logged_in(&server, "Rae").await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let grant = hub.hold_grant_for("Kim");
    kim.send(Command::TalkStart(den.clone()));
    let grant = tokio::time::timeout(WAIT, grant).await.unwrap().unwrap();
    sam.wait_say("Kim talking in Den").await;
    root.send(Command::Send(ClientMessage::Admin(
        AdminRequest::SetSettings {
            change: hermod_proto::SettingsChange {
                voice_quality: Some(VoiceQuality::UltraLow),
                ..Default::default()
            },
        },
    )));
    kim.wait_say("The highest voice quality on example.org is now ultra low.")
        .await;
    hub.tell("Kim", grant);
    assert_eq!(kim.wait(is_talking).await, talking(false, &den));
    kim.wait_say("Voice quality changed before you could talk.")
        .await;
    sam.wait_say("Kim done").await;
    assert_eq!(kim.last_talk(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn releasing_after_an_announcement_but_before_the_grant_sends_no_sound() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let grant = hub.hold_grant_for("Kim");
    kim.send(Command::TalkStart(den.clone()));
    sam.wait_say("Kim talking in Den").await;
    kim.send(Command::TalkStop);
    assert_eq!(kim.wait(is_talking).await, talking(false, &den));
    hub.tell(
        "Kim",
        tokio::time::timeout(WAIT, grant).await.unwrap().unwrap(),
    );
    sam.wait_say("Kim done").await;
    assert_eq!(kim.last_talk(), None);
    assert!(!sam.played().iter().any(|p| p.starts_with("frame ")));
}

/// The shortest voice packets are the server's, for all its rooms: once
/// a device is told of a change in one of them, its talks in every one
/// are held to it. Here the server ([`RogueHub`]) tells Kim's device in
/// one room only.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_voice_packets_holds_in_every_room_at_once() {
    use hermod_core::audio::PacketLength;
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut root = Client::logged_in(&server, "Rae").await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    hub.tells_limits_once_to("Kim");
    root.send(Command::Send(ClientMessage::Admin(
        AdminRequest::SetSettings {
            change: hermod_proto::SettingsChange {
                voice_packet_ms: Some(PacketLength::Ms20),
                ..Default::default()
            },
        },
    )));
    root.wait_say("Shortest voice packets are now 20 ms.").await;
    kim.wait_say("The shortest voice packets on example.org are now 20 ms.")
        .await;
    for (to, name) in [(&den, "Den"), (&lobby, "Lobby")] {
        kim.send(Command::TalkStart(to.clone()));
        sam.wait_say(&format!("Kim talking in {name}")).await;
        release_after_grant(&mut kim, to).await;
        sam.wait_say("Kim done").await;
        assert_eq!(kim.last_talk().unwrap().1, PacketLength::Ms20, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn admins_get_the_admin_state_and_status_is_echoed() {
    let server = start_server().await;
    let mut root = Client::start(&server, "Rae", PASSWORD);
    let connected = root.wait(|e| matches!(e, Event::Connected { .. })).await;
    assert!(matches!(
        connected,
        Event::Connected {
            role: Some(hermod_proto::ServerRole::Owner),
            ..
        }
    ));
    let admin = root.wait(|e| matches!(e, Event::Admin { .. })).await;
    let Event::Admin {
        accounts, settings, ..
    } = admin
    else {
        unreachable!()
    };
    assert_eq!(accounts.len(), 4);
    assert!(
        accounts
            .iter()
            .any(|a| a.name == "Rae" && a.role == Some(hermod_proto::ServerRole::Owner))
    );
    assert!(settings.talk_seconds > 0);

    // The owner sets the longest turn, and makes Kim an admin; Kim hears.
    let mut kim = Client::logged_in(&server, "Kim").await;
    root.send(Command::Send(ClientMessage::Admin(
        AdminRequest::SetSettings {
            change: hermod_proto::SettingsChange {
                talk_seconds: Some(20),
                name: Some("Hilltop".into()),
                ..Default::default()
            },
        },
    )));
    root.wait(|e| matches!(e, Event::Admin { settings, .. } if settings.talk_seconds == 20))
        .await;
    kim.wait(|e| matches!(e, Event::ServerName(Some(n)) if n == "Hilltop"))
        .await;
    root.send(Command::Send(ClientMessage::Admin(AdminRequest::SetRole {
        name: "Kim".into(),
        role: Some(hermod_proto::ServerRole::Admin),
    })));
    kim.wait_say("You are now a server Admin").await;
    kim.wait(|e| {
        matches!(
            e,
            Event::AdminChanged {
                role: Some(hermod_proto::ServerRole::Admin)
            }
        )
    })
    .await;
    // Kim is an admin, not an owner: the server is not theirs to change.
    kim.send(Command::Send(ClientMessage::Admin(
        AdminRequest::SetSettings {
            change: hermod_proto::SettingsChange {
                talk_seconds: Some(30),
                ..Default::default()
            },
        },
    )));
    kim.wait_say("Only server Owners can do that").await;

    let away = Status {
        availability: Availability::Away,
        message: "lunch".into(),
    };
    root.send(Command::SetStatus(away.clone()));
    assert_eq!(
        root.wait(|e| matches!(e, Event::OwnStatus(_))).await,
        Event::OwnStatus(away)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_warn_suspend_and_keep_an_account_out_of_public_channels() {
    use engine::AccountAct;
    let server = start_server().await;
    let mut root = Client::logged_in(&server, "Rae").await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    // Sam stays logged in on this device.
    let mut sam = Client::start_with(Login {
        server: server.to_string(),
        username: "Sam".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Test laptop".into()),
        key_store: None,
        keep_trying: false,
    });
    let Event::DeviceToken(token) = sam.wait(|e| matches!(e, Event::DeviceToken(_))).await else {
        unreachable!()
    };
    sam.wait_logged_in().await;
    share_channel(&mut root, &mut sam, "Lobby").await;
    let staff = |who: &str, act: AccountAct| Command::StaffAccount {
        who: who.into(),
        act,
    };
    const KEPT_OUT: &str = "An Admin of example.org keeps your account out of public channels.";

    // A warning is said once, as from the admins, and nothing else
    // changes.
    root.send(staff(
        "Sam",
        AccountAct::Warn {
            text: "Stop shouting in Lobby.".into(),
        },
    ));
    root.wait_say("Warned Sam.").await;
    sam.wait_say("Warning from example.org's Admins: Stop shouting in Lobby.")
        .await;
    sam.wait(
        |e| matches!(e, Event::AdminWarning { text, .. } if text == "Stop shouting in Lobby."),
    )
    .await;
    // Only the staff warn, and a report that is not there names nobody.
    kim.send(staff(
        "Sam",
        AccountAct::Warn {
            text: "From me.".into(),
        },
    ));
    kim.wait_say("Only server").await;
    root.send(staff("#3", AccountAct::Unsuspend));
    root.wait_say("There is no report 3 waiting.").await;

    // Kept out of public channels: the one open is closed, it stays in
    // the list, and a new one is not created.
    root.send(staff(
        "Sam",
        AccountAct::Restrict {
            reason: "Spam.".into(),
        },
    ));
    root.wait_say("Sam is kept out of public channels").await;
    sam.wait_say(KEPT_OUT).await;
    sam.send(Command::CreateChannel("Mine".into()));
    sam.wait_say(KEPT_OUT).await;
    assert!(
        matches!(&sam.lists, Some(Event::Lists { channels, .. })
            if channels.iter().any(|c| c.name == "Lobby") && channels.len() == 1),
        "{:?}",
        sam.lists
    );
    root.send(staff("Sam", AccountAct::Unrestrict));
    root.wait_say("Sam can open public channels again.").await;

    // Suspended: logged out at once, told until when and why, and the
    // saved login is not thrown away.
    root.send(staff(
        "Sam",
        AccountAct::Suspend {
            seconds: 3600,
            reason: "Spam in Lobby.".into(),
        },
    ));
    root.wait_say("Suspended Sam until").await;
    sam.wait(|e| *e == Event::LoginRefused(Refusal::Blocked))
        .await;
    let Event::Closed(reason) = sam.wait(|e| matches!(e, Event::Closed(_))).await else {
        unreachable!()
    };
    assert!(
        reason.starts_with("Your account on example.org is suspended until "),
        "{reason}"
    );
    assert!(
        reason.ends_with(". The Admins said: Spam in Lobby."),
        "{reason}"
    );
    let token_login = || Login {
        server: server.to_string(),
        username: String::new(),
        secret: Secret::Token(token.clone()),
        remember_as: None,
        key_store: None,
        keep_trying: false,
    };
    for login in [
        token_login(),
        Login {
            username: "sam@example.org".into(),
            secret: Secret::Password(PASSWORD.into()),
            ..token_login()
        },
    ] {
        let mut refused = Client::start_with(login);
        refused
            .wait(|e| *e == Event::LoginRefused(Refusal::Blocked))
            .await;
        let Event::Closed(reason) = refused.wait(|e| matches!(e, Event::Closed(_))).await else {
            unreachable!()
        };
        assert!(reason.contains("is suspended until "), "{reason}");
        assert!(
            reason.ends_with("The Admins said: Spam in Lobby."),
            "{reason}"
        );
    }

    // Ended early: the saved login works again, and so does the
    // channel.
    root.send(staff("Sam", AccountAct::Unsuspend));
    root.wait_say("Sam can log in again.").await;
    let mut back = Client::start_with(token_login());
    let connected = back.wait(|e| matches!(e, Event::Connected { .. })).await;
    assert!(matches!(&connected, Event::Connected { name, .. } if name == "Sam"));
}

// --- encryption, contacts and devices -------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn lifting_a_ban_before_the_removal_reuses_the_occupied_device() {
    let server = start_server_for_public_creation().await;
    let link = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&link.addr, "Kim").await;
    let mut sam = Client::logged_in(&link.addr, "Sam").await;
    let general = share_channel(&mut kim, &mut sam, "General").await;
    let change = |what| Command::Moderate {
        channel: "General".into(),
        what,
    };
    // The Owner can change the signed rules again while delivery
    // of the removal proposal is delayed. No one else can carry it.
    link.holds_commits_to("Kim");
    kim.send(change(Moderate::Ban("Sam".into())));
    sam.wait_say("You are not allowed in General: banned").await;
    sam.send(Command::AddChannel("General".into()));
    sam.wait_say("The server says you are not allowed in General")
        .await;
    hub_reaches("the signed ban", || {
        link.allows("sam@example.org") == Some(false)
    })
    .await;
    kim.send(change(Moderate::Unban("Sam".into())));
    kim.wait_say("Unbanned Sam from General").await;
    hub_reaches("the signed unban", || {
        link.allows("sam@example.org") == Some(true)
    })
    .await;
    sam.send(Command::AddChannel("General".into()));
    sam.wait(|e| *e == Event::Secured(general.clone())).await;
    assert!(link.commits_held() > 0);
    link.lets_commits_go();
    sam.send(Command::SendMessage {
        to: general,
        text: "back in".into(),
        reply_to: None,
    });
    kim.wait(|e| text_of(e).as_deref() == Some("back in")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_admins_take_over_set_limits_and_ban() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let general = share_channel(&mut kim, &mut sam, "General").await;
    let moderate = |what| Command::Moderate {
        channel: "General".into(),
        what,
    };

    // Kim made it, so Kim is its admin; Sam is not.
    sam.send(moderate(Moderate::Show));
    sam.wait_say("Owners: Kim").await;
    sam.send(moderate(Moderate::TalkLimit(5)));
    sam.wait_say("Only General's Owners, Admins and Moderators")
        .await;

    kim.send(moderate(Moderate::TalkLimit(5)));
    sam.wait_say("is now 5 seconds").await;

    // A rule notice and its matching authenticated revision travel
    // independently. Wait for the new sender to be able to send.
    async fn delivered(by: &mut Client, to: &mut Client, room: &Target, message: &str) {
        by.send(Command::SendMessage {
            to: room.clone(),
            text: message.into(),
            reply_to: None,
        });
        to.wait(|e| text_of(e).as_deref() == Some(message)).await;
    }
    delivered(&mut sam, &mut kim, &general, "time limit received").await;
    // An admin takes the floor.
    sam.send(Command::TalkStart(general.clone()));
    kim.wait_say("Sam talking in General").await;
    kim.send(Command::TalkStart(general.clone()));
    sam.wait_say("channel staff interrupted you").await;
    sam.wait_say("Kim talking in General").await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;

    // A quality rule: everyone sends at ultra low there, so the turn's
    // signed note says Codec2 and Sam's speakers decode it so.
    kim.send(moderate(Moderate::Quality(Some(QualityRange {
        lowest: VoiceQuality::UltraLow,
        highest: VoiceQuality::UltraLow,
    }))));
    sam.wait_say("Voice in General is now sent at ultra low quality only")
        .await;
    sam.send(moderate(Moderate::Show));
    sam.wait_say("Voice is sent at ultra low quality only")
        .await;
    delivered(&mut kim, &mut sam, &general, "low quality").await;
    kim.send(Command::TalkStart(general.clone()));
    sam.wait_say("Kim talking in General").await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
    assert!(
        sam.played().iter().any(|p| p == "start Codec2"),
        "{:?}",
        sam.played()
    );
    kim.send(moderate(Moderate::Quality(None)));
    sam.wait_say("Voice in General is now sent at any quality")
        .await;

    delivered(&mut kim, &mut sam, &general, "normal quality").await;
    // Bo hears the same turn that Solo must hide from Sam.
    let mut bo = Client::logged_in(&server, "Bo").await;
    bo.send(Command::AddChannel("General".into()));
    bo.wait(|e| *e == Event::Secured(general.clone())).await;
    for client in [&mut kim, &mut sam, &mut bo] {
        client
            .wait_lists(|channels, _| {
                channels
                    .iter()
                    .any(|ch| ch.name == "General" && ch.online == 2)
            })
            .await;
    }
    sam.send(Command::Solo(Some(echo())));
    sam.wait_say("Solo: only Echo").await;
    let before = frames_played(&sam);
    kim.send(Command::TalkStart(general.clone()));
    kim.wait(|e| *e == talking(true, &general)).await;
    bo.wait_say("Kim talking in General").await;
    wait_frames_past(&bo, 0).await;
    kim.send(Command::TalkStop);
    kim.wait(|e| *e == talking(false, &general)).await;
    bo.wait_say("Kim done").await;
    // Keep Solo on until a later event on Sam's own room stream.
    kim.send(Command::SendMessage {
        to: general.clone(),
        text: "turn finished".into(),
        reply_to: None,
    });
    sam.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.contains("Kim talking")),
            "heard while solo on Echo"
        );
        text_of(e).as_deref() == Some("turn finished")
    })
    .await;
    assert_eq!(frames_played(&sam), before);
    sam.send(Command::Solo(None));
    sam.wait_say("Solo off").await;

    // A ban puts Sam out and keeps him out.
    kim.send(moderate(Moderate::Ban("Sam".into())));
    // The signed rules say so too, so it comes off his channels.
    sam.wait_say("You are not allowed in General: banned").await;
    kim.send(moderate(Moderate::Show));
    kim.wait_say("Banned: Sam").await;
    // The server keeps him out: adding it again does not let him in. This
    // time the device has no signed rules saying so, only the server's
    // word, so nothing of it is taken away.
    sam.send(Command::AddChannel("General".into()));
    sam.wait_say("The server says you are not allowed in General, but the rules its staff signed do not say so")
        .await;
    // Let in again, Sam adds it again, and the device asks the server
    // again rather than keep it shut for the session.
    kim.send(moderate(Moderate::Unban("Sam".into())));
    kim.wait_say("Unbanned Sam from General").await;
    let mut tries = 0;
    loop {
        sam.send(Command::AddChannel("General".into()));
        let got = sam
            .wait(|e| {
                *e == Event::Secured(general.clone())
                    || matches!(e, Event::Say(t) if t.contains("not allowed in General"))
            })
            .await;
        if got == Event::Secured(general.clone()) {
            break;
        }
        // The server may hear of the change after Sam's device asks.
        tries += 1;
        assert!(tries < 20, "Sam is still kept out");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// A report about someone in a channel goes to the channel's staff
/// too, if its reporter chooses that: the words, sealed to each of
/// them, unsigned, and without the reporter's name unless given.
#[tokio::test(flavor = "multi_thread")]
async fn a_report_about_someone_in_a_channel_also_goes_to_its_staff() {
    use hermod_core::engine::{
        CHANNEL_REPORT_CAUTION, ChannelReportAct, ChannelReportShown, ReportPick, ReportRequest,
        ReportWho,
    };
    use hermod_core::history::ItemKind;
    use hermod_proto::moderation::Level;
    let server = start_server_for_public_creation().await;
    let dir = tempfile::tempdir().unwrap();
    let root_store = dir.path().join("root.db");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut root = Client::with_keys(&server, "Rae", &root_store).await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    for other in [&mut root, &mut bo] {
        other.send(Command::AddChannel("lobby".into()));
        other.wait(|e| *e == Event::Secured(lobby.clone())).await;
    }
    for client in [&mut kim, &mut sam, &mut root, &mut bo] {
        client.wait_online("Lobby", 3).await;
    }
    let moderate = |what| Command::Moderate {
        channel: "Lobby".into(),
        what,
    };
    let reports = |act| Command::ChannelReports {
        channel: "Lobby".into(),
        act,
    };
    async fn listed(client: &mut Client, count: usize) -> Vec<ChannelReportShown> {
        client.send(Command::ChannelReports {
            channel: "Lobby".into(),
            act: ChannelReportAct::List,
        });
        let Event::ChannelReports { reports, .. } = client
            .wait(|e| matches!(e, Event::ChannelReports { reports, .. } if reports.len() == count))
            .await
        else {
            unreachable!()
        };
        reports
    }
    // Kim made the channel and owns it. Bo and Rae are moderators.
    for name in ["Bo", "Rae"] {
        make_staff(&mut kim, "Lobby", name, Level::Moderator).await;
    }
    bo.wait_say("You are now a Moderator of Lobby").await;
    root.wait_say("You are now a Moderator of Lobby").await;
    sam.send(moderate(Moderate::Show));
    sam.wait_say("Moderators: Bo, Rae").await;

    // Bo writes something, and Sam reports it from the history.
    bo.send(Command::SendMessage {
        to: lobby.clone(),
        text: "get lost".into(),
        reply_to: None,
    });
    sam.wait(|e| matches!(e, Event::Item { live: true, item, .. } if !item.own))
        .await;
    sam.send(Command::History(lobby.clone()));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let item = items
        .iter()
        .find(|i| matches!(&i.kind, ItemKind::Text { text } if text == "get lost"))
        .expect("what Bo wrote is in the history")
        .id;
    let request = |named: bool| ReportRequest {
        items: vec![ReportPick { item, audio: true }],
        note: "Every day.".into(),
        channel_staff: true,
        channel_staff_named: named,
        ..ReportRequest::about(ReportWho::Person("Bo".into()), Some(lobby.clone()))
    };
    // He reads where it goes before he sends it: to the staff but
    // himself and Bo, whom it is about.
    sam.send(Command::ReportReview(request(false)));
    let Event::ReportReview { text, .. } =
        sam.wait(|e| matches!(e, Event::ReportReview { .. })).await
    else {
        unreachable!()
    };
    assert!(text.contains("Staff can't read or hear your conversations. If someone reports a message, staff see what that person chose to send them."));
    assert!(text.contains("180 days") && text.contains("90 days"));
    assert!(text.contains("Channel staff keep their copies on their own devices."));
    // Each of them is named, so that he sees whom the channel's staff
    // list sends it to.
    let last = text.lines().last().unwrap_or_default();
    assert!(
        last.starts_with("Also to Lobby's Admins, ")
            && last.ends_with(", without your name: the words, and no recordings.")
            && last.contains("Kim@example.org")
            && last.contains("Rae@example.org")
            && !last.contains("Bo@")
            && !last.contains("Sam@"),
        "{text}"
    );

    // Rae is away when it is sent, and is taken off the staff before
    // coming back.
    quit(root).await;
    sam.send(Command::Report(request(false)));
    sam.wait_say("Report sent to").await;
    kim.wait_say("A report about Bo in Lobby.").await;
    let kept = listed(&mut kim, 1).await;
    let text = &kept[0].text;
    assert!(text.contains(": get lost"), "{text}");
    assert!(
        text.contains("From: someone who did not give their name"),
        "{text}"
    );
    assert!(
        text.to_lowercase().contains("about: bo@example.org"),
        "{text}"
    );
    assert!(text.contains("Their note: Every day."), "{text}");
    assert!(text.ends_with(CHANNEL_REPORT_CAUTION), "{text}");
    // Nothing in it names Sam.
    assert!(!text.to_lowercase().contains("sam"), "{text}");
    assert!(
        !kept[0].line.to_lowercase().contains("sam"),
        "{}",
        kept[0].line
    );
    // Reading it says the same, line by line.
    kim.send(reports(ChannelReportAct::Show(kept[0].number)));
    kim.wait_say("Their note: Every day.").await;

    // Bo is on the staff and is the one reported: no copy went to Bo.
    assert!(listed(&mut bo, 0).await.is_empty());
    // Sam is not on the staff, and reads none.
    sam.send(reports(ChannelReportAct::List));
    sam.wait_say("Only Lobby's Admins read the reports sent to them.")
        .await;

    // A copy waits for Rae, who is a moderator no longer by the time
    // it is read: it is not kept, and Rae is told nothing.
    kim.send(moderate(Moderate::Staff("Rae".into(), None)));
    kim.wait_say("Rae is no longer on the staff of Lobby.")
        .await;
    loop {
        sam.send(moderate(Moderate::Show));
        let Event::Say(staff) = sam
            .wait(|e| matches!(e, Event::Say(said) if said.contains("Owners: ")))
            .await
        else {
            unreachable!()
        };
        if !staff.contains("Rae") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let mut root = Client::with_keys(&server, "Rae", &root_store).await;
    root.wait(|e| *e == Event::Secured(lobby.clone())).await;
    root.send(reports(ChannelReportAct::List));
    root.wait_say("Only Lobby's Admins read the reports sent to them.")
        .await;
    assert!(
        !root
            .earlier()
            .iter()
            .any(|said| said.contains("A report about")),
        "{:?}",
        root.earlier()
    );

    // His server takes one report a day from an account this new, and
    // refuses his second. No copy of a report that his server did not
    // take goes to the channel's staff.
    review_and_send(&mut sam, request(true)).await;
    sam.wait_say("You have sent many reports recently.").await;
    // With the reporter's name, if the reporter chooses that. Rae,
    // who is a member still, sends one. It is a second report to the
    // staff, and it says who claims to have sent it.
    root.send(Command::History(lobby.clone()));
    let Event::History { items, .. } = root.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let roots = items
        .iter()
        .find(|i| matches!(&i.kind, ItemKind::Text { text } if text == "get lost"))
        .expect("what Bo wrote is in Rae's history")
        .id;
    review_and_send(
        &mut root,
        ReportRequest {
            items: vec![ReportPick {
                item: roots,
                audio: true,
            }],
            ..request(true)
        },
    )
    .await;
    root.wait_say("Report sent to").await;
    kim.wait(|e| matches!(e, Event::ChannelReportArrived { channel } if channel == "Lobby"))
        .await;
    let kept = listed(&mut kim, 2).await;
    assert!(
        kept[1]
            .text
            .to_lowercase()
            .contains("from: someone who gives the address rae@example.org"),
        "{}",
        kept[1].text
    );
    assert!(
        !kept.iter().any(|k| k.text.to_lowercase().contains("sam@")),
        "{kept:?}"
    );
    // Kim deletes the first from this device.
    kim.send(reports(ChannelReportAct::Delete(kept[0].number)));
    kim.wait_say(&format!(
        "Deleted report {} from this device.",
        kept[0].number
    ))
    .await;
    let left = listed(&mut kim, 1).await;
    assert_eq!(left[0].number, kept[1].number);

    // The channel stops taking reports: its members' lists say so, and
    // a report to its staff is not made.
    kim.send(moderate(Moderate::Reports(false)));
    sam.wait_lists(|channels, _| channels.iter().any(|c| c.name == "Lobby" && c.no_reports))
        .await;
    sam.send(Command::ReportReview(request(false)));
    sam.wait_say("Lobby does not take reports to its Admins.")
        .await;
    sam.send(moderate(Moderate::Show));
    sam.wait_say("Takes no reports to its Admins.").await;
    // Sending it anyway sends nothing to them.
    sam.send(Command::Report(request(false)));
    sam.wait_say("Lobby does not take reports to its Admins. Send the report without that.")
        .await;
    kim.send(moderate(Moderate::Reports(true)));
    sam.wait_lists(|channels, _| channels.iter().any(|c| c.name == "Lobby" && !c.no_reports))
        .await;
}

/// A report goes only as it was read, and also when the connection was
/// lost and made again in between. Before, a report that was not read
/// went at once, and one read before the connection was lost was made
/// again from what the device held by then, and went unread.
#[tokio::test(flavor = "multi_thread")]
async fn a_report_goes_only_as_it_was_read_also_after_a_reconnect() {
    use hermod_core::engine::{ReportRequest, ReportWho};
    let mut server = start_server_with("example.org", false, false).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let request = ReportRequest {
        note: "spam".into(),
        ..ReportRequest::about(
            ReportWho::Person("Kim".into()),
            Some(Target::Contact("Kim".into())),
        )
    };
    // Not read yet: it is shown, and nothing is sent.
    sam.send(Command::Report(request.clone()));
    sam.wait(|e| matches!(e, Event::ReportReview { .. })).await;
    // The connection is lost and made again while Sam reads it. Send
    // sends what Sam read.
    server.kill();
    sam.wait(|e| *e == Event::Reconnecting).await;
    server.start_again().await;
    sam.wait_up_to(Duration::from_secs(30), is_resumed).await;
    sam.send(Command::Report(request));
    sam.wait_say("Report sent to").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_report_retention_requires_another_review_before_sending() {
    use hermod_core::engine::{ReportRequest, ReportWho};
    use std::io::Write;
    let mut server = start_server_with("example.org", false, false).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let directory = tempfile::tempdir().unwrap();
    let mut sam = Client::with_keys(&server, "Sam", &directory.path().join("sam.db")).await;
    befriend(&mut kim, &mut sam).await;
    let request = ReportRequest {
        note: "spam".into(),
        ..ReportRequest::about(
            ReportWho::Person("Kim".into()),
            Some(Target::Contact("Kim".into())),
        )
    };
    sam.send(Command::ReportReview(request.clone()));
    let Event::ReportReview { text: first, .. } = sam
        .wait(|e| matches!(e,Event::ReportReview{text,..} if text.contains("180 days")))
        .await
    else {
        unreachable!()
    };
    server.kill();
    sam.wait(|e| *e == Event::Reconnecting).await;
    writeln!(
        std::fs::OpenOptions::new()
            .append(true)
            .open(&server.config)
            .unwrap(),
        "\n[reports]\nopen_days = 13\nkeep_days = 0"
    )
    .unwrap();
    server.start_again().await;
    sam.wait(is_resumed).await;
    sam.send(Command::Report(request.clone()));
    let Event::ReportReview{text:second,..}=sam.wait(|e|{
        assert!(!matches!(e,Event::Say(t) if t.contains("Report sent to")));
        matches!(e,Event::ReportReview{text,..} if text.contains("13 days")&&text.contains("when staff resolve the report"))
    }).await else{unreachable!()};
    let other_lines = |s: &str| {
        s.lines()
            .filter(|l| !l.starts_with("Your server automatically closes"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(other_lines(&first), other_lines(&second));
    assert!(!second.contains("180 days"));
    // The original dialog can be gone by the time a changed policy
    // reaches it. Report drafts must still offer the same selections.
    use hermod_core::engine::ReportDraftAct;
    sam.send(Command::ReportDrafts(ReportDraftAct::List));
    let Event::ReportDrafts { drafts, .. } = sam
        .wait(|e| matches!(e, Event::ReportDrafts { asked: true, .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].request, request);
    sam.send(Command::Report(request));
    sam.wait_say("Report sent to").await;
    sam.send(Command::ReportDrafts(ReportDraftAct::List));
    sam.wait(|e| matches!(e,Event::ReportDrafts{drafts,asked:true} if drafts.is_empty()))
        .await;
}

/// A channel name that starts with "-", or one of the reserved names in
/// any case and spelling, is refused with a clear message, before
/// anything goes to the server.
#[tokio::test(flavor = "multi_thread")]
async fn a_reserved_or_dashed_channel_name_is_refused() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    kim.send(Command::CreateChannel("-all".into()));
    kim.wait_say("Invalid channel name: name cannot start with -.")
        .await;
    for name in ["Admin", "SUPPORT", "R00T"] {
        kim.send(Command::CreatePrivateChannel(name.into()));
        kim.wait_say(&format!(
            "The name {name} is reserved. Choose another name."
        ))
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn invite_only_channels_and_their_sealed_welcome() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;

    kim.send(Command::CreatePrivateChannel("Book club".into()));
    kim.wait_say("Created the private channel Book club").await;
    let club = Target::Channel("Book club".into());
    kim.wait(|e| *e == Event::Secured(club.clone())).await;
    kim.wait(|e| matches!(e, Event::Lists { channels, .. } if channels.iter().any(|c| c.name == "Book club" && c.private && c.level == Some(hermod_proto::moderation::Level::Owner))))
        .await;
    kim.send(Command::Moderate {
        channel: "Book club".into(),
        what: Moderate::Welcome("One chapter a week, no spoilers.".into()),
    });
    kim.wait_say("People joining Book club are now told").await;

    // Nobody finds it by its name.
    sam.send(Command::AddChannel("Book club".into()));
    sam.wait_say("There is no channel called Book club").await;

    // Invited, Sam joins and reads the welcome Kim's device sealed again
    // for the group with Sam in it.
    kim.send(Command::InviteToChannel {
        channel: "Book club".into(),
        who: "Sam".into(),
    });
    kim.wait_say("Invited Sam to Book club").await;
    // It waits for Sam to choose.
    sam.wait_say("Kim invites you to Book club. A private channel made by kim@example.org. It is not one of example.org's own channels.")
        .await;
    accept_invitation(&mut sam, "Book club").await;
    sam.wait_say("Joined the private channel Book club").await;
    sam.wait(|e| *e == Event::Secured(club.clone())).await;
    sam.wait_say("Welcome to Book club: One chapter a week, no spoilers.")
        .await;
    sam.send(Command::Moderate {
        channel: "Book club".into(),
        what: Moderate::Show,
    });
    sam.wait_say("Welcome message: One chapter a week").await;

    // A member talks there like in any channel.
    sam.send(Command::TalkStart(club.clone()));
    kim.wait_say("Sam talking in Book club").await;
    sam.send(Command::TalkStop);
    kim.wait_say("Sam done").await;

    // A changed welcome reaches the members.
    kim.send(Command::Moderate {
        channel: "Book club".into(),
        what: Moderate::Welcome("Two chapters this week.".into()),
    });
    sam.wait_say("New welcome message in Book club: Two chapters this week.")
        .await;

    // The editor needs the verified text by itself, without parsing
    // the staff summary or exposing an edit to an ordinary member.
    for (client, expected) in [
        (&mut kim, Some("Two chapters this week.")),
        (&mut sam, None),
    ] {
        client.send(Command::ChannelStaff("Book club".into()));
        client
            .wait(|e| {
                matches!(e, Event::ChannelStaff{channel,welcome,..}
            if channel=="Book club" && welcome.as_deref()==expected)
            })
            .await;
    }
    kim.send(Command::Moderate {
        channel: "Book club".into(),
        what: Moderate::Welcome(String::new()),
    });
    kim.wait_say("Book club has no welcome message now.").await;
    kim.send(Command::ChannelStaff("Book club".into()));
    kim.wait(|e|matches!(e,Event::ChannelStaff{channel,welcome:Some(text),..} if channel=="Book club" && text.is_empty())).await;
}

/// A welcome message set right after another rule waits on the device
/// behind it, and goes to the server only once the rules pin it: the
/// server keeps no message its rules do not.
#[tokio::test(flavor = "multi_thread")]
async fn a_welcome_set_right_after_another_rule_reaches_the_members() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let held = hub.hold_next("Kim", |e| {
        matches!(e, hermod_proto::RoomEvent::Welcome { .. })
    });
    let rule = |what| Command::Moderate {
        channel: "Lobby".into(),
        what,
    };
    kim.send(rule(Moderate::TalkLimit(7)));
    kim.send(rule(Moderate::Welcome("Be kind.".into())));
    let accepted = tokio::time::timeout(WAIT, held).await.unwrap().unwrap();
    let too_soon =
        |e: &Event| matches!(e,Event::Say(t) if t.contains("People joining Lobby are now told"));
    kim.wait(|e| {
        assert!(!too_soon(e));
        matches!(e,Event::Say(t) if t.contains("Talk time limit in Lobby is now 7 seconds."))
    })
    .await;
    sam.wait_say("Talk time limit in Lobby is now 7 seconds.")
        .await;
    sam.wait_say("Welcome to Lobby: Be kind.").await;
    kim.send(Command::History(lobby));
    kim.wait(|e| {
        assert!(!too_soon(e));
        matches!(e, Event::History { .. })
    })
    .await;
    hub.tell("Kim", accepted);
    kim.wait_say("People joining Lobby are now told: Be kind.")
        .await;
    // Her own app shows the message too, and never said the server
    // refused it.
    kim.send(rule(Moderate::Show));
    kim.wait_say("Welcome message: Be kind.").await;
    let refused: Vec<&String> = kim
        .earlier()
        .iter()
        .filter(|e| e.contains("no welcome message"))
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disconnect_during_new_channel_setup_identifies_the_unsent_work() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::with_keys(&hub.addr, "Kim", &dir.path().join("kim.db")).await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let held = hub.hold_next("Kim", |e| {
        matches!(e, hermod_proto::RoomEvent::PrivateChannel { .. })
    });
    kim.send(Command::NewChannel(engine::NewChannel {
        name: "Garden".into(),
        invite_only: true,
        open: false,
        anyway: false,
        rules: vec![Moderate::Welcome("Bring gloves.".into())],
        invite: vec!["Sam".into()],
    }));
    tokio::time::timeout(WAIT, held).await.unwrap().unwrap();
    hub.ends_links_of("Kim");
    let explained = std::cell::Cell::new(false);
    kim.wait(|e| {
        if let Event::Say(line) = e {
            assert!(!line.contains("Invited Sam to Garden"));
            if line.contains("Setup of Garden stopped")
                && line.contains("welcome message")
                && line.contains("invitations")
            {
                explained.set(true);
            }
        }
        is_resumed(e)
    })
    .await;
    assert!(explained.get(), "channel setup vanished on reconnect");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_channel_starts_with_its_rules_and_invitations() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;

    kim.send(Command::NewChannel(engine::NewChannel {
        open: false,
        anyway: false,
        name: "Garden".into(),
        invite_only: true,
        rules: vec![
            Moderate::TalkLimit(30),
            Moderate::Welcome("Bring gloves.".into()),
        ],
        invite: vec!["Sam".into()],
    }));
    kim.wait_say("Created the private channel Garden").await;
    kim.wait_say("Talk time limit in Garden: 30 seconds").await;
    kim.wait_say("Invited Sam to Garden").await;

    sam.wait_say("Kim invites you to Garden. A private channel made by kim@example.org.")
        .await;
    accept_invitation(&mut sam, "Garden").await;
    sam.wait_say("Welcome to Garden: Bring gloves.").await;
    sam.send(Command::Moderate {
        channel: "Garden".into(),
        what: Moderate::Show,
    });
    sam.wait_say("Talk time limit: 30 seconds").await;
}

/// Joins the waiting invitation to `channel`.
async fn accept_invitation(client: &mut Client, channel: &str) {
    let event = client
        .wait(|e| matches!(e, Event::Invitations { waiting, .. } if waiting.iter().any(|i| i.channel == channel)))
        .await;
    let Event::Invitations { waiting, .. } = event else {
        unreachable!()
    };
    let id = waiting
        .iter()
        .find(|i| i.channel == channel)
        .unwrap()
        .id
        .clone();
    client.send(Command::AcceptInvitation(id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ban_moves_an_invite_only_channel_to_a_new_key() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    // Sam and Bo come in by a link.
    kim.send(Command::ChannelLink("Den".into()));
    let Event::ChannelLink { link, private, .. } =
        kim.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    assert!(private);
    for client in [&mut sam, &mut bo] {
        client.send(Command::JoinLink(link.clone()));
        client.wait(|e| *e == Event::Secured(den.clone())).await;
    }
    // Kim's device bans a member it knows: once it sees both there.
    kim.wait_online("Den", 2).await;

    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Ban("Bo".into()),
    });
    bo.wait_say("You are not allowed in Den").await;
    sam.wait_say("Den changed its key").await;
    kim.wait_say("Den changed its key").await;
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    // The two left talk in the new room.
    sam.send(Command::TalkStart(den.clone()));
    kim.wait_say("Sam talking in Den").await;
    sam.send(Command::TalkStop);
    kim.wait_say("Sam done").await;

    // The old link leads nowhere: Bo was not in the group the new key was
    // sealed for. Nor would a new account be. Having forgotten the channel
    // when banned, Bo has no admin key to check the move with, and hears
    // it is the server's word.
    bo.send(Command::JoinLink(link));
    bo.wait_say("The server says Den changed its key").await;
}

/// The drafts an app is next given. Logging in gives them, so the
/// wait is as long as a login can take.
async fn drafts_of(client: &mut Client) -> Vec<hermod_core::engine::ReportDraftShown> {
    match client
        .wait_up_to(Duration::from_secs(60), |e| {
            matches!(e, Event::ReportDrafts { .. })
        })
        .await
    {
        Event::ReportDrafts { drafts, .. } => drafts,
        _ => unreachable!(),
    }
}

/// A report goes as its sender read it in review. What the device
/// holds by the time it is sent does not change it: here the person
/// reported deletes what they wrote in between.
#[tokio::test(flavor = "multi_thread")]
async fn a_report_goes_as_it_was_read_in_review() {
    use hermod_core::engine::{ReportPick, ReportRequest, ReportWho};
    use hermod_core::history::ItemKind;
    use hermod_proto::report::ReportedKind;
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut root = Client::start(&server, "Rae", PASSWORD);
    root.wait(|e| matches!(e, Event::Admin { .. })).await;
    befriend(&mut kim, &mut sam).await;
    let (to_sam, to_kim) = (Target::Contact("Sam".into()), Target::Contact("Kim".into()));
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "get lost".into(),
        reply_to: None,
    });
    // Sam can get it before Kim's device hears its number, which
    // deleting it for everyone needs.
    kim.wait(|e| {
        matches!(e, Event::Item { conversation, item, .. }
        if *conversation == to_sam && item.own && item.seq > 0
        && text_of(e).as_deref() == Some("get lost"))
    })
    .await;
    sam.wait(|e| matches!(e, Event::Item { live: true, item, .. } if !item.own))
        .await;
    sam.send(Command::History(to_kim.clone()));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let item = items
        .iter()
        .find(|i| matches!(&i.kind, ItemKind::Text { text } if text == "get lost"))
        .expect("what Kim wrote is in the history")
        .id;
    let request = ReportRequest {
        items: vec![ReportPick { item, audio: true }],
        ..ReportRequest::about(ReportWho::Person("Kim".into()), Some(to_kim.clone()))
    };
    sam.send(Command::ReportReview(request.clone()));
    let Event::ReportReview { text, .. } =
        sam.wait(|e| matches!(e, Event::ReportReview { .. })).await
    else {
        unreachable!()
    };
    assert!(text.contains(": get lost"), "{text}");

    // Kim deletes it for everyone, and it is gone from Sam's device.
    kim.send(Command::History(to_sam.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let mine = items
        .iter()
        .find(|i| i.own && i.seq > 0 && i.line().ends_with("get lost"))
        .expect("Kim's own, numbered by the server");
    kim.send(Command::DeleteItem {
        conversation: to_sam,
        id: mine.id,
        everywhere: true,
    });
    sam.wait(|e| matches!(e, Event::ItemRemoved { conversation, .. } if *conversation == to_kim))
        .await;

    // The report Sam read goes, with what Kim wrote in it.
    sam.send(Command::Report(request.clone()));
    sam.wait_say("Report sent to").await;
    let Event::Admin { reports, .. } = root
        .wait(|e| matches!(e, Event::Admin { reports, .. } if reports.len() == 1))
        .await
    else {
        unreachable!()
    };
    root.send(Command::StaffReport {
        number: 1,
        act: engine::ReportAct::Show,
    });
    let Event::CaseDetail { detail, .. } = root
        .wait(|e| matches!(e, Event::CaseDetail { number: 1, .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(reports[0], detail.summary);
    assert!(
        matches!(
            detail.items.as_slice(),
            [item] if matches!(&item.kind, ReportedKind::Text { text } if text == "get lost")
        ),
        "{:?}",
        detail.items
    );
    // A report that was not read in review is made from what the
    // device holds and shown, not sent, and the item is no longer
    // there.
    sam.send(Command::Report(request));
    sam.wait_say("An item you chose is no longer in this device's history.")
        .await;
}

/// Leave the login events for the test, including the draft list.
fn report_login(server: &str, store: &Path) -> Client {
    Client::start_with(Login {
        server: server.into(),
        username: "Sam".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store.to_path_buf()),
        keep_trying: false,
    })
}

/// Blocking is a second request. Wait for the server's list as well
/// as both announcements before quitting.
async fn wait_for_report_and_block(sam: &mut Client) {
    sam.wait_all(&[
        &|e| matches!(e, Event::Say(said) if said.starts_with("Report sent to example.org")),
        &|e| matches!(e, Event::Say(said) if said.starts_with("Blocked kim@example.org.")),
        &|e| matches!(e, Event::Blocked { people, .. } if people == &["kim@example.org".to_string()]),
    ])
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_acknowledged_before_quit_leaves_no_draft_and_keeps_the_block() {
    use hermod_core::engine::{ReportRequest, ReportWho};
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let _kim = Client::logged_in(&server, "Kim").await;
    let mut sam = report_login(&server, &store);
    assert!(drafts_of(&mut sam).await.is_empty());
    let report = ReportRequest {
        block: true,
        note: "a private note".into(),
        ..ReportRequest::about(ReportWho::Person("Kim".into()), None)
    };
    review_and_send(&mut sam, report).await;
    wait_for_report_and_block(&mut sam).await;
    quit(sam).await;

    // Login announces unanswered reports before publishing the drafts.
    let mut sam = report_login(&server, &store);
    sam.wait_all(&[
        &|e| matches!(e, Event::ReportDrafts { drafts, asked: false } if drafts.is_empty()),
        &|e| matches!(e, Event::Blocked { people, .. } if people == &["kim@example.org".to_string()]),
    ])
    .await;
    assert!(!sam.earlier().iter().any(|e| e.contains("was not sent")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_that_is_not_sent_is_kept_as_a_draft() {
    use hermod_core::engine::{ReportDraftAct, ReportRequest, ReportWho};
    const KEPT: &str = "It is kept as a draft; Report again to send it.";
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let _kim = Client::logged_in(&server, "Kim").await;
    let _bo = Client::logged_in(&server, "Bo").await;
    let about = |who: &str, note: &str| ReportRequest {
        note: note.into(),
        ..ReportRequest::about(ReportWho::Person(who.into()), None)
    };
    let login = || report_login(&server, &store);

    // Sam quits before the answer reaches the app. The draft is kept
    // and announced the next time Sam logs in.
    let hub = RogueHub::before(&server).await;
    let mut sam = report_login(&hub.addr, &store);
    assert!(drafts_of(&mut sam).await.is_empty());
    // He chose to block Kim with it. Nobody is blocked for a report
    // that the server has not said it has.
    let first = ReportRequest {
        block: true,
        ..about("Kim", "a private note")
    };
    let answer = hub.hold_report_sent_for("Sam");
    review_and_send(&mut sam, first.clone()).await;
    // The real server has stored the report. Keep its answer off Sam's
    // connection until the device has closed, even on a fast server.
    let held = tokio::time::timeout(WAIT, answer).await.unwrap().unwrap();
    quit(sam).await;
    let hermod_proto::ServerMessage::ReportSent { id, .. } = held else {
        unreachable!()
    };
    let mut sam = login();
    // Someone who is no contact goes by the name in their address.
    let unanswered = format!(
        "The report about kim was not sent: The connection to your server closed before it answered. {KEPT}"
    );
    sam.wait_up_to(
        Duration::from_secs(60),
        |e| matches!(e, Event::Say(said) if *said == unanswered),
    )
    .await;
    let drafts = drafts_of(&mut sam).await;
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].request, first);
    assert!(
        drafts[0].line.starts_with(&format!("Draft {}, ", drafts[0].number))
            && drafts[0].line.ends_with(
                ": About kim. No items, with a note. Not sent: The connection to your server closed before it answered."
            ),
        "{}",
        drafts[0].line
    );
    assert!(!drafts[0].line.contains("private"));
    // Asked for, the list says so.
    sam.send(Command::ReportDrafts(ReportDraftAct::List));
    sam.wait(|e| matches!(e, Event::ReportDrafts { drafts, asked: true } if drafts.len() == 1))
        .await;
    // Read again and sent as it was, it goes under the id it had: the
    // server, which did get it, keeps one report.
    sam.send(Command::ReportDrafts(ReportDraftAct::Review(
        drafts[0].number,
    )));
    let Event::ReportReview { request, text } =
        sam.wait(|e| matches!(e, Event::ReportReview { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(request, first);
    assert!(text.contains("Your note: a private note"), "{text}");
    assert!(
        !sam.earlier().iter().any(|e| e.contains("Blocked kim")),
        "{:?}",
        sam.earlier()
    );
    sam.send(Command::Report(request));
    // Kim is blocked once the server says that it has the report.
    wait_for_report_and_block(&mut sam).await;
    sam.send(Command::ReportDrafts(ReportDraftAct::List));
    sam.wait(|e| matches!(e, Event::ReportDrafts { drafts, asked: true } if drafts.is_empty()))
        .await;
    sam.send(Command::SentReports);
    let Event::SentReports { reports, .. } =
        sam.wait(|e| matches!(e, Event::SentReports { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].id, id);

    // The server refuses one: it is kept with the reason, and is not
    // said again at the next login.
    server.run(&["user", "no-reports", "Sam"], "");
    const REFUSED: &str = "Your server does not take reports from your account.";
    let second = about("Bo", "about Bo");
    review_and_send(&mut sam, second.clone()).await;
    sam.wait_say(&format!(
        "The report about Bo was not sent: {REFUSED} {KEPT}"
    ))
    .await;
    let drafts = drafts_of(&mut sam).await;
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].reason, REFUSED);
    let number = drafts[0].number;
    quit(sam).await;
    let mut sam = login();
    let drafts = drafts_of(&mut sam).await;
    assert_eq!(drafts.len(), 1);
    assert_eq!((drafts[0].number, &drafts[0].request), (number, &second));
    assert!(
        !sam.earlier().iter().any(|e| e.contains("was not sent")),
        "{:?}",
        sam.earlier()
    );
    // Sent again as it was, it keeps its place in the list.
    review_and_send(&mut sam, second.clone()).await;
    sam.wait_say(&format!("was not sent: {REFUSED} {KEPT}"))
        .await;
    let drafts = drafts_of(&mut sam).await;
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].number, number);

    // Blocking goes with a report only when asked, the review says so,
    // and it is done when the server has the report: a report that was
    // not taken blocks nobody, and its draft keeps the choice. One
    // draft is kept for each person.
    let third = ReportRequest {
        block: true,
        ..about("Bo", "about Bo, again")
    };
    sam.send(Command::ReportReview(third.clone()));
    let Event::ReportReview { text, .. } =
        sam.wait(|e| matches!(e, Event::ReportReview { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(
        text.lines().last(),
        Some(
            "Sending this also blocks bo@example.org: their contact requests and channel invites no longer reach you. They are not told."
        )
    );
    assert!(!sam.earlier().iter().any(|e| e.contains("Blocked bo")));
    sam.send(Command::Report(third));
    sam.wait_say("The report about bo was not sent").await;
    assert!(
        !sam.earlier().iter().any(|e| e.contains("Blocked bo")),
        "{:?}",
        sam.earlier()
    );
    sam.send(Command::ReportDrafts(ReportDraftAct::List));
    let Event::ReportDrafts { drafts, .. } = sam
        .wait(|e| matches!(e, Event::ReportDrafts { asked: true, .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(drafts[0].request.note, "about Bo, again");
    assert_eq!(drafts.len(), 1);
    assert!(drafts[0].request.block);
    assert_ne!(drafts[0].number, number);

    // A channel is not blocked, and a draft that is not there is not
    // read or deleted.
    sam.send(Command::ReportReview(ReportRequest {
        block: true,
        ..ReportRequest::about(ReportWho::Channel("Lobby".into()), None)
    }));
    sam.wait_say("Only a person can be blocked. Send the report without that.")
        .await;
    for act in [ReportDraftAct::Review(999), ReportDraftAct::Delete(-1)] {
        sam.send(Command::ReportDrafts(act));
        sam.wait_say("There is no draft").await;
    }
    sam.send(Command::ReportDrafts(ReportDraftAct::Delete(
        drafts[0].number,
    )));
    sam.wait_say(&format!("Deleted draft {}.", drafts[0].number))
        .await;
    assert!(drafts_of(&mut sam).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn invitations_wait_unless_from_verified_contacts_with_auto_join() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let lobby = Target::Channel("Lobby".into());
    kim.send(Command::CreateChannel("Lobby".into()));
    kim.wait(|e| *e == Event::Secured(lobby.clone())).await;

    // Not verified: it waits, and can be declined.
    kim.send(Command::InviteToChannel {
        channel: "Lobby".into(),
        who: "Sam".into(),
    });
    sam.wait_say("Kim invites you to Lobby. One of example.org's public channels.")
        .await;
    let Event::Invitations { waiting, .. } = sam
        .wait(|e| matches!(e, Event::Invitations { waiting, .. } if !waiting.is_empty()))
        .await
    else {
        unreachable!()
    };
    assert!(waiting[0].contact && !waiting[0].verified);
    sam.send(Command::DeclineInvitation(waiting[0].id.clone()));
    sam.wait_say("Declined the invite to Lobby").await;
    // Invitations sent before declining are dropped if they come again; a
    // new one, sent later, is not. Times are in whole seconds.
    tokio::time::sleep(Duration::from_millis(1100)).await;

    // Verified, with joining at once on.
    sam.send(Command::SetVerified("Kim".into(), true));
    sam.send(Command::SetAutoJoin(true));
    sam.wait_say("join automatically").await;
    kim.send(Command::InviteToChannel {
        channel: "Lobby".into(),
        who: "Sam".into(),
    });
    sam.wait_say("Kim added you to Lobby").await;
    sam.wait(|e| *e == Event::Secured(lobby.clone())).await;
}

/// Waits until `client` has both said `text` and listed `channel` with
/// `level` as its staff level, in either order.
async fn wait_say_and_admin(
    client: &mut Client,
    text: &str,
    channel: &str,
    level: Option<hermod_proto::moderation::Level>,
) {
    let text = text.to_lowercase();
    let (mut said, mut listed) = (false, false);
    while !(said && listed) {
        let event = client
            .wait(|e| match e {
                Event::Say(t) => t.to_lowercase().contains(&text),
                Event::Lists { channels, .. } => channels
                    .iter()
                    .any(|c| c.name == channel && c.level == level),
                _ => false,
            })
            .await;
        match event {
            Event::Say(_) => said = true,
            _ => listed = true,
        }
    }
}

/// A staff change can already have reached the other member when the
/// device that made it is still waiting for its own signed roster.
#[tokio::test(flavor = "multi_thread")]
async fn showing_rules_waits_for_our_own_change_of_staff() {
    use hermod_proto::{RoomEvent, moderation::Level};
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let moderate = |what| Command::Moderate {
        channel: "Lobby".into(),
        what,
    };
    ask_until_looked_up(
        &mut kim,
        || moderate(Moderate::Staff("Sam".into(), Some(Level::Admin))),
        "Sam is now an Admin",
    )
    .await;
    sam.wait_say("You are now an Admin of Lobby").await;
    kim.wait(|e| matches!(e, Event::ChannelStaff { staff, .. } if staff.len() == 2))
        .await;

    let changed = hub.hold_next("Kim", |e| matches!(e, RoomEvent::ChannelChanged { .. }));
    kim.send(moderate(Moderate::Staff("Sam".into(), None)));
    let changed = tokio::time::timeout(WAIT, changed).await.unwrap().unwrap();
    sam.wait_say("You no longer have a role in Lobby").await;
    kim.send(moderate(Moderate::Show));
    // A later local command proves Show has run with the answer held.
    kim.send(Command::History(lobby));
    let summary = |e: &Event| matches!(e, Event::Say(t) if t.starts_with("Lobby: Owners:"));
    kim.wait(|e| {
        assert!(!summary(e), "answered before the roster arrived: {e:?}");
        matches!(e, Event::History { .. })
    })
    .await;
    hub.tell("Kim", changed);
    let Event::Say(rules) = kim.wait(summary).await else {
        unreachable!()
    };
    assert!(!rules.contains("Admins:"), "{rules}");
}

/// A lost confirmation is reconciled against the signed state after reconnect.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_edit_waits_for_its_signed_confirmation_across_reconnect() {
    use hermod_proto::RoomEvent;
    let mut server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let directory = tempfile::tempdir().unwrap();
    let mut kim = Client::with_keys(&hub.addr, "Kim", &directory.path().join("kim.db")).await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let held = hub.hold_next("Kim", |e| matches!(e, RoomEvent::ChannelChanged { .. }));
    kim.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Reports(false),
    });
    let mut changed = tokio::time::timeout(WAIT, held).await.unwrap().unwrap();
    // The right policy with a different reply ID cannot finish this request.
    let RoomEvent::ChannelChanged { ref mut edit, .. } = changed else {
        unreachable!()
    };
    *edit = Some(hermod_proto::binding::Id::fresh());
    hub.tell("Kim", changed);
    kim.send(Command::History(lobby));
    let success =
        |e: &Event| matches!(e,Event::Say(s) if s.contains("Lobby no longer takes reports"));
    let pending = std::cell::Cell::new(false);
    kim.wait(|e| {
        assert!(!success(e), "announced an unconfirmed edit");
        if matches!(e,Event::Say(s) if s.contains("Change pending for Lobby")) {
            pending.set(true);
        }
        matches!(e, Event::History { .. })
    })
    .await;
    assert!(pending.get());
    server.kill();
    kim.wait(|e| {
        assert!(!success(e));
        *e == Event::Reconnecting
    })
    .await;
    server.start_again().await;
    kim.wait(success).await;
}

/// A refusal ends the wait for that edit. An unrelated refusal must not.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_rule_change_releases_only_its_own_summary() {
    use hermod_proto::RoomEvent;
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    share_channel(&mut kim, &mut sam, "Lobby").await;
    let moderate = |what| Command::Moderate {
        channel: "Lobby".into(),
        what,
    };

    let changed = hub.hold_next("Kim", |e| matches!(e, RoomEvent::ChannelChanged { .. }));
    kim.send(moderate(Moderate::Reports(false)));
    let RoomEvent::ChannelChanged {
        room,
        edit: Some(edit),
        ..
    } = tokio::time::timeout(WAIT, changed).await.unwrap().unwrap()
    else {
        unreachable!()
    };
    kim.send(moderate(Moderate::Show));
    kim.wait_say("Waiting for the server to confirm your changes to Lobby.")
        .await;
    let refuse = |action: &str, edit, message: &str| {
        hub.tell(
            "Kim",
            RoomEvent::Error {
                room: Some(room.clone()),
                request: Some(action.into()),
                edit: Some(edit),
                press: None,
                message: message.into(),
            },
        );
    };
    refuse("set_admins", edit, "Staff change refused.");
    refuse(
        "set_policy",
        hermod_proto::binding::Id::fresh(),
        "Another edit was refused.",
    );
    refuse("set_policy", edit, "Rule change refused.");
    let summary = |e: &Event| matches!(e, Event::Say(t) if t.starts_with("Lobby: Owners:"));
    kim.wait(|e| {
        assert!(!summary(e), "unrelated refusal answered Show");
        assert!(!matches!(e,Event::Say(line) if line=="Another edit was refused."));
        matches!(e, Event::Say(t) if t == "Rule change refused.")
    })
    .await;
    let Event::Say(rules) = kim.wait(summary).await else {
        unreachable!()
    };
    assert!(!rules.contains("Takes no reports"), "{rules}");
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_admin_rights_are_handed_on_and_taken() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    share_channel(&mut kim, &mut sam, "General").await;
    let moderate = |what| Command::Moderate {
        channel: "General".into(),
        what,
    };

    use hermod_proto::moderation::Level;
    let make = |level| Moderate::Staff("Sam".into(), Some(level));
    ask_until_looked_up(
        &mut kim,
        || moderate(make(Level::Admin)),
        "Sam is now an Admin",
    )
    .await;
    // The lists say Sam is an admin now, for the app's admin commands.
    wait_say_and_admin(
        &mut sam,
        "You are now an Admin of General",
        "General",
        Some(Level::Admin),
    )
    .await;
    sam.send(moderate(Moderate::TalkLimit(7)));
    kim.wait_say("is now 7 seconds").await;

    // Taken back: Sam comes off the channel's list of admins, and what
    // Sam signs counts for nothing.
    kim.send(moderate(Moderate::Staff("Sam".into(), None)));
    wait_say_and_admin(
        &mut sam,
        "You no longer have a role in General",
        "General",
        None,
    )
    .await;
    sam.send(moderate(Moderate::TalkLimit(9)));
    sam.wait_say("Only General's Owners, Admins and Moderators")
        .await;
    // Kim is still one.
    kim.send(moderate(Moderate::TalkLimit(11)));
    sam.wait_say("is now 11 seconds").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn admins_changing_the_rules_at_once_both_count() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    share_channel(&mut kim, &mut sam, "General").await;
    let moderate = |what| Command::Moderate {
        channel: "General".into(),
        what,
    };
    ask_until_looked_up(
        &mut kim,
        || {
            moderate(Moderate::Staff(
                "Sam".into(),
                Some(hermod_proto::moderation::Level::Admin),
            ))
        },
        "Sam is now an Admin",
    )
    .await;
    sam.wait_say("You are now an Admin of General").await;

    // Both change the rules at the same moment, from the same version: one
    // of them is refused as outdated, and makes its change again on top.
    kim.send(moderate(Moderate::TalkLimit(20)));
    sam.send(moderate(Moderate::Ban("eve@example.org".into())));

    for client in [&mut kim, &mut sam] {
        let mut last = String::new();
        let mut both = false;
        for _ in 0..20 {
            client.send(moderate(Moderate::Show));
            if let Event::Say(text) = client
                .wait(|e| matches!(e, Event::Say(t) if t.starts_with("General:") && t.contains("Owners:")))
                .await
            {
                both = text.contains("Talk time limit: 20 seconds") && text.contains("Banned:");
                last = text;
            }
            if both {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        assert!(both, "both Admins' changes should stand: {last}");
    }
}

/// Sam changes General's talk time limit after Kim changed it, on the
/// rules as they were before hers: the hub kept hers from him. The
/// server turns his down as outdated. His app does not make his change
/// again on top, as hers was to the same setting: it says so, and hers
/// stands.
#[tokio::test(flavor = "multi_thread")]
async fn an_admins_setting_changed_under_them_is_not_saved_and_said() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    share_channel(&mut kim, &mut sam, "General").await;
    let moderate = |what| Command::Moderate {
        channel: "General".into(),
        what,
    };
    ask_until_looked_up(
        &mut kim,
        || {
            moderate(Moderate::Staff(
                "Sam".into(),
                Some(hermod_proto::moderation::Level::Admin),
            ))
        },
        "Sam is now an Admin",
    )
    .await;
    sam.wait_say("You are now an Admin of General").await;

    hub.keeps_rules_from("Sam");
    kim.send(moderate(Moderate::TalkLimit(20)));
    kim.wait_say("Talk time limit in General: 20 seconds.")
        .await;
    // Hers is taken first: his is made on the rules before it.
    kim.wait_say("Talk time limit in General is now 20 seconds.")
        .await;
    sam.send(moderate(Moderate::TalkLimit(30)));
    sam.wait_up_to(Duration::from_secs(30), |e| {
        matches!(e, Event::Say(t)
            if t == "Someone else changed the talk time limit of General to 20 seconds. Yours was not saved.")
    })
    .await;
    // Hers stands, for good: nothing of his comes after.
    tokio::time::sleep(Duration::from_secs(1)).await;
    kim.send(moderate(Moderate::Show));
    let Event::Say(shown) = kim
        .wait(|e| matches!(e, Event::Say(t) if t.starts_with("General:") && t.contains("Owners:")))
        .await
    else {
        unreachable!()
    };
    assert!(shown.contains("Talk time limit: 20 seconds"), "{shown}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channels_staff_kick_and_ban_only_those_below_them() {
    use hermod_proto::moderation::Level;
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    share_channel(&mut kim, &mut sam, "General").await;
    let moderate = |what| Command::Moderate {
        channel: "General".into(),
        what,
    };
    // Kim, who made the channel and owns it, puts Sam on its staff.
    async fn make(kim: &mut Client, sam: &mut Client, level: Level, said: &str) {
        let staff = || Command::Moderate {
            channel: "General".into(),
            what: Moderate::Staff("Sam".into(), Some(level)),
        };
        if level == Level::Owner {
            ask_until_looked_up(
                kim,
                staff,
                "Waiting for acceptance. Ownership has not changed.",
            )
            .await;
            let number = offered_for(sam, "General").await;
            kim.send(Command::ChannelStaff("General".into()));
            kim.wait(|e| {
                matches!(e, Event::ChannelStaff{staff,..}
                if staff.iter().any(|m|m.name=="Sam" && m.level==Level::Admin)
                && staff.iter().filter(|m|m.level==Level::Owner).count()==1)
            })
            .await;
            sam.send(Command::Ownership {
                channel: "General".into(),
                what: engine::Ownership::Accept(number),
            });
        } else {
            ask_until_looked_up(kim, staff, said).await;
        }
        // Until the new staff list is the channel's, for both.
        kim.wait(|e| {
            matches!(e, Event::ChannelStaff { staff, .. }
                if staff.iter().any(|m| m.name == "Sam" && m.level == level))
        })
        .await;
        sam.wait_say(&format!(
            "You are now {} of General",
            said.rsplit_once("now ").unwrap().1
        ))
        .await;
    }
    make(&mut kim, &mut sam, Level::Admin, "Sam is now an Admin").await;
    // An admin does not kick or ban the owner above him.
    for what in [Moderate::Kick("Kim".into()), Moderate::Ban("Kim".into())] {
        sam.send(moderate(what));
        sam.wait_say("Kim is an Owner of General, above you.").await;
    }
    // Made an owner too, he is of her rank, and still does not.
    make(&mut kim, &mut sam, Level::Owner, "Sam is now an Owner").await;
    for what in [Moderate::Kick("Kim".into()), Moderate::Ban("Kim".into())] {
        sam.send(moderate(what));
        sam.wait_say("Kim is an Owner of General, like you. You can act only on those below you.")
            .await;
        // Nor does she, of him.
        kim.send(moderate(Moderate::Ban("Sam".into())));
        kim.wait_say("Sam is an Owner of General, like you. You can act only on those below you.")
            .await;
    }
    // Nothing came of it: both are still in the channel, and nobody is
    // banned.
    kim.send(moderate(Moderate::Show));
    let Event::Say(rules) = kim
        .wait(|e| matches!(e, Event::Say(t) if t.starts_with("General:") && t.contains("Owners:")))
        .await
    else {
        unreachable!()
    };
    assert!(!rules.contains("Banned:"), "{rules}");
    // Made an admin again, he is below her, and she bans him.
    make(&mut kim, &mut sam, Level::Admin, "Sam is now an Admin").await;
    kim.send(moderate(Moderate::Ban("Sam".into())));
    kim.wait_say("Banned Sam from General.").await;
    sam.wait_say("You are not allowed in General: banned").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn volumes_of_channels_and_people_multiply() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let general = share_channel(&mut kim, &mut sam, "General").await;

    sam.send(Command::SetVolume(general.clone(), 50));
    sam.wait_say("General: notifications on").await;
    sam.send(Command::SetVolume(Target::Contact("Kim".into()), 150));
    sam.wait_say("volume 150%").await;

    // In the channel, the two multiply.
    kim.send(Command::TalkStart(general));
    sam.wait_say("Kim talking in General").await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
    assert!(
        sam.played().iter().any(|p| p == "gain 0.75"),
        "{:?}",
        sam.played()
    );

    // Talking to Sam directly, only Kim's own counts.
    kim.send(Command::TalkStart(Target::Contact("Sam".into())));
    kim.wait(is_talking).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
    assert!(
        sam.played().iter().any(|p| p == "gain 1.5"),
        "{:?}",
        sam.played()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_verified_last_packet_after_release_plays_and_is_kept_once() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    hub.delay_last_packet_for("Sam", false);
    sam.send(Command::Background(true));
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    release_after_grant(&mut kim, &lobby).await;
    sam.wait_say("Kim done").await;
    sam.send(Command::Background(false));
    // The voice message is saved just after "done" is said, so under load
    // the first look at history can come before it. It must be kept, and
    // only once.
    let kept = |items: &[hermod_core::history::HistoryItem]| {
        items
            .iter()
            .filter(|item| {
                matches!(
                    item.kind,
                    hermod_core::history::ItemKind::Voice {
                        heard: true,
                        downloaded: true,
                        ..
                    }
                )
            })
            .count()
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        sam.send(Command::History(lobby.clone()));
        let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
        else {
            unreachable!()
        };
        let count = kept(&items);
        assert!(count <= 1, "kept {count} times");
        if count == 1 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the voice message was not kept"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let played = sam.played();
    let heard: Vec<_> = played
        .iter()
        .map(String::as_str)
        .filter(|s| s.starts_with("frame ") || *s == "end")
        .collect();
    assert_eq!(heard, ["frame 1", "frame 2", "frame 3", "end"]);

    // Another release followed immediately by a reasonless cut. The
    // delayed packet and duplicate release cannot revive that stream.
    hub.delay_last_packet_for("Sam", true);
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    release_after_grant(&mut kim, &lobby).await;
    sam.wait_say("Kim done").await;
    sam.send(Command::TalkStart(lobby));
    kim.wait_say("Sam talking in Lobby").await;
    let played = sam.played();
    let heard: Vec<_> = played
        .iter()
        .map(String::as_str)
        .filter(|s| s.starts_with("frame ") || *s == "end")
        .collect();
    assert_eq!(
        heard,
        [
            "frame 1", "frame 2", "frame 3", "end", "frame 1", "frame 2", "end"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_talk_and_busy() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let general = share_channel(&mut kim, &mut sam, "General").await;

    kim.send(Command::TalkStart(general.clone()));
    sam.wait_say("Kim talking in General").await;

    // Sam is refused. No floor grant means no microphone start.
    sam.send(Command::TalkStart(general.clone()));
    assert_eq!(sam.wait(is_talking).await, talking(false, &general));
    sam.wait_say("Kim is talking").await;

    release_after_grant(&mut kim, &general).await;
    sam.wait_say("Kim done").await;
    let heard = sam.played();
    for frame in ["frame 1", "frame 2", "frame 3"] {
        assert!(heard.iter().any(|p| p == frame), "{heard:?}");
    }
    assert!(heard.iter().any(|p| p == "tone Busy"), "{heard:?}");

    // Now the floor is free for Sam.
    sam.send(Command::TalkStart(general));
    kim.wait_say("Sam talking in General").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_contact_is_settled_on_reconnect_without_erasing_local_history() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&server, "Kim", &store).await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    sam.send(Command::SendMessage {
        to: Target::Contact("Kim".into()),
        text: "See you soon".into(),
        reply_to: None,
    });
    kim.wait(|e| text_of(e).as_deref() == Some("See you soon"))
        .await;
    close(&mut kim).await;
    close(&mut sam).await;
    server.run(&["user", "delete", "Sam", "--confirm"], "");
    let mut kim = Client::with_keys(&server, "Kim", &store).await;
    let notice = "The conversation with Sam has ended. Your history is still here.";
    // A verified closure can precede the first list on login.
    if !kim.saw(notice) {
        kim.wait_say(notice).await;
    }
    assert_eq!(
        kim.earlier().iter().filter(|e| e.contains(notice)).count(),
        1
    );
    let target = Target::Contact("Sam".into());
    kim.send(Command::History(target.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    assert!(items.iter().any(
        |i| matches!(&i.kind,hermod_core::history::ItemKind::Text{text} if text=="See you soon")
    ));
    kim.send(Command::TalkStart(target.clone()));
    let answer = kim.wait(|e| matches!(e, Event::Talking { .. })).await;
    assert_eq!(answer, talking(false, &target));
    assert_eq!(kim.last_talk(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn contacts_become_mutual_and_presence_is_announced() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;

    // Before Sam adds Kim back, there is no talking to him.
    kim.send(Command::AddContact("Sam@example.org".into()));
    sam.wait_say("kim wants to add you as a contact. Answer it under Invites and requests, or with contact requests.")
        .await;
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && !c.mutual)))
        .await;
    kim.send(Command::TalkStart(Target::Contact("Sam".into())));
    kim.wait_say("has not accepted your contact request").await;

    sam.send(Command::AddContact("Kim".into()));
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && c.mutual)))
        .await;
    kim.wait_say("Sam is online").await;

    sam.send(Command::Quit);
    kim.wait_say("Sam is offline").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn contact_requests_are_accepted_or_declined() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let bo = Client::logged_in(&server, "Bo").await;
    let mut sam = Client::logged_in(&server, "Sam").await;

    // Kim's request waits, named by full address.
    kim.send(Command::AddContact("Sam".into()));
    let waiting = sam
        .wait(|e| matches!(e, Event::ContactRequests { waiting } if waiting.len() == 1))
        .await;
    let Event::ContactRequests { waiting } = waiting else {
        unreachable!()
    };
    assert!(waiting[0].address.eq_ignore_ascii_case("kim@example.org"));

    // Accepting adds Kim back.
    sam.send(Command::AddContact(waiting[0].address.clone()));
    sam.wait(|e| matches!(e, Event::ContactRequests { waiting } if waiting.is_empty()))
        .await;
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && c.mutual && c.address.eq_ignore_ascii_case("sam@example.org"))))
        .await;

    // Declining drops Bo's quietly.
    bo.send(Command::AddContact("Sam".into()));
    sam.wait(|e| matches!(e, Event::ContactRequests { waiting } if waiting.len() == 1))
        .await;
    sam.send(Command::DeclineContact("bo@example.org".into()));
    sam.wait_say("Declined bo. They are not told, and stay out of your contacts.")
        .await;
    sam.wait(|e| matches!(e, Event::Lists { contacts, .. } if !contacts.iter().any(|c| c.name.eq_ignore_ascii_case("bo"))))
        .await;
    sam.wait(|e| matches!(e, Event::ContactRequests { waiting } if waiting.is_empty()))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_a_contact_closes_it_for_both() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;

    kim.send(Command::Remove(Target::Contact("Sam".into())));
    sam.wait_say("Kim removed you as a contact").await;
    sam.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.len() == 1))
        .await;
}

/// A connection that is not an encrypting device: what the server, or
/// anyone who learned the room's key, would see.
async fn eavesdropper(
    server: &str,
    room: &RoomKey,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    use futures_util::{SinkExt, StreamExt};
    use hermod_proto::{RoomEvent, RoomRequest, ServerMessage};
    use tokio_tungstenite::tungstenite::Message;
    let url = format!("ws://{server}/ws");
    let text = |t: String| Message::Text(t.into());
    async fn next(
        ws: &mut (impl StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin),
    ) -> String {
        loop {
            if let Message::Text(t) = ws.next().await.unwrap().unwrap() {
                return t.to_string();
            }
        }
    }
    // Logged in as anyone; the server sends the challenge after login.
    let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    // An OPAQUE password login, as the engine makes it.
    let (opaque, request) = hermod_opaque::login_start(PASSWORD).unwrap();
    let login = ClientMessage::LoginStart {
        username: "Rae".into(),
        request,
        protocol: hermod_proto::PROTOCOL_VERSION,
        device: None,
        key_device: None,
    };
    ws.send(text(login.to_json())).await.unwrap();
    let response = loop {
        if let Ok(ServerMessage::LoginChallenge { response }) =
            ServerMessage::from_json(&next(&mut ws).await)
        {
            break response;
        }
    };
    let finalization = opaque.finish(PASSWORD, &response).unwrap();
    ws.send(text(ClientMessage::LoginFinish { finalization }.to_json()))
        .await
        .unwrap();
    let challenge = loop {
        if let Ok(ServerMessage::Room {
            event: RoomEvent::Ready { challenge },
        }) = ServerMessage::from_json(&next(&mut ws).await)
        {
            break challenge;
        }
    };
    let open = ClientMessage::Room {
        request: RoomRequest::Open {
            hub: None,
            at: None,
            room: room.id(),
            auth_key: room.auth_key(),
            proof: room.prove(&challenge),
            watch: None,
            accept: None,
            keep: None,
        },
    };
    ws.send(text(open.to_json())).await.unwrap();
    loop {
        if let Ok(ServerMessage::Room {
            event: RoomEvent::Opened { .. },
        }) = ServerMessage::from_json(&next(&mut ws).await)
        {
            break ws;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_audio_is_sealed_end_to_end() {
    use futures_util::StreamExt;
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let mut eve = eavesdropper(
        &server,
        &RoomKey::for_channel("Lobby", "example.org", hermod_proto::Reach::Local),
    )
    .await;

    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    release_after_grant(&mut kim, &lobby).await;
    sam.wait_say("Kim done").await;
    let heard = sam.played();
    for frame in ["frame 1", "frame 2", "frame 3"] {
        assert!(heard.iter().any(|p| p == frame), "{heard:?}");
    }

    // What went over the wire is not the audio.
    let mut frames = Vec::new();
    while frames.len() < 3 {
        let msg = tokio::time::timeout(Duration::from_secs(3), eve.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let tokio_tungstenite::tungstenite::Message::Binary(b) = msg {
            frames.push(hermod_proto::AudioDown::decode(&b).unwrap().payload);
        }
    }
    for (i, payload) in frames.iter().enumerate() {
        let plain = vec![i as u8 + 1; 10];
        assert!(payload.len() > plain.len(), "header and tag added");
        assert!(
            !payload.windows(plain.len()).any(|w| w == plain.as_slice()),
            "frame {i} went out readable"
        );
    }
}

/// A channel's server keeps no ratchet tree for its group, as for one
/// grown too large for it: a device that would join says so, and does
/// not join.
#[tokio::test(flavor = "multi_thread")]
async fn a_group_with_no_tree_to_join_says_so() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    kim.send(Command::CreateChannel("Lobby".into()));
    let lobby = Target::Channel("Lobby".into());
    kim.wait(|e| *e == Event::Secured(lobby.clone())).await;
    hub.keeps_trees_from("Sam");
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    sam.send(Command::AddChannel("lobby".into()));
    sam.wait(|e| {
        assert_ne!(*e, Event::Secured(lobby.clone()), "joined with no tree");
        matches!(e, Event::Say(t) if t == "Could not set up encryption for Lobby: waiting for a verified update.")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn direct_talk_is_sealed_too() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;

    let to_kim = Target::Contact("Kim".into());
    sam.send(Command::TalkStart(to_kim.clone()));
    kim.wait_say("Sam talking to you").await;
    release_after_grant(&mut sam, &to_kim).await;
    kim.wait_say("Sam done").await;
    assert!(
        kim.played().iter().any(|p| p == "frame 3"),
        "{:?}",
        kim.played()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_device_is_linked_and_gets_the_lists() {
    let server = start_server_for_public_creation().await;
    let mut laptop = Client::logged_in(&server, "Kim").await;
    laptop.send(Command::CreateChannel("Lobby".into()));
    laptop
        .wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;

    // The phone has no keys yet: it shows a code to type on the laptop.
    let mut phone = Client::start(&server, "Kim", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    laptop.wait(|e| *e == Event::LinkRequested).await;

    // A wrong code does not link it.
    laptop.send(Command::LinkDevice("1111 1111".into()));
    let Event::NeedsLink { code: again } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    assert_ne!(code, again);

    laptop.wait(|e| *e == Event::LinkRequested).await;
    laptop.send(Command::LinkDevice(again));
    phone.wait(|e| *e == Event::Linked).await;
    // The phone reads the lists the laptop saved, and joins the channel.
    phone
        .wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;

    // A change on one device shows on the other.
    phone.send(Command::CreateChannel("Garden".into()));
    laptop
        .wait(|e| matches!(e, Event::Lists { channels, .. } if channels.iter().any(|c| c.name == "Garden")))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_key_restores_the_account_on_a_new_device() {
    let server = start_server_for_public_creation().await;
    // A new account gets a recovery key at once.
    let mut laptop = Client::start(&server, "Kim", PASSWORD);
    let Event::RecoveryKey { words } = laptop
        .wait(|e| matches!(e, Event::RecoveryKey { .. }))
        .await
    else {
        unreachable!()
    };
    let words: Vec<String> = words
        .expose()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    assert_eq!(words.len(), 12);
    laptop.send(Command::CreateChannel("Lobby".into()));
    laptop
        .wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    // The laptop is gone; a new phone has only the words.
    drop(laptop);

    let mut phone = Client::start(&server, "Kim", PASSWORD);
    phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await;
    let mut wrong = words.clone();
    wrong.swap(0, 1);
    phone.send(Command::Recover(wrong.join(" ").into()));
    phone.wait_say("Could not restore").await;
    phone.send(Command::Recover(words.join(", ").to_uppercase().into()));
    phone.wait(|e| *e == Event::Linked).await;
    // Its lists and channels come back.
    phone
        .wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
}

/// Both last phones leave the device lists. A replacement member
/// can prepare the fresh room, but needs the absent Owner's approval.
/// Each phone has only its own recovery words and encrypted lists.
#[tokio::test(flavor = "multi_thread")]
async fn a_replacement_member_waits_for_the_owner_to_restart_then_grants_access() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let old = |name: &str| {
        Client::start_with(Login {
            server: hub.addr.clone(),
            username: name.into(),
            secret: Secret::Password(PASSWORD.into()),
            remember_as: Some("Old phone".into()),
            key_store: None,
            keep_trying: false,
        })
    };
    let mut kim = old("Kim");
    let mut sam = old("Sam");
    let recovery = |e: &Event| matches!(e, Event::RecoveryKey { .. });
    let Event::RecoveryKey { words: owner } = kim.wait(recovery).await else {
        unreachable!()
    };
    let Event::RecoveryKey { words: member } = sam.wait(recovery).await else {
        unreachable!()
    };
    let den = Target::Channel("Den".into());
    kim.send(Command::CreatePrivateChannel("Den".into()));
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    join_with_link(&mut kim, &mut sam, "Den").await;
    devices_of(&mut kim, &den, "sam@example.org", 1).await;
    devices_of(&mut sam, &den, "kim@example.org", 1).await;
    // Listing a leaf can precede the admission check. Exchange
    // content in the shared epoch before retiring both devices.
    send_when_taken(&mut kim, &den, "ready").await;
    sam.wait(|e| text_of(e).as_deref() == Some("ready")).await;
    send_when_taken(&mut sam, &den, "agreed").await;
    kim.wait(|e| text_of(e).as_deref() == Some("agreed")).await;
    // Neither phone can deliver a commit after losing its place.
    // Both saw the last common signed head before the outage.
    hub.drops_changes_of(Some("Sam"));
    kim.send(Command::Send(ClientMessage::ForgetDevice { device: None }));
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    sam.send(Command::Send(ClientMessage::ForgetDevice { device: None }));
    sam.wait(|e| matches!(e, Event::Closed(_))).await;
    drop((kim, sam));
    hub.drops_changes_of(None);

    let mut sam = Client::start(&hub.addr, "Sam", PASSWORD);
    sam.wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await;
    sam.send(Command::Recover(member));
    sam.wait(|e| *e == Event::Linked).await;
    sam.wait(|e|{
        assert_ne!(*e,Event::Secured(den.clone()),"started without the Owner");
        matches!(e,Event::Say(t) if t.starts_with("Den is waiting for ") && t.ends_with("to come back online to start it again."))
    }).await;
    sam.send(Command::TalkStart(den.clone()));
    sam.send(Command::TalkStop);
    assert_eq!(sam.wait(is_talking).await, talking(false, &den));

    let mut kim = Client::start(&hub.addr, "Kim", PASSWORD);
    kim.wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await;
    kim.send(Command::Recover(owner));
    kim.wait(|e| *e == Event::Linked).await;
    for c in [&mut sam, &mut kim] {
        c.wait_up_to(Duration::from_secs(60), |e| {
            assert_ne!(*e, talking(true, &den), "late microphone start");
            *e == Event::Secured(den.clone())
        })
        .await;
    }
    devices_of(&mut kim, &den, "sam@example.org", 1).await;
    devices_of(&mut sam, &den, "kim@example.org", 1).await;
    send_when_taken(&mut sam, &den, "back together").await;
    kim.wait(|e| text_of(e).as_deref() == Some("back together"))
        .await;
}

/// The only phone signs itself off. Its replacement holds the account
/// key and the encrypted vault, but no MLS signer from the first group.
#[tokio::test(flavor = "multi_thread")]
async fn the_owners_replacement_phone_starts_the_private_channel_again() {
    let server = start_server().await;
    let mut old = Client::start_with(Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Old phone".into()),
        key_store: None,
        keep_trying: false,
    });
    let Event::RecoveryKey { words } = old.wait(|e| matches!(e, Event::RecoveryKey { .. })).await
    else {
        unreachable!()
    };
    let den = Target::Channel("Den".into());
    old.send(Command::CreatePrivateChannel("Den".into()));
    old.wait(|e| *e == Event::Secured(den.clone())).await;
    old.send(Command::Send(ClientMessage::ForgetDevice { device: None }));
    old.wait(|e| matches!(e, Event::Closed(_))).await;
    drop(old);

    let mut phone = Client::start(&server, "Kim", PASSWORD);
    phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await;
    phone.send(Command::Recover(words));
    phone.wait(|e| *e == Event::Linked).await;
    phone
        .wait_all(&[
            &|e| matches!(e,Event::Say(t) if t.contains("Den started over")),
            &|e| *e == Event::Secured(den.clone()),
        ])
        .await;
    // Who can hear excludes the asking account. Ask another member
    // who joined with a fresh invitation after the start.
    let mut sam = Client::logged_in(&server, "Sam").await;
    join_with_link(&mut phone, &mut sam, "Den").await;
    devices_of(&mut sam, &den, "kim@example.org", 1).await;
}

/// An account edit may start saving after the review was opened and
/// before the answer is processed. It must survive the replacement.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_save_between_review_and_confirmation_finishes_before_changing_keys() {
    let server = start_server().await;
    let mut laptop = Client::logged_in(&server, "Kim").await;
    laptop.send(Command::ChangeKeys);
    let Event::AccountReview { number, .. } = laptop
        .wait(|e| matches!(e, Event::AccountReview { .. }))
        .await
    else {
        unreachable!()
    };
    laptop.send(Command::SetInvitesFrom(engine::InvitesFrom::Contacts));
    laptop.send(Command::ConfirmAccount(number));
    laptop.wait_say("Your keys changed.").await;
}

/// Lists another device saved with the old keys, just before they
/// changed here, do not empty this device's lists: they are kept, and
/// saved again with the new keys.
#[tokio::test(flavor = "multi_thread")]
async fn lists_saved_elsewhere_with_the_old_keys_do_not_empty_them() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut laptop = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    befriend(&mut laptop, &mut sam).await;
    let mut phone = link_new_device(&hub.addr, "Kim", &mut laptop, None).await;

    // The phone saves the lists with the keys it has; the laptop hears
    // of it only after it changed them.
    phone
        .wait_lists(|_, contacts| contacts.iter().any(|c| c.name == "Sam"))
        .await;
    // Linked on the phone precedes publication of its signed
    // device list. A review against the earlier list is invalid.
    laptop
        .wait_say("A new device was linked to your account")
        .await;
    hub.holds_lists_to("Kim");
    phone.send(Command::SetInvitesFrom(engine::InvitesFrom::Contacts));
    hub_reaches("the phone's lists held for the laptop", || {
        hub.lists_held() >= 1
    })
    .await;
    laptop.send(Command::ChangeKeys);
    laptop.confirm_key_review(true).await;
    // A rejected review must not be mistaken for a phone that never
    // disconnects. Check the initiating device's receipt as well.
    laptop.wait_say("Your keys changed.").await;
    phone.wait(|e| matches!(e, Event::Closed(_))).await;
    hub.lets_lists_go();

    // The address book survives. The two must agree again.
    sam.wait_say("Kim's keys changed").await;
    assert!(
        !sam.earlier()
            .iter()
            .rev()
            .take_while(|s| !s.contains("has ended"))
            .any(|s| s.contains("Secured(Contact"))
    );
    befriend(&mut laptop, &mut sam).await;
    laptop
        .wait_lists(|_, contacts| contacts.iter().any(|c| c.name == "Sam"))
        .await;
    assert!(
        !laptop.saw("no longer has"),
        "the laptop said its lists start empty"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_keys_shuts_out_other_devices_and_keeps_the_lists() {
    let server = start_server_for_public_creation().await;
    let mut laptop = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut laptop, &mut sam).await;
    laptop.send(Command::CreateChannel("Lobby".into()));
    laptop
        .wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;

    // A second device, linked: the one that will go missing.
    let mut phone = Client::start(&server, "Kim", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    laptop.wait(|e| *e == Event::LinkRequested).await;
    laptop.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    laptop
        .wait_say("A new device was linked to your account")
        .await;

    laptop.send(Command::ChangeKeys);
    laptop.confirm_key_review(true).await;
    // The phone is logged out.
    phone.wait(|e| matches!(e, Event::Closed(_))).await;
    // Sam hears that Kim's keys changed, and the two can still talk.
    sam.wait_say("Kim's keys changed").await;
    laptop.wait_say("Your keys changed.").await;
    assert!(
        !sam.earlier()
            .iter()
            .rev()
            .take_while(|s| !s.contains("has ended"))
            .any(|s| s.contains("Secured(Contact"))
    );
    laptop.send(Command::AddContact("Sam".into()));
    sam.wait_say("kim wants to add you as a contact. Answer it under Invites and requests, or with contact requests.")
        .await;
    sam.send(Command::AddContact("Kim".into()));
    // Each hears the other only once the other's device checks out
    // against the new keys: the lists that come from here on say so, as
    // who can hear.
    let hears = |name: &'static str| {
        move |e: &Event| {
            matches!(e, Event::Lists { contacts, .. }
                if contacts.iter().any(|c| c.name == name && c.can_hear))
        }
    };
    laptop.wait(hears("Sam")).await;
    sam.wait(hears("Kim")).await;
    laptop.send(Command::TalkStart(Target::Contact("Sam".into())));
    sam.wait_say("Kim talking to you").await;
    laptop.send(Command::TalkStop);

    // The lists survive, sealed with the new keys: a new device linked
    // afterwards reads them.
    let mut tablet = Client::start(&server, "Kim", PASSWORD);
    let Event::NeedsLink { code } = tablet
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    laptop.wait(|e| *e == Event::LinkRequested).await;
    laptop.send(Command::LinkDevice(code));
    tablet
        .wait(|e| matches!(e, Event::Lists { channels, contacts } if channels.iter().any(|c| c.name == "Lobby") && contacts.iter().any(|c| c.name == "Sam")))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_verified_contact_whose_keys_change_is_held_until_accepted() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;

    // Verifying is optional: here Kim compares the words and marks Sam.
    kim.send(Command::SafetyWords("Sam".into()));
    let Event::SafetyWords { words, .. } =
        kim.wait(|e| matches!(e, Event::SafetyWords { .. })).await
    else {
        unreachable!()
    };
    sam.send(Command::SafetyWords("Kim".into()));
    let Event::SafetyWords { words: sams, .. } =
        sam.wait(|e| matches!(e, Event::SafetyWords { .. })).await
    else {
        unreachable!()
    };
    // Two rows of twelve words, one for each account, in the same order on
    // both sides; each side's own row is marked.
    let plain = |rows: &[hermod_core::engine::SafetyRow]| -> Vec<(String, Vec<String>)> {
        rows.iter()
            .map(|r| (r.address.clone(), r.words.clone()))
            .collect()
    };
    assert_eq!(plain(&words), plain(&sams), "both see the same words");
    assert_eq!(words.len(), 2);
    assert!(words.iter().all(|r| r.words.len() == 12));
    assert_eq!(
        words.iter().map(|r| r.address.as_str()).collect::<Vec<_>>(),
        ["kim@example.org", "sam@example.org"]
    );
    assert!(words[0].own && !words[1].own && sams[1].own && !sams[0].own);
    kim.send(Command::SetVerified("Sam".into(), true));
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && c.verified)))
        .await;

    // Sam loses his device and starts over on a new one.
    let mut new_phone = Client::start(&server, "Sam", PASSWORD);
    new_phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await;
    new_phone.send(Command::StartOver);
    new_phone.confirm_key_review(false).await;
    new_phone.wait(|e| *e == Event::Linked).await;
    sam.wait(|e| matches!(e, Event::Closed(_))).await;

    assert_eq!(
        kim.wait(|e| matches!(e, Event::KeysChanged { .. })).await,
        Event::KeysChanged {
            contact: "Sam".into(),
            verified: true,
            channel: None,
        }
    );
    kim.send(Command::AcceptKeys("Sam".into()));
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && !c.verified)))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unverified_contact_whose_keys_change_gets_a_gentle_notice() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;

    let mut new_phone = Client::start(&server, "Sam", PASSWORD);
    new_phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await;
    new_phone.send(Command::StartOver);
    new_phone.confirm_key_review(false).await;
    assert_eq!(
        kim.wait(|e| matches!(e, Event::KeysChanged { .. })).await,
        Event::KeysChanged {
            contact: "Sam".into(),
            verified: false,
            channel: None,
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn echo_is_sorted_pinned_removed_and_added_back() {
    use hermod_proto::SortOrder;
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let _bo = Client::logged_in(&server, "Bo").await;
    befriend(&mut kim, &mut sam).await;
    // Bo need not add Kim back to be on Kim's list.
    kim.send(Command::AddContact("Bo".into()));
    let names = |contacts: &[hermod_proto::ContactInfo]| {
        contacts.iter().map(|c| c.name.clone()).collect::<Vec<_>>()
    };
    let echo = Target::Contact("Echo".into());

    // By name, Echo is one of the contacts, not first.
    kim.send(Command::SetSort(SortOrder::Name));
    kim.wait_lists(|_, c| names(c) == ["Bo", "Echo", "Sam"])
        .await;
    // Pinned, it goes first.
    kim.send(Command::SetPinned(echo.clone(), true));
    kim.wait_lists(|_, c| names(c) == ["Echo", "Bo", "Sam"] && c[0].pinned)
        .await;

    // Removed: gone from the list, and it cannot be talked to.
    kim.send(Command::Remove(echo.clone()));
    kim.wait_say("Removed Echo, the test contact.").await;
    kim.wait_lists(|_, c| names(c) == ["Bo", "Sam"]).await;
    kim.send(Command::TalkStart(echo.clone()));
    kim.wait_say("Echo, the test contact, is not in your contacts.")
        .await;

    // Added back, as it was.
    kim.send(Command::AddContact("echo".into()));
    kim.wait_say("Added Echo, the test contact, back").await;
    kim.wait_lists(|_, c| names(c) == ["Echo", "Bo", "Sam"])
        .await;
    kim.send(Command::AddContact("Echo".into()));
    kim.wait_say("Echo is in your contacts already.").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pins_and_the_sort_order_put_the_lists_in_order() {
    use hermod_proto::SortOrder;
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    for name in ["Beta", "Alpha", "Gamma"] {
        kim.send(Command::CreateChannel(name.into()));
        kim.wait(|e| matches!(e, Event::Lists { channels, .. } if channels.iter().any(|c| c.name == name)))
            .await;
    }
    let order = |want: &'static [&'static str]| {
        move |channels: &[hermod_proto::ChannelInfo], _: &[hermod_proto::ContactInfo]| {
            channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>() == want
        }
    };
    // As added, at first.
    kim.wait_lists(order(&["Beta", "Alpha", "Gamma"])).await;

    kim.send(Command::SetSort(SortOrder::Name));
    kim.wait(|e| {
        matches!(
            e,
            Event::Sort {
                account: SortOrder::Name,
                here: None,
                ..
            }
        )
    })
    .await;
    kim.wait_lists(order(&["Alpha", "Beta", "Gamma"])).await;

    // Pinned first, on the account.
    kim.send(Command::SetPinned(Target::Channel("Gamma".into()), true));
    kim.wait_say("Gamma: pinned on all your devices.").await;
    let (channels, _) = kim.wait_lists(order(&["Gamma", "Alpha", "Beta"])).await;
    assert!(channels[0].pinned && channels[0].is_pinned());

    // This device's own: Gamma unpinned here, Beta pinned here, added order.
    kim.send(Command::SetLocalPinned(
        Target::Channel("Gamma".into()),
        Some(false),
    ));
    kim.wait_say("Gamma: not pinned on this device").await;
    kim.send(Command::SetLocalPinned(
        Target::Channel("Beta".into()),
        Some(true),
    ));
    kim.wait_say("Beta: pinned on this device").await;
    kim.send(Command::SetLocalSort(Some(SortOrder::Added)));
    kim.wait(|e| {
        matches!(
            e,
            Event::Sort {
                account: SortOrder::Name,
                here: Some(SortOrder::Added),
                ..
            }
        )
    })
    .await;
    let (channels, _) = kim.wait_lists(order(&["Beta", "Alpha", "Gamma"])).await;
    let gamma = channels.iter().find(|c| c.name == "Gamma").unwrap();
    assert!(gamma.pinned && !gamma.is_pinned());

    // Following the account again.
    kim.send(Command::SetLocalPinned(
        Target::Channel("Gamma".into()),
        None,
    ));
    kim.wait_say("Gamma: pinned, as your account says.").await;
    kim.send(Command::SetLocalSort(None));
    kim.wait_say("Lists sorted as your account says: by name.")
        .await;
    kim.wait_lists(order(&["Beta", "Gamma", "Alpha"])).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn contacts_online_on_connecting_are_counted_not_each_said() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let kim_login = || Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store.clone()),
        keep_trying: false,
    };
    let mut kim = Client::start_with(kim_login());
    kim.wait_logged_in().await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;

    // Back, with Sam online: counted, and Sam not said, nor a sound per
    // contact.
    let mut kim = Client::start_with(kim_login());
    kim.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.contains("Sam is online")),
            "said one by one: {e:?}"
        );
        matches!(e, Event::Say(t) if t == "2 contacts online.")
    })
    .await;
    assert!(
        !kim.played().iter().any(|p| p.contains("ContactOnline")),
        "{:?}",
        kim.played()
    );

    // After that, comings and goings are said as before.
    sam.send(Command::Quit);
    kim.wait_say("Sam is offline").await;
}

/// Kim returns on the same device. Sam stayed in the channel.
async fn return_with_keys(server: &str, return_to: &str, store: &Path) -> (Client, Client, Target) {
    let mut kim = Client::with_keys(server, "Kim", store).await;
    let mut sam = Client::logged_in(server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    assert!(store.exists());
    // Sam sees Kim gone.
    sam.wait(|e| {
        matches!(e, Event::Lists { channels, .. }
            if channels.iter().any(|c| c.name == "Lobby" && c.online == 0))
    })
    .await;

    // Next session: the same device catches up with the group it is in,
    // without joining again.
    let mut kim = Client::start_with(Login {
        server: return_to.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store.to_path_buf()),
        keep_trying: false,
    });
    kim.wait(|e| *e == Event::Secured(lobby.clone())).await;
    // Kim tells the channel it is there only once everyone in its group
    // checks out, which is also when it may talk: so once Sam sees Kim
    // there again, Kim is ready.
    sam.wait_online("Lobby", 1).await;
    (kim, sam, lobby)
}

#[tokio::test(flavor = "multi_thread")]
async fn after_reconnecting_only_a_granted_press_starts_the_microphone() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let (mut kim, mut sam, lobby) =
        return_with_keys(&server, &hub.addr, &dir.path().join("kim.db")).await;

    // An announcement can reach Sam while Kim is still requesting.
    let grant = hub.hold_grant_for("Kim");
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    kim.send(Command::TalkStop);
    assert_eq!(kim.wait(is_talking).await, talking(false, &lobby));
    hub.tell(
        "Kim",
        tokio::time::timeout(WAIT, grant).await.unwrap().unwrap(),
    );
    sam.wait_say("Kim done").await;
    assert_eq!(kim.encoder_turns(), 0);
    assert_eq!(frames_played(&sam), 0);

    // Same keys and same announcement order. Release immediately after
    // the grant this time. Every frame must play before the end.
    let grant = hub.hold_grant_for("Kim");
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    hub.tell(
        "Kim",
        tokio::time::timeout(WAIT, grant).await.unwrap().unwrap(),
    );
    release_after_grant(&mut kim, &lobby).await;
    sam.wait_say("Kim done").await;
    assert_eq!(kim.encoder_turns(), 1);
    let played = sam.played();
    let voice: Vec<_> = played
        .iter()
        .map(String::as_str)
        .filter(|s| matches!(*s, "start" | "end") || s.starts_with("frame "))
        .collect();
    assert_eq!(
        voice,
        [
            "start", "end", "start", "frame 1", "frame 2", "frame 3", "end"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_carry_over_and_logging_out_deletes_them() {
    let server = start_server_for_public_creation().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let (mut kim, mut sam, lobby) = return_with_keys(&server, &server, &store).await;
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    release_after_grant(&mut kim, &lobby).await;
    sam.wait_say("Kim done").await;
    assert!(
        sam.played().iter().any(|p| p == "frame 1"),
        "{:?}",
        sam.played()
    );

    // Logging out for good deletes this device's keys.
    kim.send(Command::Send(ClientMessage::ForgetDevice { device: None }));
    kim.wait_say("This device is logged out").await;
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    assert!(!store.exists(), "keys deleted");
    assert!(
        !hermod_core::history::path_for(&store).exists(),
        "history deleted"
    );
}

fn text_of(e: &Event) -> Option<String> {
    match e {
        Event::Item { item, .. } => match &item.kind {
            hermod_core::history::ItemKind::Text { text } => Some(text.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// Gives `client` what `ask` makes until its device takes it, as
/// `taken` says. A device turns away a message or a talk, and says to
/// try again in a moment, while it checks who is in the conversation's
/// encrypted group or takes out someone who should not be there, and
/// while a change of its to the group waits for the server: as just
/// after it joined, or just after the members' devices took someone out.
async fn until_taken(
    client: &mut Client,
    ask: impl Fn() -> Command,
    taken: impl Fn(&Event) -> bool,
) {
    for _ in 0..100 {
        client.send(ask());
        let got = client
            .wait(|e| {
                taken(e) || matches!(e, Event::Say(t) if t.ends_with("Try again in a moment.") || t.ends_with(" is ready again."))
            })
            .await;
        if taken(&got) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the device never took {:?}", ask());
}

/// Sends `text` to `to` from `client` once its device takes it
/// ([`until_taken`]).
async fn send_when_taken(client: &mut Client, to: &Target, text: &str) {
    let ask = || Command::SendMessage {
        to: to.clone(),
        text: text.into(),
        reply_to: None,
    };
    until_taken(client, ask, |e| {
        matches!(e, Event::Item { item, .. } if item.own && text_of(e).as_deref() == Some(text))
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_and_nudges_between_contacts_and_catching_up() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let sam_login = || Login {
        server: server.to_string(),
        username: "Sam".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store.clone()),
        keep_trying: false,
    };
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::start_with(sam_login());
    sam.wait_logged_in().await;
    befriend(&mut kim, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());

    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "on my way".into(),
        reply_to: None,
    });
    let got = sam
        .wait(|e| matches!(e, Event::Item { live: true, .. }) && text_of(e).is_some())
        .await;
    assert_eq!(text_of(&got).as_deref(), Some("on my way"));
    let Event::Item {
        item, conversation, ..
    } = got
    else {
        unreachable!()
    };
    assert_eq!(conversation, to_kim);
    assert_eq!(item.from, "kim@example.org");
    assert!(!item.own);
    // The sound plays just before the notification is offered.
    sam.wait(|e| matches!(e, Event::Notify { body, .. } if body == "on my way"))
        .await;
    assert!(sam.played().iter().any(|p| p == "tone Message"));

    // A nudge, and a second straight after is not heard.
    sam.send(Command::Nudge(to_kim.clone()));
    kim.wait_say("Sam nudged you").await;
    sam.send(Command::Nudge(to_kim.clone()));
    sam.wait_say("You just sent a nudge. Wait a few seconds.")
        .await;
    let nudges = kim.played().iter().filter(|p| *p == "tone Nudge").count();
    assert_eq!(nudges, 1);

    // Sam is away while Kim writes; back on the same device, it catches up.
    close(&mut sam).await;
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "where are you".into(),
        reply_to: None,
    });
    kim.wait(|e| {
        matches!(e, Event::Item { conversation, item, .. }
        if *conversation == to_sam && item.own && item.seq > 0
        && text_of(e).as_deref() == Some("where are you"))
    })
    .await;
    let mut sam = Client::start_with(sam_login());
    sam.wait_say("1 new message in Kim").await;
    sam.send(Command::History(to_kim.clone()));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let texts: Vec<_> = items
        .iter()
        .filter_map(|i| match &i.kind {
            hermod_core::history::ItemKind::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["on my way", "where are you"]);

    // Kim deletes the second for everyone: Sam's device drops it too.
    kim.send(Command::History(to_sam.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let mine = items
        .iter()
        .find(|i| i.own && i.seq > 0 && i.line().ends_with("where are you"))
        .expect("Kim's own, numbered by the server");
    kim.send(Command::DeleteItem {
        conversation: to_sam,
        id: mine.id,
        everywhere: true,
    });
    sam.wait(|e| matches!(e, Event::ItemRemoved { conversation, .. } if *conversation == to_kim))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_message_of_the_day_is_said_once_until_it_changes() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let kim_login = || Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store.clone()),
        keep_trying: false,
    };
    let set = |text: &str| {
        Command::Send(ClientMessage::Admin(hermod_proto::AdminRequest::SetMotd {
            motd: Some(text.into()),
        }))
    };
    let mut root = Client::logged_in(&server, "Rae").await;
    let mut kim = Client::start_with(kim_login());
    kim.wait_logged_in().await;

    // It changes while Kim is there: said as new.
    root.send(set("Be kind."));
    kim.wait_say("New message of the day: Be kind.").await;
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;

    // Next login on the same device: the same message is not said again,
    // though the apps still get it...
    let mut kim = Client::start_with(kim_login());
    kim.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.contains("essage of the day")),
            "said again: {e:?}"
        );
        *e == Event::Motd(Some("Be kind.".into()))
    })
    .await;
    // ...and asking for it says it.
    kim.send(Command::Motd);
    kim.wait_say("Message of the day: Be kind.").await;
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;

    // It changes while Kim is away: said at the next login, once.
    root.send(set("Be very kind."));
    root.wait_say("New message of the day: Be very kind.").await;
    let mut kim = Client::start_with(kim_login());
    kim.wait_say("Message of the day: Be very kind.").await;
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    let mut kim = Client::start_with(kim_login());
    kim.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.contains("essage of the day")),
            "said again: {e:?}"
        );
        matches!(e, Event::Motd(Some(_)))
    })
    .await;

    // A device that keeps nothing between sessions hears it each time.
    let mut sam = Client::logged_in(&server, "Sam").await;
    sam.send(Command::Motd);
    sam.wait_say("Message of the day: Be very kind.").await;
}

/// The message an item answers, as this device knows it.
fn original_of(e: &Event) -> Option<hermod_core::history::Original> {
    match e {
        Event::Item { item, .. } => item.reply.as_ref().map(|r| r.original.clone()),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn replies_name_what_they_answer_live_after_catching_up_and_once_it_is_deleted() {
    use hermod_core::history::Original;
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let sam_login = || Login {
        server: server.to_string(),
        username: "Sam".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store.clone()),
        keep_trying: false,
    };
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::start_with(sam_login());
    sam.wait_logged_in().await;
    befriend(&mut kim, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());

    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "where are you".into(),
        reply_to: None,
    });
    let Event::Item { item: asked, .. } = sam
        .wait(|e| text_of(e).as_deref() == Some("where are you"))
        .await
    else {
        unreachable!()
    };
    assert_eq!(asked.reply, None);

    // Sam answers it. Sam's own copy knows what it answers...
    sam.send(Command::SendMessage {
        to: to_kim.clone(),
        text: "on my way".into(),
        reply_to: Some(asked.id),
    });
    let own = sam
        .wait(|e| text_of(e).as_deref() == Some("on my way"))
        .await;
    assert!(
        matches!(original_of(&own), Some(Original::Known { id, own: false, ref excerpt, .. }) if id == asked.id && excerpt == "where are you"),
        "{own:?}"
    );
    // ...and Kim hears which of her messages it answers.
    let got = kim
        .wait(|e| {
            matches!(e, Event::Item { live: true, .. })
                && text_of(e).as_deref() == Some("on my way")
        })
        .await;
    let Event::Item { item: answer, .. } = got else {
        unreachable!()
    };
    let Some(Original::Known {
        own: true,
        name,
        from,
        excerpt,
        ..
    }) = answer.reply.as_ref().map(|r| r.original.clone())
    else {
        panic!("{answer:?}")
    };
    assert_eq!(name, "You");
    assert_eq!(from, "kim@example.org");
    assert_eq!(excerpt, "where are you");
    // An answer to one of yours has its own sound, not the message's.
    kim.wait(|e| matches!(e, Event::Notify { body, .. } if body == "on my way"))
        .await;
    let played = kim.played();
    assert!(played.iter().any(|p| p == "tone Reply"), "{played:?}");
    assert!(!played.iter().any(|p| p == "tone Message"), "{played:?}");
    assert!(
        answer
            .announcement("Sam")
            .unwrap()
            .ends_with(" in Sam, replying to you, \"where are you\": on my way"),
        "{:?}",
        answer.announcement("Sam")
    );

    // Sam is away while Kim answers the answer; back on the same device,
    // the message caught up on still names what it answers.
    sam.send(Command::Quit);
    sam.wait(|e| matches!(e, Event::Closed(_))).await;
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "see you soon".into(),
        reply_to: Some(answer.id),
    });
    kim.wait(|e| text_of(e).as_deref() == Some("see you soon"))
        .await;
    let mut sam = Client::start_with(sam_login());
    sam.wait_say("1 new message in Kim").await;
    sam.send(Command::History(to_kim.clone()));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let last = items.last().unwrap();
    assert!(last.line().ends_with(": see you soon"), "{}", last.line());
    assert!(
        matches!(&last.reply.as_ref().unwrap().original, Original::Known { own: true, name, excerpt, .. } if name == "You" && excerpt == "on my way"),
        "{last:?}"
    );
    // The stored copy of Sam's own reply reads the same after the restart.
    let mine = items.iter().find(|i| i.own).unwrap();
    assert!(
        matches!(&mine.reply.as_ref().unwrap().original, Original::Known { id, own: false, .. } if *id == asked.id),
        "{mine:?}"
    );

    // Kim deletes the first message for everyone: on both devices the
    // answer stays, and now says that what it answers was deleted.
    kim.send(Command::History(to_sam.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let first = items
        .iter()
        .find(|i| i.own && i.seq > 0 && i.line().ends_with("where are you"))
        .expect("Kim's own, numbered by the server");
    kim.send(Command::DeleteItem {
        conversation: to_sam.clone(),
        id: first.id,
        everywhere: true,
    });
    for client in [&mut kim, &mut sam] {
        let changed = client
            .wait(|e| {
                text_of(e).as_deref() == Some("on my way")
                    && original_of(e) == Some(Original::Deleted)
            })
            .await;
        let Event::Item { item, live, .. } = changed else {
            unreachable!()
        };
        assert!(!live);
        assert!(
            item.line()
                .ends_with(", replying to a deleted message: on my way"),
            "{}",
            item.line()
        );
    }

    // Answering an item that is gone: said, and sent as a message of its
    // own, which names nothing.
    kim.send(Command::SendMessage {
        to: to_sam,
        text: "never mind".into(),
        reply_to: Some(first.id),
    });
    kim.wait_say("no longer on this computer").await;
    let plain = sam
        .wait(|e| text_of(e).as_deref() == Some("never mind"))
        .await;
    assert_eq!(original_of(&plain), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missed_turn_waits_and_plays_from_the_server() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let to_kim = Target::Contact("Kim".into());

    // Sam hears only Echo, so misses Kim's turn: once Sam's device says
    // so, as it may still be busy with what the contact brought.
    sam.send(Command::Solo(Some(echo())));
    sam.wait_say("Solo: only Echo is heard").await;
    let to_sam = Target::Contact("Sam".into());
    kim.send(Command::TalkStart(to_sam.clone()));
    kim.wait(|e| *e == talking(true, &to_sam)).await;
    // The server keeps a recording only after 500 ms of actual
    // floor time. Time spent waiting for a grant does not count.
    tokio::time::sleep(Duration::from_millis(800)).await;
    kim.send(Command::TalkStop);
    kim.wait(|e| *e == talking(false, &to_sam)).await;
    sam.wait(|e| matches!(e, Event::Missed(counts) if counts.iter().any(|(t, n)| *t == to_kim && *n == 1)))
        .await;
    assert!(!sam.played().iter().any(|p| p == "frame 1"));

    // Played from the server: downloaded, opened and heard.
    sam.send(Command::Solo(None));
    sam.send(Command::PlayMissed(to_kim.clone()));
    sam.wait_say("Downloading").await;
    sam.wait(|e| matches!(e, Event::Missed(counts) if counts.is_empty()))
        .await;
    let heard = sam.played();
    for frame in ["frame 1", "frame 2", "frame 3"] {
        assert!(heard.iter().any(|p| p == frame), "{heard:?}");
    }
    // Kept on the device, heard.
    sam.send(Command::History(to_kim));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    assert!(items.iter().any(|i| matches!(
        i.kind,
        hermod_core::history::ItemKind::Voice {
            heard: true,
            downloaded: true,
            ..
        }
    )));
}

/// Sam's phone and laptop, with Kim's conversation on both; the phone
/// is closed, as a phone often is, and has heard Kim before.
async fn sam_on_a_laptop_and_a_closed_phone(
    server: &str,
    dir: &Path,
) -> (Client, Client, std::path::PathBuf) {
    let mut kim = Client::logged_in(server, "Kim").await;
    let mut laptop = Client::with_keys(server, "Sam", &dir.join("laptop.db")).await;
    befriend(&mut kim, &mut laptop).await;
    let phone_store = dir.join("phone.db");
    let mut phone = link_new_device(server, "Sam", &mut laptop, Some(&phone_store)).await;
    let to_kim = Target::Contact("Kim".into());
    phone
        .wait_up_to(LOGIN_WAIT, |e| *e == Event::Secured(to_kim.clone()))
        .await;
    // Kim's device has the phone in the conversation's group: what Kim
    // says from now on opens on it.
    kim.send(Command::SendMessage {
        to: Target::Contact("Sam".into()),
        text: "hello both".into(),
        reply_to: None,
    });
    phone
        .wait_up_to(LOGIN_WAIT, |e| text_of(e).as_deref() == Some("hello both"))
        .await;
    laptop
        .wait(|e| text_of(e).as_deref() == Some("hello both"))
        .await;
    close(&mut phone).await;
    (kim, laptop, phone_store)
}

/// What the phone says and shows as it catches up, for `for_a_while`
/// after `first` matched.
async fn caught_up(
    phone: &mut Client,
    first: impl Fn(&Event) -> bool,
    for_a_while: Duration,
) -> (Event, Vec<Event>) {
    let found = phone.wait_up_to(LOGIN_WAIT, first).await;
    let mut after = Vec::new();
    let end = tokio::time::Instant::now() + for_a_while;
    while let Ok(Some(e)) = tokio::time::timeout_at(end, phone.events.recv()).await {
        after.push(e);
    }
    (found, after)
}

/// A voice message heard live on one of the account's devices is not
/// missed: the phone, connecting later, does not call it missed. The
/// laptop's read marks say it was heard.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_heard_on_another_device_is_not_missed_on_this_one() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let hub = RogueHub::before(&server).await;
    let (mut kim, mut laptop, phone_store) =
        sam_on_a_laptop_and_a_closed_phone(&hub.addr, dir.path()).await;
    let to_kim = Target::Contact("Kim".into());

    // Kim talks. Sam hears this numbered turn on the laptop, live.
    let seq = leave_voice(&mut kim, &Target::Contact("Sam".into())).await;
    laptop
        .wait(|e| {
            matches!(e, Event::Item { conversation, item, .. }
            if *conversation == to_kim && item.seq == seq
                && matches!(item.kind, hermod_core::history::ItemKind::Voice { heard: true, .. }))
        })
        .await;
    assert!(laptop.played().iter().any(|p| p == "frame 1"));
    // Observe the committed revision before letting the phone connect.
    let mut revisions = hub.mark_revisions("Sam");
    laptop.send(Command::Background(true));
    let Some(MarkRevision::Saved(version)) = tokio::time::timeout(WAIT, revisions.recv())
        .await
        .expect("the laptop did not save its read marks")
    else {
        panic!("expected the server to acknowledge the laptop's read marks")
    };
    assert!(version > 0);

    // On a separate connection, the phone loads exactly that revision.
    let phone_link = RogueHub::before(&server).await;
    let mut loaded = phone_link.mark_revisions("Sam");
    let mut phone = Client::with_keys(&phone_link.addr, "Sam", &phone_store).await;
    assert_eq!(
        tokio::time::timeout(WAIT, loaded.recv()).await.unwrap(),
        Some(MarkRevision::Loaded(version))
    );
    let stored = to_kim.clone();
    let (item, after) = caught_up(
        &mut phone,
        move |e| {
            matches!(e, Event::Item { conversation, item, .. }
                if *conversation == stored && item.seq == seq
                    && matches!(item.kind, hermod_core::history::ItemKind::Voice { .. }))
        },
        Duration::from_secs(2),
    )
    .await;
    let Event::Item { item, .. } = item else {
        unreachable!()
    };
    let said: Vec<&String> = after
        .iter()
        .filter_map(|e| match e {
            Event::Say(t) if t.contains("missed voice message") => Some(t),
            _ => None,
        })
        .collect();
    let counted: Vec<&Event> = after
        .iter()
        .filter(|e| matches!(e, Event::Missed(counts) if !counts.is_empty()))
        .collect();
    assert!(
        matches!(
            item.kind,
            hermod_core::history::ItemKind::Voice { heard: true, .. }
        ),
        "heard on the laptop, kept as missed on the phone: {:?}; said {said:?}; counted {counted:?}",
        item.kind
    );
    assert!(said.is_empty(), "{said:?}");
    assert!(counted.is_empty(), "{counted:?}");
}

fn unread_is(e: &Event, of: &Target, n: u32) -> bool {
    match e {
        Event::Unread(counts) => counts.iter().find(|(t, _)| t == of).map_or(0, |(_, c)| *c) == n,
        _ => false,
    }
}

fn missed_is(e: &Event, of: &Target, n: u32) -> bool {
    match e {
        Event::Missed(counts) => counts.iter().find(|(t, _)| t == of).map_or(0, |(_, c)| *c) == n,
        _ => false,
    }
}

/// What one device of the account reads, another connected follows at
/// once, in a read note, long before the read marks are next saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_note_takes_what_one_device_read_to_the_other_at_once() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut laptop = Client::with_keys(&server, "Sam", &dir.path().join("laptop.db")).await;
    befriend(&mut kim, &mut laptop).await;
    let mut phone = link_new_device(
        &server,
        "Sam",
        &mut laptop,
        Some(&dir.path().join("phone.db")),
    )
    .await;
    let to_kim = Target::Contact("Kim".into());
    let to_sam = Target::Contact("Sam".into());
    phone
        .wait_up_to(LOGIN_WAIT, |e| *e == Event::Secured(to_kim.clone()))
        .await;
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "read me once".into(),
        reply_to: None,
    });
    for device in [&mut phone, &mut laptop] {
        device
            .wait_up_to(LOGIN_WAIT, |e| {
                text_of(e).as_deref() == Some("read me once")
            })
            .await;
        let of = to_kim.clone();
        device.wait(move |e| unread_is(e, &of, 1)).await;
    }
    // Let the saves of what came settle, so only a note can be quick.
    tokio::time::sleep(Duration::from_secs(11)).await;

    let read_at = std::time::Instant::now();
    laptop.send(Command::Viewing(Some(to_kim.clone())));
    let of = to_kim.clone();
    phone.wait(move |e| unread_is(e, &of, 0)).await;
    // The marks are saved 10 seconds after reading; the note goes after 2.
    assert!(
        read_at.elapsed() < Duration::from_secs(8),
        "followed only after {:?}",
        read_at.elapsed()
    );
}

/// With read receipts on for both, a message of one's own that the
/// contact read ends its line with "read": at once while both are
/// connected, and from the receipt the server kept when the sender comes
/// back. Turned off, nobody's are shown.
#[tokio::test(flavor = "multi_thread")]
async fn read_receipts_show_on_your_message_when_the_contact_read_it() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let kim_store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&server, "Kim", &kim_store).await;
    let mut sam = Client::with_keys(&server, "Sam", &dir.path().join("sam.db")).await;
    befriend(&mut kim, &mut sam).await;
    let to_kim = Target::Contact("Kim".into());
    let to_sam = Target::Contact("Sam".into());
    for client in [&mut kim, &mut sam] {
        client.send(Command::SetReceipts(true));
        client.wait(|e| *e == Event::Receipts(true)).await;
    }
    let read = |text: &'static str| {
        move |e: &Event| {
            matches!(e, Event::Item { item, .. }
                if item.own && item.seen && item.line().ends_with(&format!(", read: {text}")))
        }
    };

    // Both connected.
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "read me".into(),
        reply_to: None,
    });
    sam.wait_up_to(LOGIN_WAIT, |e| text_of(e).as_deref() == Some("read me"))
        .await;
    sam.send(Command::Viewing(Some(to_kim.clone())));
    kim.wait(read("read me")).await;

    // Read while Kim is away, and Sam's app closes at once: the receipt
    // goes as it closes, and is kept for when Kim comes back.
    sam.send(Command::Viewing(None));
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "and me".into(),
        reply_to: None,
    });
    let Event::Item { item: received, .. } =
        sam.wait(|e| text_of(e).as_deref() == Some("and me")).await
    else {
        unreachable!()
    };
    let Event::Item { item: sent, .. } =
        kim.wait(|e| text_of(e).as_deref() == Some("and me")).await
    else {
        unreachable!()
    };
    assert!(sent.own && !received.own);
    assert_eq!(sent.uid, received.uid);
    assert_eq!(sent.at, received.at, "a receipt uses the signed send time");
    close(&mut kim).await;
    sam.send(Command::Viewing(Some(to_kim.clone())));
    let of = to_kim.clone();
    sam.wait(move |e| unread_is(e, &of, 0)).await;
    close(&mut sam).await;
    let mut kim = Client::with_keys(&server, "Kim", &kim_store).await;
    kim.wait_up_to(LOGIN_WAIT, read("and me")).await;

    // Off: none shown.
    kim.send(Command::SetReceipts(false));
    kim.wait(|e| {
        matches!(e, Event::Item { item, .. }
            if item.own && !item.seen && item.line().ends_with(": and me"))
    })
    .await;
}

/// What one device of the account hears, reads or marks, the other
/// follows while connected: missed and unread counts go on both. Mark
/// all can be undone, and a conversation marked unread is unread on both.
#[tokio::test(flavor = "multi_thread")]
async fn read_and_heard_follow_from_one_device_to_the_other() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut laptop = Client::with_keys(&server, "Sam", &dir.path().join("laptop.db")).await;
    befriend(&mut kim, &mut laptop).await;
    let mut phone = link_new_device(
        &server,
        "Sam",
        &mut laptop,
        Some(&dir.path().join("phone.db")),
    )
    .await;
    let to_kim = Target::Contact("Kim".into());
    let to_sam = Target::Contact("Sam".into());
    phone
        .wait_up_to(LOGIN_WAIT, |e| *e == Event::Secured(to_kim.clone()))
        .await;
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "hello both".into(),
        reply_to: None,
    });
    for device in [&mut phone, &mut laptop] {
        device
            .wait_up_to(LOGIN_WAIT, |e| text_of(e).as_deref() == Some("hello both"))
            .await;
        let of = to_kim.clone();
        device.wait(move |e| unread_is(e, &of, 1)).await;
    }

    // A second message finishes reading on the phone while the
    // first was interrupted. Both devices keep the first unread.
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "second line".into(),
        reply_to: None,
    });
    let mut finished = None;
    for device in [&mut laptop, &mut phone] {
        let Event::Item { item, .. } = device
            .wait_up_to(LOGIN_WAIT, |e| text_of(e).as_deref() == Some("second line"))
            .await
        else {
            unreachable!()
        };
        finished = Some(item.id);
        let of = to_kim.clone();
        device.wait(move |e| unread_is(e, &of, 2)).await;
    }
    phone.send(Command::ReadItem {
        conversation: to_kim.clone(),
        id: finished.unwrap(),
    });
    let of = to_kim.clone();
    phone.wait(move |e| unread_is(e, &of, 1)).await;
    phone.send(Command::Background(true));
    let of = to_kim.clone();
    laptop
        .wait_up_to(LOGIN_WAIT, move |e| unread_is(e, &of, 1))
        .await;

    // Read on the phone, it is read on the laptop.
    phone.send(Command::Viewing(Some(to_kim.clone())));
    let of = to_kim.clone();
    phone.wait(move |e| unread_is(e, &of, 0)).await;
    phone.send(Command::Viewing(None));
    phone.send(Command::Background(true));
    let of = to_kim.clone();
    laptop
        .wait_up_to(LOGIN_WAIT, move |e| unread_is(e, &of, 0))
        .await;

    // Heard live on the laptop, missed on the phone, which listens only
    // to Echo: the laptop says so, and the phone's count goes.
    phone.send(Command::Solo(Some(echo())));
    phone.wait_say("Solo: only Echo is heard").await;
    leave_voice(&mut kim, &to_sam).await;
    let of = to_kim.clone();
    phone.wait(move |e| missed_is(e, &of, 1)).await;
    laptop.send(Command::Background(true));
    let of = to_kim.clone();
    phone
        .wait_up_to(LOGIN_WAIT, move |e| missed_is(e, &of, 0))
        .await;

    // Mark all on the laptop: unread nowhere, and undone, unread again.
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "are you there".into(),
        reply_to: None,
    });
    let of = to_kim.clone();
    phone
        .wait_up_to(LOGIN_WAIT, move |e| unread_is(e, &of, 1))
        .await;
    let of = to_kim.clone();
    laptop
        .wait_up_to(LOGIN_WAIT, move |e| unread_is(e, &of, 1))
        .await;
    laptop.send(Command::MarkRead(None));
    laptop
        .wait_say("Marked as read and heard: 1 message in 1 conversation. You can undo this for 10 seconds.")
        .await;
    let of = to_kim.clone();
    phone
        .wait_up_to(LOGIN_WAIT, move |e| unread_is(e, &of, 0))
        .await;
    laptop.send(Command::UndoMark);
    laptop
        .wait_say("Undone: what was unread and missed is again.")
        .await;
    let of = to_kim.clone();
    phone
        .wait_up_to(LOGIN_WAIT, move |e| unread_is(e, &of, 1))
        .await;
    laptop.send(Command::MarkRead(Some(to_kim.clone())));
    let of = to_kim.clone();
    phone
        .wait_up_to(LOGIN_WAIT, move |e| unread_is(e, &of, 0))
        .await;
    laptop.send(Command::UndoMark);
    laptop.wait_say("Undone").await;
    tokio::time::sleep(Duration::from_secs(11)).await;
    laptop.send(Command::MarkRead(None));
    laptop.wait_say("Marked as read and heard").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    laptop.send(Command::MarkRead(None));
    laptop.wait_say("Nothing to mark.").await;

    // Marked unread on the phone: unread on the laptop again.
    phone.send(Command::MarkUnread {
        conversation: to_kim.clone(),
        id: None,
    });
    phone.wait_say("Kim marked as unread: 1 message.").await;
    let of = to_kim.clone();
    laptop
        .wait_up_to(LOGIN_WAIT, move |e| unread_is(e, &of, 1))
        .await;
}

/// What a device read while its save of the read marks was lost with
/// the connection reaches the account's other devices with the next one:
/// its unsaved marks are made again on top of the copy it loads.
#[tokio::test(flavor = "multi_thread")]
async fn a_mark_whose_save_was_lost_with_the_connection_is_saved_with_the_next() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let phone_store = dir.path().join("phone.db");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut laptop = Client::with_keys(&hub.addr, "Sam", &dir.path().join("laptop.db")).await;
    befriend(&mut kim, &mut laptop).await;
    let mut phone = link_new_device(&server, "Sam", &mut laptop, Some(&phone_store)).await;
    let to_kim = Target::Contact("Kim".into());
    let to_sam = Target::Contact("Sam".into());
    phone
        .wait_up_to(LOGIN_WAIT, |e| *e == Event::Secured(to_kim.clone()))
        .await;
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "hello both".into(),
        reply_to: None,
    });
    for device in [&mut phone, &mut laptop] {
        let of = to_kim.clone();
        device
            .wait_up_to(LOGIN_WAIT, move |e| unread_is(e, &of, 1))
            .await;
    }

    // The phone is away. Read on the laptop, whose save is lost as its
    // connection ends.
    close(&mut phone).await;
    hub.loses_marks_of("Sam");
    laptop.send(Command::MarkRead(None));
    laptop.wait_say("Marked as read and heard").await;
    laptop
        .wait_up_to(LOGIN_WAIT, |e| *e == Event::Reconnecting)
        .await;
    laptop
        .wait_up_to(
            LOGIN_WAIT,
            |e| matches!(e, Event::Say(t) if t == engine::RECONNECTED),
        )
        .await;

    // Back, the phone finds it read.
    let mut phone = Client::with_keys(&server, "Sam", &phone_store).await;
    let of = to_kim.clone();
    phone
        .wait_up_to(LOGIN_WAIT, move |e| unread_is(e, &of, 0))
        .await;
}

/// Two devices marking different conversations at the same moment: both
/// marks stay, on both devices, whichever save the server took first.
#[tokio::test(flavor = "multi_thread")]
async fn two_devices_marking_at_once_keep_both_marks() {
    let server = start_server_for_public_creation().await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut laptop = Client::with_keys(&server, "Sam", &dir.path().join("laptop.db")).await;
    befriend(&mut kim, &mut laptop).await;
    let den = share_channel(&mut kim, &mut laptop, "Den").await;
    let mut phone = link_new_device(
        &server,
        "Sam",
        &mut laptop,
        Some(&dir.path().join("phone.db")),
    )
    .await;
    let to_kim = Target::Contact("Kim".into());
    let (secured_kim, secured_den) = (to_kim.clone(), den.clone());
    phone
        .wait_all(&[
            &move |e| *e == Event::Secured(secured_kim.clone()),
            &move |e| *e == Event::Secured(secured_den.clone()),
        ])
        .await;
    for to in [Target::Contact("Sam".into()), den.clone()] {
        kim.send(Command::SendMessage {
            to,
            text: "news".into(),
            reply_to: None,
        });
    }
    let both = |e: &Event| matches!(e, Event::Unread(counts) if counts.len() == 2 && counts.iter().all(|(_, n)| *n == 1));
    phone.wait_up_to(LOGIN_WAIT, both).await;
    laptop.wait_up_to(LOGIN_WAIT, both).await;

    laptop.send(Command::MarkRead(Some(to_kim.clone())));
    phone.send(Command::MarkRead(Some(den.clone())));
    for device in [&mut laptop, &mut phone] {
        device
            .wait_up_to(
                LOGIN_WAIT,
                |e| matches!(e, Event::Unread(counts) if counts.is_empty()),
            )
            .await;
    }
}

/// A message this account wrote on another device is not news: the
/// phone, connecting later, keeps it and does not count it among the new
/// messages it says.
#[tokio::test(flavor = "multi_thread")]
async fn an_own_message_from_another_device_is_not_said_as_new() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (_kim, laptop, phone_store) = sam_on_a_laptop_and_a_closed_phone(&server, dir.path()).await;
    let to_kim = Target::Contact("Kim".into());

    laptop.send(Command::SendMessage {
        to: to_kim.clone(),
        text: "written on the laptop".into(),
        reply_to: None,
    });
    tokio::time::sleep(Duration::from_millis(800)).await;

    let mut phone = Client::with_keys(&server, "Sam", &phone_store).await;
    let (_, after) = caught_up(
        &mut phone,
        |e| text_of(e).as_deref() == Some("written on the laptop"),
        Duration::from_secs(2),
    )
    .await;
    let said: Vec<&String> = after
        .iter()
        .filter_map(|e| match e {
            Event::Say(t) if t.contains("new message") => Some(t),
            _ => None,
        })
        .collect();
    assert!(said.is_empty(), "{said:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_account_s_keys_open_in_one_app_at_a_time() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let kim_login = || Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store.clone()),
        keep_trying: false,
    };
    let mut kim = Client::start_with(kim_login());
    kim.wait_logged_in().await;
    // A second app on the same keys is turned away, and says why.
    let mut again = Client::start_with(kim_login());
    again
        .wait(|e| matches!(e, Event::Closed(why) if why.contains("open in another Hermod app")))
        .await;
    // Once the first has closed, the keys open again.
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    let mut kim = Client::start_with(kim_login());
    kim.wait_logged_in().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn logging_out_deletes_the_keys_when_the_server_ends_the_session() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    // Staying logged in: logging out revokes the saved login, and the
    // server then ends the session itself, before the app quits.
    let mut kim = Client::start_with(Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Test desktop".into()),
        key_store: Some(store.clone()),
        keep_trying: false,
    });
    kim.wait_logged_in().await;
    assert!(store.exists());
    kim.send(Command::Send(ClientMessage::ForgetDevice { device: None }));
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    assert!(!store.exists(), "keys deleted");
}

#[tokio::test(flavor = "multi_thread")]
async fn giving_back_a_temporary_login_keeps_the_keys() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::start_with(Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Test terminal".into()),
        key_store: Some(store.clone()),
        keep_trying: false,
    });
    // The token and the lists come in either order.
    let got = kim
        .wait_all(&[&|e| matches!(e, Event::DeviceToken(_)), &|e| {
            matches!(e, Event::Lists { .. })
        }])
        .await;
    let Some(Event::DeviceToken(token)) = got.into_iter().next() else {
        unreachable!()
    };
    kim.send(Command::GiveBackLogin);
    // The server says so and ends the session: what is said on the way
    // differs, the end does not.
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    assert!(store.exists(), "the keys stay");

    // The login itself is gone.
    let mut again = Client::start_with(Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Token(token),
        remember_as: None,
        key_store: None,
        keep_trying: false,
    });
    again
        .wait(|e| matches!(e, Event::LoginRefused(Refusal::Invalid)))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_login_answered_for_another_account_is_ended() {
    let server = start_server().await;
    // The server is for example.org; it is asked for an account elsewhere.
    let mut c = Client::start(&server, "Kim@example.net", PASSWORD);
    let event = c
        .wait(|e| matches!(e, Event::Connected { .. } | Event::Closed(_)))
        .await;
    assert!(matches!(event, Event::Closed(_)), "{event:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_contact_back_with_other_keys_is_a_key_change() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    kim.send(Command::SetVerified("Sam".into(), true));
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && c.verified)))
        .await;

    // Sam's room is closed (by Sam here; the server could say so of its
    // own accord), and Kim's list loses him.
    sam.send(Command::Remove(Target::Contact("Kim".into())));
    kim.wait_say("Sam removed you as a contact").await;
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.len() == 1))
        .await;

    // Then "Sam" comes back with other keys and adds Kim.
    let mut new_phone = Client::start(&server, "Sam", PASSWORD);
    new_phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await;
    new_phone.send(Command::StartOver);
    new_phone.confirm_key_review(false).await;
    new_phone.wait(|e| *e == Event::Linked).await;
    sam.wait(|e| matches!(e, Event::Closed(_))).await;
    new_phone.wait_logged_in().await;
    new_phone.send(Command::AddContact("Kim".into()));

    // Not taken on trust as someone new: held, as a verified contact's
    // changed keys are.
    assert_eq!(
        kim.wait(|e| matches!(e, Event::KeysChanged { .. })).await,
        Event::KeysChanged {
            contact: "Sam".into(),
            verified: true,
            channel: None,
        }
    );
    // Added back, Sam is still the verified Sam until Kim accepts the new
    // keys.
    kim.send(Command::AddContact("Sam".into()));
    kim.wait_say("Added Sam").await;
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && c.verified)))
        .await;
    kim.send(Command::AcceptKeys("Sam".into()));
    kim.wait_say("Accepted Sam's new keys").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_keys_never_go_to_or_come_from_a_contact_s_changed_keys() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    kim.send(Command::SetVerified("Sam".into(), true));
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && c.verified)))
        .await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    kim.wait(|e| *e == Event::Secured(Target::Channel("Den".into())))
        .await;

    // Sam starts over with new keys: the server could have done the same.
    let mut new_phone = Client::start(&server, "Sam", PASSWORD);
    new_phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await;
    new_phone.send(Command::StartOver);
    new_phone.confirm_key_review(false).await;
    new_phone.wait(|e| *e == Event::Linked).await;
    kim.wait(|e| matches!(e, Event::KeysChanged { .. })).await;

    // Kim's channel key does not go to keys she has not accepted.
    kim.send(Command::InviteToChannel {
        channel: "Den".into(),
        who: "Sam".into(),
    });
    kim.wait_say("Sam's keys are not the ones you accepted for them, so nothing was sent")
        .await;

    // Nor does an invitation signed with them reach her lists. To the new
    // device Kim is nobody it has checked, which it is told.
    let trap = Target::Channel("Trap".into());
    new_phone.send(Command::CreatePrivateChannel("Trap".into()));
    new_phone.wait(|e| *e == Event::Secured(trap.clone())).await;
    let invite = || Command::InviteToChannel {
        channel: "Trap".into(),
        who: "Kim".into(),
    };
    new_phone.send(invite());
    new_phone.wait_say("Looking up Kim").await;
    ask_until_looked_up(&mut new_phone, invite, "Kim is not in your contacts").await;
    kim.wait_say("A channel invite from Sam was signed with keys you have not accepted for them")
        .await;
}

// --- accounts from the app ------------------------------------------------

fn signup_login(server: &str, name: &str, invite: Option<String>) -> Login {
    Login {
        server: server.into(),
        username: name.into(),
        secret: Secret::Signup {
            password: PASSWORD.into(),
            invite,
            note: String::new(),
        },
        remember_as: Some("New phone".into()),
        key_store: None,
        keep_trying: false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_up_with_an_invitation_from_an_admin() {
    use hermod_proto::InviteRequest;
    let server = start_server().await;
    // Sign-ups are closed: no account without an invitation.
    let mut lee = Client::start_with(signup_login(&server, "Lee", None));
    lee.wait(|e| matches!(e, Event::Closed(why) if why.contains("closed")))
        .await;

    let mut root = Client::logged_in(&server, "Rae").await;
    root.send(Command::Send(ClientMessage::Invite {
        request: InviteRequest::Create {
            uses: None,
            days: None,
        },
    }));
    let Event::InviteCreated {
        code,
        link,
        invite,
        scripted,
    } = root
        .wait(|e| matches!(e, Event::InviteCreated { .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(invite.uses_left, 1);
    // Asked for here, not by a program through the control socket.
    assert!(!scripted);
    // The link is what the apps read when it is pasted.
    let Some(hermod_core::links::HermodLink::Invite(parsed)) =
        hermod_core::links::parse_link(&format!("<{link}>"))
    else {
        panic!("{link}")
    };
    assert_eq!(parsed.code, code);

    let mut lee = Client::start_with(signup_login(&server, "Lee", Some(code.clone())));
    lee.wait(|e| matches!(e, Event::DeviceToken(_))).await;
    let connected = lee.wait(|e| matches!(e, Event::Connected { .. })).await;
    assert!(matches!(connected, Event::Connected { name, .. } if name == "Lee"));
    // The new account sets up its keys like any first device.
    lee.wait_logged_in().await;

    // Used up.
    let mut max = Client::start_with(signup_login(&server, "Max", Some(code)));
    max.wait(|e| matches!(e, Event::Closed(why) if why.contains("invite is not valid")))
        .await;
    root.send(Command::Send(ClientMessage::Invite {
        request: InviteRequest::List,
    }));
    root.wait(|e| matches!(e, Event::Invites(list) if list.is_empty()))
        .await;

    // One a program asks for through the control socket is marked, so
    // the socket gives its code to that program alone; the next one asked
    // for here is not.
    let create = || {
        Command::Send(ClientMessage::Invite {
            request: InviteRequest::Create {
                uses: None,
                days: None,
            },
        })
    };
    root.send(Command::Scripted(Box::new(create())));
    root.wait(|e| matches!(e, Event::InviteCreated { scripted: true, .. }))
        .await;
    root.send(create());
    root.wait(|e| {
        matches!(
            e,
            Event::InviteCreated {
                scripted: false,
                ..
            }
        )
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keep_my_history_for_changes_on_every_device_within_the_servers_most() {
    let server = start_server().await;
    let mut laptop = Client::start(&server, "Kim", PASSWORD);
    // At login: the default, and the most the server keeps, said nowhere.
    let Event::Keep {
        keep,
        most,
        changed: false,
    } = laptop.wait(|e| matches!(e, Event::Keep { .. })).await
    else {
        panic!("a Keep said as a change at login")
    };
    assert_eq!(keep, Retention::ANY);
    assert!(most.text_days < u32::MAX, "{most:?}");
    laptop.wait_logged_in().await;
    let mut phone = Client::logged_in(&server, "Kim").await;

    // Each choice offered is within what the server keeps.
    let choices = hermod_core::engine::keep_choices(most);
    assert!(choices.iter().all(|c| engine::keeps_within(&c.keep, &most)));
    assert_eq!(choices.len(), 5, "the server keeps a month: every choice");
    let week = choices.iter().find(|c| c.word == "week").unwrap().keep;
    laptop.send(Command::SetKeep(week));
    for device in [&mut laptop, &mut phone] {
        device
            .wait(|e| matches!(e, Event::Keep { keep, changed: true, .. } if *keep == week))
            .await;
    }
    assert_eq!(
        hermod_core::engine::keep_changed(&week),
        "Keep on the server for is now: A week of messages, a day of voice."
    );

    // A day past the server's most is not sent.
    phone.send(Command::SetKeep(Retention {
        text_days: most.text_days + 1,
        ..Retention::ANY
    }));
    phone.wait_say("at most. Choose a shorter time").await;

    // A new login hears the setting as it is now.
    let mut desk = Client::start(&server, "Kim", PASSWORD);
    desk.wait(|e| matches!(e, Event::Keep { keep, changed: false, .. } if *keep == week))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_listed_and_the_password_changed_from_the_app() {
    let server = start_server().await;
    let remembered = |label: &str| Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some(label.into()),
        key_store: None,
        keep_trying: false,
    };
    let mut laptop = Client::start_with(remembered("Laptop"));
    let Event::DeviceToken(old) = laptop.wait(|e| matches!(e, Event::DeviceToken(_))).await else {
        unreachable!()
    };
    laptop.wait_logged_in().await;
    let mut phone = Client::start_with(remembered("Phone"));
    phone.wait(|e| matches!(e, Event::Connected { .. })).await;

    laptop.send(Command::Send(ClientMessage::ListDevices));
    let Event::Devices(devices) = laptop
        .wait(|e| matches!(e, Event::Devices(d) if d.len() == 2))
        .await
    else {
        unreachable!()
    };
    let here = devices.iter().find(|d| d.this_device).unwrap();
    assert_eq!(here.name, "Laptop");

    // A wrong current password is found out on this device.
    laptop.send(Command::ChangePassword {
        current: "not the password".into(),
        new: "another good password".into(),
    });
    laptop.wait_say("Current password is wrong").await;
    // Too short a new one is never sent.
    laptop.send(Command::ChangePassword {
        current: PASSWORD.into(),
        new: "short".into(),
    });
    laptop.wait_say("at least 8 characters").await;
    laptop.send(Command::ChangePassword {
        current: PASSWORD.into(),
        new: "another good password".into(),
    });
    let Event::DeviceToken(new) = laptop.wait(|e| matches!(e, Event::DeviceToken(_))).await else {
        unreachable!()
    };
    assert_ne!(new, old);
    laptop.wait(|e| matches!(e, Event::PasswordChanged)).await;
    // Every app says the same, from the event.
    assert_eq!(
        hermod_core::commands::event_lines(&Event::PasswordChanged, false),
        ["Password changed. Your other devices are logged out."]
    );
    phone.wait_say("password was changed").await;
    phone.wait(|e| matches!(e, Event::Closed(_))).await;
    laptop.send(Command::Send(ClientMessage::ListDevices));
    laptop
        .wait(|e| matches!(e, Event::Devices(d) if d.len() == 1 && d[0].this_device))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_login_says_plainly_when_the_server_has_no_web_pages() {
    let server =
        start_server_configured("example.org", false, false, "[web]\nenabled = false\n").await;
    let addr = server.to_string();
    let started = tokio::task::spawn_blocking(move || {
        hermod_core::oauth::BrowserLogin::start(&addr, "kim@example.org", "Test").map(|_| ())
    })
    .await
    .unwrap();
    let error = format!("{:#}", started.unwrap_err());
    assert!(error.contains(hermod_core::oauth::NO_WEB_LOGIN), "{error}");
}

// --- second factors ---------------------------------------------------------

/// The authenticator app a person sets up with the secret shown.
fn authenticator(secret: &str) -> totp_rs::Totp {
    let secret = totp_rs::Secret::try_from_base32(secret.replace(' ', "")).unwrap();
    totp_rs::Builder::new().with_secret(secret).build().unwrap()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn security(request: hermod_proto::SecurityRequest) -> Command {
    Command::Send(ClientMessage::Security { request })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_factor_is_asked_for_at_login() {
    use hermod_proto::{SecurityEvent, SecurityRequest};
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;

    // Turned on from the app: the secret comes as text.
    kim.send(security(SecurityRequest::TotpStart));
    let Event::Security(SecurityEvent::TotpSetup { secret, uri }) = kim
        .wait(|e| matches!(e, Event::Security(SecurityEvent::TotpSetup { .. })))
        .await
    else {
        unreachable!()
    };
    assert!(uri.starts_with("otpauth://totp/"), "{uri}");
    let app = authenticator(&secret);
    let t = now();
    kim.send(security(SecurityRequest::TotpConfirm {
        code: app.generate(t).to_string(),
    }));
    let Event::Security(SecurityEvent::BackupCodes { codes }) = kim
        .wait(|e| matches!(e, Event::Security(SecurityEvent::BackupCodes { .. })))
        .await
    else {
        unreachable!()
    };
    kim.wait(|e| matches!(e, Event::Security(SecurityEvent::Status { status }) if status.totp))
        .await;

    // The password alone is not enough now: a code is asked for, and a
    // wrong one asked for again, with why.
    let mut again = Client::start(&server, "Kim", PASSWORD);
    let asked = again
        .wait(|e| matches!(e, Event::SecondFactorNeeded { .. }))
        .await;
    assert_eq!(
        asked,
        Event::SecondFactorNeeded {
            totp: true,
            problem: None
        }
    );
    again.send(Command::SetTalkMode(engine::TalkMode::LastHeard));
    again.send(Command::SecondFactor(
        app.generate(t + 600).to_string().into(),
    ));
    again
        .wait(|e| {
            matches!(
                e,
                Event::SecondFactorNeeded {
                    problem: Some(_),
                    ..
                }
            )
        })
        .await;
    // The next step's code works (a clock a little ahead).
    again.send(Command::SecondFactor(
        app.generate(t + 30).to_string().into(),
    ));
    let restored = std::cell::Cell::new(false);
    again
        .wait(|e| {
            if matches!(
                e,
                Event::TalkTargets {
                    mode: engine::TalkMode::LastHeard,
                    ..
                }
            ) {
                restored.set(true);
            }
            matches!(e, Event::Connected { .. })
        })
        .await;
    assert!(
        restored.get(),
        "the setting sent during the code prompt was dropped"
    );

    // A backup code works once.
    let mut third = Client::start(&server, "Kim", PASSWORD);
    third
        .wait(|e| matches!(e, Event::SecondFactorNeeded { .. }))
        .await;
    third.send(Command::SecondFactor(codes[0].clone().into()));
    third.wait(|e| matches!(e, Event::Connected { .. })).await;
    let mut fourth = Client::start(&server, "Kim", PASSWORD);
    fourth
        .wait(|e| matches!(e, Event::SecondFactorNeeded { .. }))
        .await;
    fourth.send(Command::SecondFactor(codes[0].clone().into()));
    fourth
        .wait(|e| {
            matches!(
                e,
                Event::SecondFactorNeeded {
                    problem: Some(_),
                    ..
                }
            )
        })
        .await;
    // Giving up ends the login quietly.
    fourth.send(Command::Quit);
    let closed = fourth.wait(|e| matches!(e, Event::Closed(_))).await;
    assert_eq!(closed, Event::Closed("Login canceled.".into()));

    // A wrong password is found out here, before any code.
    let mut wrong = Client::start(&server, "Kim", "not the password");
    wrong
        .wait(|e| *e == Event::LoginRefused(engine::Refusal::Invalid))
        .await;

    // Turned off with a backup code: the password alone again.
    kim.send(security(SecurityRequest::TotpOff {
        code: codes[1].clone(),
    }));
    kim.wait(|e| matches!(e, Event::Security(SecurityEvent::Status { status }) if !status.totp))
        .await;
    let mut fifth = Client::start(&server, "Kim", PASSWORD);
    fifth.wait(|e| matches!(e, Event::Connected { .. })).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_up_sets_the_password_with_opaque() {
    let server = start_server_configured("example.org", false, false, "").await;
    // Sign-ups are closed by default; Rae opens them.
    let mut root = Client::logged_in(&server, "Rae").await;
    root.send(Command::Send(ClientMessage::Admin(
        hermod_proto::AdminRequest::SetSettings {
            change: hermod_proto::SettingsChange {
                signups: Some(hermod_proto::SignupMode::Open),
                ..Default::default()
            },
        },
    )));
    root.wait(|e| matches!(e, Event::Admin { settings, .. } if settings.signups == hermod_proto::SignupMode::Open))
        .await;
    let signup = |password: &str| Login {
        server: server.to_string(),
        username: "Lee".into(),
        secret: Secret::Signup {
            password: password.into(),
            invite: None,
            note: String::new(),
        },
        remember_as: None,
        key_store: None,
        keep_trying: false,
    };
    // Too short: never sent.
    let mut short = Client::start_with(signup("short"));
    let closed = short.wait(|e| matches!(e, Event::Closed(_))).await;
    assert!(
        matches!(&closed, Event::Closed(why) if why.contains("at least 8")),
        "{closed:?}"
    );
    let mut lee = Client::start_with(signup("lee's long password"));
    lee.wait(|e| matches!(e, Event::Connected { .. })).await;
    let mut back = Client::start(&server, "Lee", "lee's long password");
    back.wait(|e| matches!(e, Event::Connected { .. })).await;
}

// --- people: profiles, invisible, who can hear, settings -------------------

/// A contact's row in the lists, once it matches `want`.
async fn contact_row(
    client: &mut Client,
    name: &str,
    want: impl Fn(&hermod_proto::ContactInfo) -> bool,
) -> hermod_proto::ContactInfo {
    let (_, contacts) = client
        .wait_lists(|_, contacts| contacts.iter().any(|c| c.name == name && want(c)))
        .await;
    contacts.into_iter().find(|c| c.name == name).unwrap()
}

/// A channel's row in the lists, once it matches `want`.
async fn channel_row(
    client: &mut Client,
    name: &str,
    want: impl Fn(&hermod_proto::ChannelInfo) -> bool,
) -> hermod_proto::ChannelInfo {
    let (channels, _) = client
        .wait_lists(|channels, _| channels.iter().any(|c| c.name == name && want(c)))
        .await;
    channels.into_iter().find(|c| c.name == name).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn display_names_and_status_messages_reach_contacts_sealed() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    kim.send(Command::SetDisplayName("Kim Lee".into()));
    kim.wait(|e| {
        *e == Event::OwnProfile {
            display_name: "Kim Lee".into(),
        }
    })
    .await;
    befriend(&mut kim, &mut sam).await;

    // The key came with Kim's invitation; the sealed profile from the
    // directory.
    let row = contact_row(&mut sam, "Kim", |c| c.display_name.is_some()).await;
    assert_eq!(row.display_name.as_deref(), Some("Kim Lee"));

    // A new status message is a new version of the profile: the presence
    // note says so, and Sam fetches it.
    kim.send(Command::SetStatus(Status {
        availability: Availability::Away,
        message: "at lunch".into(),
    }));
    let row = contact_row(&mut sam, "Kim", |c| c.status.message == "at lunch").await;
    assert_eq!(row.status.availability, Availability::Away);

    // So is a new name; and messages are signed with it.
    kim.send(Command::SetDisplayName("Kimberly".into()));
    contact_row(&mut sam, "Kim", |c| {
        c.display_name.as_deref() == Some("Kimberly")
    })
    .await;
    kim.send(Command::SendMessage {
        to: Target::Contact("Sam".into()),
        text: "hello".into(),
        reply_to: None,
    });
    let got = sam
        .wait(|e| matches!(e, Event::Item { live: true, .. }) && text_of(e).is_some())
        .await;
    let Event::Item { item, .. } = got else {
        unreachable!()
    };
    assert_eq!(item.name, "Kimberly");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invisible_contact_looks_offline_but_can_still_hear() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    share_channel(&mut kim, &mut sam, "Testers").await;
    channel_row(&mut kim, "Testers", |c| c.can_hear == 1 && c.online == 1).await;

    sam.send(Command::SetStatus(Status {
        availability: Availability::Invisible,
        message: "secret".into(),
    }));
    sam.wait_say("The server still knows you are connected")
        .await;
    kim.wait_say("Sam is offline").await;
    let testers = channel_row(&mut kim, "Testers", |c| c.online == 0).await;
    // Still in the group, so still counted among those who can hear.
    assert_eq!(testers.can_hear, 1);
    let row = contact_row(&mut kim, "Sam", |c| !c.online).await;
    assert!(!row.online && row.can_hear);
    assert_eq!(row.status, Status::default());

    // Who can hear lists Sam all the same.
    kim.send(Command::WhoCanHear(Target::Channel("Testers".into())));
    let got = kim.wait(|e| matches!(e, Event::Audience { .. })).await;
    let Event::Audience {
        hearers, online, ..
    } = got
    else {
        unreachable!()
    };
    assert_eq!(online, 0);
    assert_eq!(hearers.len(), 1);
    assert_eq!(hearers[0].address, "sam@example.org");
    assert!(!hearers[0].online && !hearers[0].verified);

    // Back again: shown online at once.
    sam.send(Command::SetStatus(Status::default()));
    kim.wait_say("Sam is online").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn joins_and_leaves_are_told_from_the_group() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    kim.send(Command::CreateChannel("Testers".into()));
    kim.wait(|e| *e == Event::Secured(Target::Channel("Testers".into())))
        .await;
    sam.send(Command::AddChannel("testers".into()));
    kim.wait_say("Sam joined Testers").await;
    sam.wait(|e| *e == Event::Secured(Target::Channel("Testers".into())))
        .await;
    sam.wait_online("Testers", 1).await;

    // Said as a turn starts.
    kim.send(Command::TalkStart(Target::Channel("Testers".into())));
    kim.wait_say("To Testers, 1 can hear").await;
    kim.send(Command::TalkStop);
    // The turn is done once it is kept in the history: until then,
    // pressing again is refused.
    kim.wait(|e| matches!(e, Event::Item { item, .. } if item.own))
        .await;
    // And not, when the setting says not to.
    kim.send(Command::SayListeners(false));
    kim.send(Command::TalkStart(Target::Channel("Testers".into())));
    kim.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.starts_with("To Testers")),
            "said who can hear with the setting off"
        );
        matches!(e, Event::Talking { on: true, .. })
    })
    .await;
    kim.send(Command::TalkStop);

    // A ban takes Sam's device out of the group: that is when he left.
    kim.send(Command::Moderate {
        channel: "Testers".into(),
        what: Moderate::Ban("Sam".into()),
    });
    kim.wait_say("Sam left Testers").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newcomer_waits_for_the_list_and_never_starts_a_late_microphone() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let club = Target::Channel("Book club".into());
    kim.send(Command::CreatePrivateChannel("Book club".into()));
    kim.wait(|e| *e == Event::Secured(club.clone())).await;
    hub.holds_lookups_to("Kim");
    join_with_link(&mut kim, &mut sam, "Book club").await;
    hub_reaches("waiting for the new device list", || hub.lookups_held() > 0).await;
    kim.wait_say("Checking a new device in Book club.").await;
    for _ in 0..2 {
        kim.send(Command::TalkStart(club.clone()));
        let answer = kim.wait(is_talking).await;
        assert_eq!(answer, talking(false, &club));
        kim.send(Command::TalkStop);
    }
    assert_eq!(kim.last_talk(), None);
    kim.send(Command::SendMessage {
        to: club.clone(),
        text: "After verification".into(),
        reply_to: None,
    });
    kim.wait_say("Waiting to send to Book club").await;
    hub.lets_lookups_go();
    kim.wait_say("Book club is ready again.").await;
    kim.wait_say("Sent your waiting message to Book club.")
        .await;
    sam.wait(|e| {
        matches!(e, Event::Item { live: true, .. })
            && text_of(e).as_deref() == Some("After verification")
    })
    .await;
    assert_eq!(
        kim.earlier()
            .iter()
            .filter(|s| s.contains("Checking a new device in Book club"))
            .count(),
        1
    );
    assert_eq!(kim.last_talk(), None);
    kim.send(Command::TalkStart(club.clone()));
    assert_eq!(kim.wait(is_talking).await, talking(true, &club));
    kim.send(Command::TalkStop);
}

/// Kim makes the private channel Den and Sam joins it by link: the
/// two are not contacts. Each has spoken there once, so only what comes
/// after is warned of.
async fn den_without_contacts(kim: &mut Client, sam: &mut Client) -> Target {
    let den = Target::Channel("Den".into());
    kim.send(Command::CreatePrivateChannel("Den".into()));
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    let (link, _) = invite_link(kim, "Den", engine::LinkTerms::default()).await;
    sam.send(Command::JoinLink(link));
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    kim.wait_online("Den", 1).await;
    sam.wait_online("Den", 1).await;
    for (client, peer) in [(true, "Kim done"), (false, "Sam done")] {
        let (client, other) = if client {
            (&mut *kim, &mut *sam)
        } else {
            (&mut *sam, &mut *kim)
        };
        client.send(Command::TalkStart(den.clone()));
        let first = client
            .wait(|e| matches!(e, Event::Warning(_)) || *e == talking(true, &den))
            .await;
        if matches!(first, Event::Warning(_)) {
            client.send(Command::TalkStart(den.clone()));
            client.wait(|e| *e == talking(true, &den)).await;
        }
        client.send(Command::TalkStop);
        client.wait(|e| *e == talking(false, &den)).await;
        other.wait_say(peer).await;
    }
    den
}

/// The old private place belongs to the retired identity. A new
/// signed invitation admits the replacement without overriding pins.
async fn sam_again_in_den(kim: &mut Client, sam: &mut Client) {
    sam.send(Command::ChangeKeys);
    sam.confirm_key_review(true).await;
    sam.wait_say("Your keys changed.").await;
    let (link, _) = invite_link(kim, "Den", engine::LinkTerms::default()).await;
    sam.send(Command::JoinLink(link));
    sam.wait(|e| *e == Event::Secured(Target::Channel("Den".into())))
        .await;
}

/// A channel member who is not a contact has their identity key pinned
/// in the saved lists. A server can publish a new key for an account it
/// hosts and come into the channel as them ([`sam_again_in_den`]).
/// Before, nothing was said: the directory's word was taken as it came.
/// Now Kim hears that Sam's keys changed in Den, and is warned before she
/// next talks there.
#[tokio::test(flavor = "multi_thread")]
async fn a_channel_members_new_keys_are_said_and_warned_of_before_talking() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let den = den_without_contacts(&mut kim, &mut sam).await;

    sam_again_in_den(&mut kim, &mut sam).await;
    kim.wait_say(
        "Sam's keys changed in Den, perhaps because they set up the app again. Compare safety words with them if you want to be sure.",
    )
    .await;
    let Event::KeysChanged {
        contact,
        verified,
        channel,
    } = kim.wait(|e| matches!(e, Event::KeysChanged { .. })).await
    else {
        unreachable!()
    };
    assert!(contact.eq_ignore_ascii_case("sam@example.org"), "{contact}");
    assert!(!verified);
    assert_eq!(channel.as_deref(), Some("Den"));

    // The device under the new keys is in the group.
    kim.wait_online("Den", 1).await;
    kim.send(Command::TalkStart(den.clone()));
    let Event::Warning(text) = kim.wait(|e| matches!(e, Event::Warning(_))).await else {
        unreachable!()
    };
    assert!(
        text.starts_with("Before you talk in Den: The keys of Sam (sam@example.org) changed since you last spoke there."),
        "{text}"
    );
    // Told once: the next press talks.
    kim.send(Command::TalkStart(den.clone()));
    kim.wait(|e| *e == talking(true, &den)).await;
    kim.send(Command::TalkStop);
}

/// A member verified from Who can hear, with no contact between them, is
/// held to the keys verified: their audio is held, and nothing is said
/// in the channel, until the new keys are accepted.
#[tokio::test(flavor = "multi_thread")]
async fn a_verified_channel_members_new_keys_are_held_until_accepted() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let den = den_without_contacts(&mut kim, &mut sam).await;

    kim.send(Command::SafetyWords("sam@example.org".into()));
    let Event::SafetyWords { member, words, .. } =
        kim.wait(|e| matches!(e, Event::SafetyWords { .. })).await
    else {
        unreachable!()
    };
    assert!(member);
    assert_eq!(words.len(), 2);
    kim.send(Command::SetVerified("sam@example.org".into(), true));
    kim.wait_say("Marked Sam as verified.").await;
    kim.send(Command::WhoCanHear(den.clone()));
    kim.wait(|e| matches!(e, Event::Audience { hearers, .. } if hearers.iter().any(|h| h.address == "sam@example.org" && h.verified)))
        .await;

    sam_again_in_den(&mut kim, &mut sam).await;
    kim.wait(
        |e| matches!(e, Event::KeysChanged { verified: true, channel: Some(c), .. } if c == "Den"),
    )
    .await;
    kim.send(Command::TalkStart(den.clone()));
    kim.wait_say("Sam's keys changed since you verified them. Verify or accept the new keys before talking in Den.")
        .await;

    kim.send(Command::AcceptKeys("sam@example.org".into()));
    kim.wait_say("Accepted Sam's new keys.").await;
    kim.wait_online("Den", 1).await;
    kim.send(Command::TalkStart(den.clone()));
    let first = kim
        .wait(|e| matches!(e, Event::Warning(_)) || *e == talking(true, &den))
        .await;
    if matches!(first, Event::Warning(_)) {
        kim.send(Command::TalkStart(den.clone()));
        kim.wait(|e| *e == talking(true, &den)).await;
    }
    sam.wait_say("Kim talking in Den").await;
    kim.send(Command::TalkStop);
}

/// An account that changed its keys comes back into its own private
/// channel with no new link, and stays: before, a member's device took
/// a device under the new keys for a newcomer with no ticket, and took
/// it out again.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_that_changed_its_keys_comes_back_into_its_invite_only_channel() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let den = den_without_contacts(&mut kim, &mut sam).await;

    sam_again_in_den(&mut kim, &mut sam).await;
    kim.wait(|e| matches!(e, Event::KeysChanged { channel: Some(c), .. } if c == "Den"))
        .await;
    // Kim's device keeps Sam's in the group: Sam hears Kim, and Kim
    // hears Sam.
    kim.wait_online("Den", 1).await;
    talk_heard(&mut kim, &mut sam, &den, "Kim talking in Den").await;
    talk_heard(&mut sam, &mut kim, &den, "Sam talking in Den").await;
}

/// `talker` talks in `to`, past a warning if one comes first, until
/// `hearer` says `says`.
async fn talk_heard(talker: &mut Client, hearer: &mut Client, to: &Target, says: &str) {
    talker.send(Command::TalkStart(to.clone()));
    let first = talker
        .wait(|e| matches!(e, Event::Warning(_)) || *e == talking(true, to))
        .await;
    if matches!(first, Event::Warning(_)) {
        talker.send(Command::TalkStart(to.clone()));
        talker.wait(|e| *e == talking(true, to)).await;
    }
    talker.wait_say("can hear").await;
    hearer.wait_say(says).await;
    talker.send(Command::TalkStop);
    talker.wait(|e| *e == talking(false, to)).await;
    // The turn is over on the server once the hearer has it whole.
    hearer
        .wait(|e| matches!(e, Event::Item { item, .. } if !item.own))
        .await;
}

/// The newest device list seen of a channel member is kept in the saved
/// lists. Here the server ([`RogueHub`]) hands Kim's device, after a
/// restart, the first list of Sam's devices it saw, from before Sam
/// linked a phone. Before, the newest version was kept in memory only for
/// anyone not a contact, so after a restart the older list was taken.
/// The old answer's key log proof is of an older head than the one Kim's
/// device kept in the saved lists, so the log looks to it as if it went
/// back: it says so, and looks Sam up again from no head. The hub hands
/// the old answer again, which has no start of the log to check from, so
/// the lookup fails. Either way the older list is not taken.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_restart_a_channel_members_older_device_list_is_refused() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let _ = den_without_contacts(&mut kim, &mut sam).await;

    // Sam links a phone, which joins Den: Kim looks Sam up again and
    // sees the newer list.
    let mut phone = Client::start(&hub.addr, "Sam", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    sam.wait(|e| *e == Event::LinkRequested).await;
    sam.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    phone
        .wait(|e| *e == Event::Secured(Target::Channel("Den".into())))
        .await;
    // Sam's first list had one device, the phone's has two. Kim's
    // device holds a message to Den while a member's device does not
    // check out, so the phone hearing it means Kim's took the newer list
    // in.
    kim.wait(|_| hub.list_handed("Kim", "Sam") >= 2).await;
    send_when_taken(&mut kim, &Target::Channel("Den".into()), "hello, phone").await;
    phone
        .wait_up_to(Duration::from_secs(30), |e| {
            matches!(e, Event::Item { item, .. } if !item.own && text_of(e).as_deref() == Some("hello, phone"))
        })
        .await;
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;

    hub.hands_old_entry_of("Sam");
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    kim.wait_say("example.org's key log changed its past").await;
    kim.wait_say("Could not check Sam's keys against example.org's key log")
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_are_kept_in_the_vault_and_come_back() {
    let server = start_server_for_public_creation().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let login = || Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store.clone()),
        keep_trying: false,
    };
    let mut kim = Client::start_with(login());
    kim.wait_logged_in().await;
    let lobby = Target::Channel("Lobby".into());
    kim.send(Command::CreateChannel("Lobby".into()));
    kim.wait(|e| *e == Event::Secured(lobby.clone())).await;
    kim.send(Command::SetDisplayName("Kim Lee".into()));
    kim.send(Command::SetMuted(lobby.clone(), true));
    kim.send(Command::SetReadAloud(lobby.clone(), Some(false)));
    channel_row(&mut kim, "Lobby", |c| {
        c.muted && c.read_aloud == Some(false)
    })
    .await;
    // Quitting waits for the vault to be saved.
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;

    let mut kim = Client::start_with(login());
    kim.wait_all(&[
        &|e| *e == Event::OwnProfile {
            display_name: "Kim Lee".into(),
        },
        &|e| {
            matches!(e, Event::Lists { channels, .. }
                if channels.iter().any(|c| c.name == "Lobby" && c.muted && c.read_aloud == Some(false)))
        },
    ])
    .await;
    // Back to following the app's setting.
    kim.send(Command::SetReadAloud(lobby.clone(), None));
    kim.send(Command::SetMuted(lobby, false));
    channel_row(&mut kim, "Lobby", |c| !c.muted && c.read_aloud.is_none()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_muted_contact_makes_no_sound() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let to_kim = Target::Contact("Kim".into());
    sam.send(Command::SetMuted(to_kim.clone(), true));
    contact_row(&mut sam, "Kim", |c| c.muted).await;
    kim.send(Command::SendMessage {
        to: Target::Contact("Sam".into()),
        text: "quiet please".into(),
        reply_to: None,
    });
    sam.wait(|e| matches!(e, Event::Item { live: true, .. }) && text_of(e).is_some())
        .await;
    kim.send(Command::Nudge(Target::Contact("Sam".into())));
    kim.send(Command::SendMessage {
        to: Target::Contact("Sam".into()),
        text: "after the nudge".into(),
        reply_to: None,
    });
    // Kept, but no tone and nothing said.
    sam.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.contains("nudged you")),
            "a muted nudge was spoken"
        );
        assert!(
            !matches!(e, Event::Nudged { .. }),
            "a muted nudge was shown"
        );
        text_of(e).as_deref() == Some("after the nudge")
    })
    .await;
    let played = sam.played();
    assert!(
        !played
            .iter()
            .any(|p| p == "tone Message" || p == "tone Nudge"),
        "{played:?}"
    );
}

/// A session's event that says the connection is back.
fn is_resumed(e: &Event) -> bool {
    matches!(e, Event::Connected { resumed: true, .. })
}

/// As server staff, a report's number stays its own while the app
/// runs, when the connection is lost and made again too: `server
/// suspend #2` or `server resolve 2`, typed after a pause, acts on the
/// report that was number 2 when it was read out, and on no other.
#[tokio::test(flavor = "multi_thread")]
async fn a_reports_number_stays_its_own_when_the_connection_comes_back() {
    use hermod_core::engine::{ReportAct, ReportRequest, ReportWho};
    let mut server = start_server_with("example.org", false, false).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let _bo = Client::logged_in(&server, "Bo").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut root = Client::start(&server, "Rae", PASSWORD);
    root.wait(|e| matches!(e, Event::Admin { .. })).await;
    // One report each: a new account may send few in a row.
    for (from, who) in [(&mut sam, "Kim"), (&mut kim, "Bo")] {
        review_and_send(
            from,
            ReportRequest {
                note: format!("About {who}."),
                ..ReportRequest::about(ReportWho::Person(who.into()), None)
            },
        )
        .await;
        from.wait_say("Report sent to").await;
    }
    // What Rae's app is told: the open reports by id, each with the
    // number this device gave it.
    async fn open(root: &mut Client, count: usize) -> Vec<(String, u32)> {
        let Event::Admin {
            reports,
            report_numbers,
            ..
        } = root
            .wait(|e| matches!(e, Event::Admin { reports, .. } if reports.len() == count))
            .await
        else {
            unreachable!()
        };
        reports
            .into_iter()
            .map(|r| r.id)
            .zip(report_numbers)
            .collect()
    }
    let both = open(&mut root, 2).await;
    assert_eq!([both[0].1, both[1].1], [1, 2]);
    let second = both[1].clone();
    // The first is deleted: the second keeps its number.
    root.send(Command::StaffReport {
        number: 1,
        act: ReportAct::Delete,
    });
    assert_eq!(open(&mut root, 1).await, std::slice::from_ref(&second));

    // The connection is lost and comes back. The report that is left is
    // still number 2, and number 1 is no report.
    server.kill();
    root.wait(|e| *e == Event::Reconnecting).await;
    server.start_again().await;
    root.wait(is_resumed).await;
    assert_eq!(open(&mut root, 1).await, [second]);
    root.send(Command::StaffReport {
        number: 1,
        act: ReportAct::Delete,
    });
    root.wait_say("There is no report 1 waiting.").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_carries_on_when_the_server_comes_back() {
    // Over the WebSocket, where a server that is gone shows at once: QUIC
    // takes its idle time to tell.
    let mut server = start_server_with("example.org", false, false).await;
    server.run(&["user", "make-admin", "Kim"], "");
    let dir = tempfile::tempdir().unwrap();
    // Neither asked to stay logged in: the login to come back with is
    // kept in memory only.
    let mut kim = Client::with_keys(&server, "Kim", &dir.path().join("kim.db")).await;
    let mut sam = Client::with_keys(&server, "Sam", &dir.path().join("sam.db")).await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;

    // The server goes without a word, as in a crash or a power cut.
    server.kill();
    for client in [&mut kim, &mut sam] {
        client.wait(|e| *e == Event::Reconnecting).await;
        client.wait_say(engine::CONNECTION_LOST).await;
    }
    // Meanwhile talking is refused at once, out loud.
    kim.send(Command::TalkStart(lobby.clone()));
    assert_eq!(kim.wait(is_talking).await, talking(false, &lobby));
    kim.wait_say(engine::NOT_CONNECTED).await;
    // Long enough for more than one try.
    tokio::time::sleep(Duration::from_millis(2500)).await;

    server.start_again().await;
    for client in [&mut kim, &mut sam] {
        // Said once, however many tries it took; never a login to save.
        client
            .wait(|e| {
                assert!(
                    !matches!(e, Event::Say(t) if t == engine::CONNECTION_LOST),
                    "the lost connection was said again"
                );
                assert!(!matches!(e, Event::Reconnecting), "said again: {e:?}");
                assert!(!matches!(e, Event::DeviceToken(_)), "a login to save");
                assert!(!matches!(e, Event::Closed(_)), "the session ended: {e:?}");
                matches!(e, Event::Say(t) if t == engine::RECONNECTED)
            })
            .await;
        client.wait(is_resumed).await;
    }
    assert!(kim.played().iter().any(|p| p == "tone ConnectionLost"));
    // Back, it sounds as coming back, not as a new login.
    assert!(kim.played().iter().any(|p| p == "tone Reconnected"));

    // The channel is joined again and its keys still fit: talk works.
    kim.wait_online("Lobby", 1).await;
    sam.wait_online("Lobby", 1).await;
    let before = sam.played().len();
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    release_after_grant(&mut kim, &lobby).await;
    sam.wait_say("Kim done").await;
    let heard = sam.played()[before..].to_vec();
    for frame in ["frame 1", "frame 2", "frame 3"] {
        assert!(heard.iter().any(|p| p == frame), "{heard:?}");
    }
    // And the other way.
    sam.send(Command::TalkStart(lobby));
    kim.wait_say("Sam talking in Lobby").await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_server_stopped_on_purpose_is_waited_for() {
    let mut server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::with_keys(&server, "Kim", &dir.path().join("kim.db")).await;
    kim.send(Command::TalkStart(echo()));
    kim.wait(|e| *e == talking(true, &echo())).await;

    // The server says it is restarting, ends the turn and closes. The
    // app's wait starts no sooner than this, whenever its events reach
    // the test.
    let lost = std::time::Instant::now();
    server.stop();
    kim.wait(|e| *e == talking(false, &echo())).await;
    kim.wait(|e| *e == Event::Reconnecting).await;
    server.start_again().await;
    kim.wait(is_resumed).await;
    // Not before the second the server said it would take, and the first
    // pause after it.
    assert!(
        lost.elapsed() >= Duration::from_secs(2),
        "{:?}",
        lost.elapsed()
    );
    kim.send(Command::TalkStart(echo()));
    kim.wait(|e| *e == talking(true, &echo())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_login_ended_meanwhile_is_not_tried_again() {
    let mut server = start_server_with("example.org", false, false).await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::start_with(Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Test desktop".into()),
        key_store: Some(dir.path().join("kim.db")),
        keep_trying: false,
    });
    kim.wait_logged_in().await;

    // While the server is down, the account's devices are logged out.
    server.kill();
    kim.wait(|e| *e == Event::Reconnecting).await;
    server.run(&["user", "logout", "Kim", "--everywhere"], "");
    server.start_again().await;

    // The kept login is refused for good: back to the login page, with
    // the saved login to be forgotten, and no more tries. That is once
    // the app tries again, after a pause that grew while the server was
    // down: a second, then two, four... with a random part.
    kim.wait_up_to(Duration::from_secs(30), |e| {
        *e == Event::LoginRefused(Refusal::Invalid)
    })
    .await;
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    assert!(dir.path().join("kim.db").exists(), "the keys stay");
}

#[tokio::test(flavor = "multi_thread")]
async fn ending_a_saved_login_waits_for_the_server_and_keeps_the_device_keys() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let saved = |name: &str| {
        Client::start_with(Login {
            server: server.to_string(),
            username: "Kim".into(),
            secret: Secret::Password(PASSWORD.into()),
            remember_as: Some(name.into()),
            key_store: Some(dir.path().join(format!("{name}.db"))),
            keep_trying: false,
        })
    };
    let mut phone = saved("Phone");
    phone.wait_logged_in().await;
    let mut laptop = saved("Laptop");
    laptop.wait_logged_in().await;
    laptop.send(Command::Send(ClientMessage::ListDevices));
    laptop
        .wait(|e| matches!(e, Event::Devices(d) if d.len() == 2))
        .await;
    phone.send(Command::Send(ClientMessage::EndLogin));
    phone.send(Command::Quit);
    phone.wait(|e| matches!(e, Event::Closed(_))).await;
    assert!(dir.path().join("Phone.db").exists());
    laptop.send(Command::Send(ClientMessage::ListDevices));
    laptop
        .wait(|e| matches!(e, Event::Devices(d) if d.len() == 1 && d[0].name == "Laptop"))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_login_kept_for_the_session_only_ends_with_it() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::with_keys(&server, "Kim", &dir.path().join("kim.db")).await;
    let mut other = Client::start_with(Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Laptop".into()),
        key_store: None,
        keep_trying: false,
    });
    other.wait_logged_in().await;
    // While it is open, it is listed, and says what it is.
    other.send(Command::Send(ClientMessage::ListDevices));
    let Event::Devices(devices) = other
        .wait(|e| matches!(e, Event::Devices(d) if d.len() == 2))
        .await
    else {
        unreachable!()
    };
    assert!(
        devices
            .iter()
            .any(|d| d.name.ends_with("(until it closes)")),
        "{devices:?}"
    );

    // Closing the app gives the login back; the keys stay.
    kim.send(Command::Quit);
    kim.wait(|e| matches!(e, Event::Closed(_))).await;
    assert!(dir.path().join("kim.db").exists());
    for _ in 0..50 {
        other.send(Command::Send(ClientMessage::ListDevices));
        let Event::Devices(devices) = other.wait(|e| matches!(e, Event::Devices(_))).await else {
            unreachable!()
        };
        if devices.len() == 1 {
            assert_eq!(devices[0].name, "Laptop");
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the session's login was still listed after it closed");
}

/// Quitting while the server has stopped answering, with a change to the
/// lists it never saved, takes as long as the change is waited for, not
/// that and every other goodbye to the server after it.
#[tokio::test(flavor = "multi_thread")]
async fn quitting_when_the_server_stopped_answering_is_not_slower_still() {
    let mut server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::with_keys(&server, "Kim", &dir.path().join("kim.db")).await;
    // Gone without a word: the app cannot tell yet.
    server.kill();
    kim.send(Command::SetInvitesFrom(engine::InvitesFrom::Contacts));
    kim.wait_say(engine::InvitesFrom::Contacts.said()).await;
    let start = std::time::Instant::now();
    kim.send(Command::Quit);
    kim.wait_up_to(Duration::from_secs(20), |e| matches!(e, Event::Closed(_)))
        .await;
    let took = start.elapsed();
    // The three seconds the change is given, and not the two the server
    // is given to forget the login and the one it is given to close.
    assert!(took < Duration::from_millis(4500), "quitting took {took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fault_in_the_engine_is_said_and_the_session_carries_on() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::start_faulty(
        Login {
            server: server.to_string(),
            username: "Kim".into(),
            secret: Secret::Password(PASSWORD.into()),
            remember_as: None,
            key_store: Some(dir.path().join("kim.db")),
            keep_trying: false,
        },
        true,
    );
    kim.wait_logged_in().await;

    // The engine panics when the turn starts.
    kim.send(Command::TalkStart(echo()));
    kim.wait(|e| *e == Event::Reconnecting).await;
    kim.wait_say(engine::ENGINE_STOPPED).await;
    kim.wait_say(engine::RECONNECTED).await;
    kim.wait(is_resumed).await;

    // And works after.
    kim.send(Command::TalkStart(echo()));
    kim.wait(|e| *e == talking(true, &echo())).await;
    kim.send(Command::TalkStop);
    kim.wait(|e| *e == talking(false, &echo())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn asked_to_keep_trying_a_first_connection_waits_for_the_server() {
    let mut server = start_server().await;
    server.kill();
    let dir = tempfile::tempdir().unwrap();
    // As Hermod in the background starts: perhaps before the network.
    let mut kim = Client::start_with(Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Test (background)".into()),
        key_store: Some(dir.path().join("kim.db")),
        keep_trying: true,
    });
    kim.wait(|e| *e == Event::Reconnecting).await;
    server.start_again().await;
    // A try that came just before the server was back waits its backoff,
    // with jitter, before the next.
    kim.wait_up_to(Duration::from_secs(20), |e| {
        assert!(!matches!(e, Event::Closed(_)), "gave up: {e:?}");
        matches!(e, Event::Connected { resumed: false, .. })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_shows_as_one_once_an_admin_approves_it() {
    let server = start_server().await;
    let mut root = Client::logged_in(&server, "Rae").await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&server, "Kim", &store).await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;

    // Sam's program asks, saying what it does; Rae reads that.
    sam.send(Command::AskBot(Some(
        "A bridge to the weather radio.".into(),
    )));
    sam.wait(|e| {
        *e == Event::OwnBot {
            bot: false,
            pending: true,
        }
    })
    .await;
    root.wait(|e| {
        matches!(e, Event::Admin { bots, .. }
            if bots.iter().any(|b| b.name == "Sam" && b.about == "A bridge to the weather radio."))
    })
    .await;
    root.send(Command::Send(ClientMessage::Admin(
        hermod_proto::AdminRequest::ApproveBot { name: "Sam".into() },
    )));
    sam.wait(|e| {
        *e == Event::OwnBot {
            bot: true,
            pending: false,
        }
    })
    .await;

    // Kim's lists say so when Kim next looks Sam up: here, logging in.
    drop(kim);
    let mut kim = Client::with_keys(&server, "Kim", &store).await;
    kim.wait_lists(|_, contacts| contacts.iter().any(|c| c.name == "Sam" && c.bot))
        .await;
    kim.send(Command::WhoCanHear(Target::Contact("Sam".into())));
    kim.wait(|e| {
        matches!(e, Event::Audience { hearers, .. }
            if hearers.iter().any(|h| h.bot && h.line().contains(", bot")))
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reactions_reach_the_sender_and_can_be_taken_back() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());

    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "on my way :smile:".into(),
        reply_to: None,
    });
    let Event::Item { item, .. } = sam
        .wait(|e| matches!(e, Event::Item { live: true, .. }) && text_of(e).is_some())
        .await
    else {
        unreachable!()
    };
    // A desktop notification is offered, with the short code an emoji.
    sam.wait(|e| {
        *e == Event::Notify {
            title: "Kim".into(),
            body: "on my way 😄".into(),
        }
    })
    .await;

    // Sam reacts; Kim hears it, and Kim's item carries it.
    sam.send(Command::React {
        conversation: to_kim.clone(),
        id: item.id,
        emoji: ":thumbsup:".into(),
        on: true,
    });
    let Event::Item { item: own, .. } = sam
        .wait(|e| matches!(e, Event::Item { item, .. } if !item.reactions.is_empty()))
        .await
    else {
        unreachable!()
    };
    assert!(own.reactions[0].own);
    assert_eq!(own.reactions[0].name, "You");
    kim.wait_say("Sam reacted 👍 to your message: on my way 😄")
        .await;
    kim.wait(|e| matches!(e, Event::Notify { title, .. } if title == "Sam reacted 👍"))
        .await;
    // With a sound of its own, after the notification is offered.
    assert!(kim.played().iter().any(|p| p == "tone Reaction"));
    let Event::Item { item: theirs, .. } = kim
        .wait(|e| matches!(e, Event::Item { item, .. } if !item.reactions.is_empty()))
        .await
    else {
        unreachable!()
    };
    assert_eq!(theirs.reactions[0].from, "sam@example.org");
    assert!(
        theirs
            .line()
            .ends_with("on my way 😄. Reactions: 👍 from Sam"),
        "{}",
        theirs.line()
    );

    // Taken back: gone on both sides.
    sam.send(Command::React {
        conversation: to_kim,
        id: item.id,
        emoji: "👍".into(),
        on: false,
    });
    kim.wait(|e| matches!(e, Event::Item { item, .. } if item.id == theirs.id && item.reactions.is_empty()))
        .await;
    kim.send(Command::History(to_sam));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    assert!(items.iter().all(|i| i.reactions.is_empty()));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_device_shows_away_unless_another_is_in_use() {
    use hermod_proto::Availability::{Available, Away, Busy};
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut laptop = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut laptop).await;
    let sam_is = async |kim: &mut Client, want: hermod_proto::Availability| {
        kim.wait_lists(|_, contacts| {
            contacts
                .iter()
                .any(|c| c.name == "Sam" && c.online && c.status.availability == want)
        })
        .await;
    };
    sam_is(&mut kim, Available).await;

    // Sam's laptop goes idle: Sam shows away.
    laptop.send(Command::SetIdle(true));
    sam_is(&mut kim, Away).await;

    // Sam's phone comes, in use: Sam shows available again.
    let mut phone = Client::start(&server, "Sam", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    laptop.wait(|e| *e == Event::LinkRequested).await;
    laptop.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    sam_is(&mut kim, Available).await;

    // The phone goes: only the idle laptop is left.
    phone.send(Command::Quit);
    phone.wait(|e| matches!(e, Event::Closed(_))).await;
    sam_is(&mut kim, Away).await;

    // Busy is never turned into away.
    laptop.send(Command::SetStatus(Status {
        availability: Busy,
        message: String::new(),
    }));
    sam_is(&mut kim, Busy).await;

    // In use again, and available: available.
    laptop.send(Command::SetStatus(Status::default()));
    laptop.send(Command::SetIdle(false));
    sam_is(&mut kim, Available).await;
}

fn request_phone_push(kim: &Client) {
    // Before logging in, as a phone does on starting. The key is P-256's
    // generator point: any valid public key does.
    let p256dh = hex::decode(
        "046b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c2964fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
    )
    .unwrap();
    kim.send(Command::PushSubscribe(engine::PushTarget {
        endpoint: "https://push.example.net/up/kim".into(),
        p256dh: hermod_proto::to_b64(&p256dh),
        auth: hermod_proto::to_b64(&[9; 16]),
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_renews_watches_and_removes_them_after_reconnect() {
    let server =
        start_server_configured("example.org", false, false, "[push]\nenabled = true\n").await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::start_with(Login {
        server: hub.addr.clone(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Phone".into()),
        key_store: Some(dir.path().join("kim.db")),
        keep_trying: false,
    });
    request_phone_push(&kim);
    kim.wait_logged_in().await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let first = hub.push_counts();
    assert_eq!(first[0], 1);
    assert!(first[2] >= 1);
    hub.ends_links_of("Kim");
    kim.wait(is_resumed).await;
    let contact = Target::Contact("Sam".into());
    // wait_lists also accepts a cached list from before the reconnect.
    kim.wait(|e|matches!(e,Event::Lists{contacts,..} if contacts.iter().any(|c|c.name=="Sam" && c.mutual && c.online))).await;
    let after = hub.push_counts();
    assert_eq!(after[0], 2, "the phone did not renew the subscription");
    assert!(after[1] > first[1], "the reopened room lacked its watch");
    kim.send(Command::Remove(contact));
    hub_reaches("unwatch after a reconnect", || {
        hub.push_counts()[3] > after[3]
    })
    .await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    let before = hub.push_counts()[2];
    kim.send(Command::AddContact("Bo".into()));
    bo.wait_say("kim wants to add you as a contact. Answer it under Invites and requests, or with contact requests.")
        .await;
    bo.send(Command::AddContact("Kim".into()));
    kim.wait_lists(|_, contacts| {
        contacts
            .iter()
            .any(|c| c.name == "Bo" && c.online && c.mutual)
    })
    .await;
    assert!(
        hub.push_counts()[2] > before,
        "a new room needs its own watch"
    );
    kim.send(Command::PushUnsubscribe);
    kim.wait_say("Push notifications are off on this device.")
        .await;
    hub.ends_links_of("Kim");
    kim.wait(is_resumed).await;
    // wait_lists also accepts a cached list from before the reconnect.
    kim.wait(|e|matches!(e,Event::Lists{contacts,..} if contacts.iter().any(|c|c.name=="Bo" && c.mutual && c.online))).await;
    assert_eq!(
        hub.push_counts()[0],
        2,
        "turning off must survive reconnect"
    );
    assert_eq!(hub.push_counts()[4], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_asks_for_pushes_and_watches_its_rooms_without_a_word() {
    let server =
        start_server_configured("example.org", false, false, "[push]\nenabled = true\n").await;
    let mut kim = Client::start_with(Login {
        server: server.to_string(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Phone".into()),
        key_store: None,
        keep_trying: false,
    });
    request_phone_push(&kim);
    let Event::PushKey(key) = kim.wait(|e| matches!(e, Event::PushKey(_))).await else {
        unreachable!()
    };
    assert!(key.is_some(), "the test server sends pushes");
    kim.wait(|e| matches!(e, Event::Connected { .. })).await;

    // A contact's room is watched as it opens.
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    sam.send(Command::SendMessage {
        to: Target::Contact("Kim".into()),
        text: "one".into(),
        reply_to: None,
    });
    kim.wait(|e| matches!(e, Event::Notify { body, .. } if body == "one"))
        .await;

    // And no more. The server says so once it has dropped the push
    // target, which can take longer than another message takes to come.
    kim.send(Command::PushUnsubscribe);
    kim.wait_say("Push notifications are off on this device.")
        .await;
    sam.send(Command::SendMessage {
        to: Target::Contact("Kim".into()),
        text: "two".into(),
        reply_to: None,
    });
    kim.wait(|e| matches!(e, Event::Notify { body, .. } if body == "two"))
        .await;
    let said = kim
        .earlier()
        .iter()
        .filter(|e| e.starts_with("Say("))
        .map(|e| e.to_lowercase())
        .collect::<Vec<_>>()
        .join("\n");
    // Only turning them off is said.
    assert!(
        said.matches("push").count() == 1
            && said.contains("push notifications are off on this device")
            && !said.contains("error"),
        "nothing else said about pushes: {said}"
    );
}

/// Logs a client out of the engine, with its keys saved.
async fn quit(mut client: Client) {
    client.send(Command::Quit);
    client.wait(|e| matches!(e, Event::Closed(_))).await;
}

/// The files in `dir` whose names start with `name`, with what is in
/// them: a key store and what its database keeps beside it.
fn files_like(dir: &std::path::Path, name: &str) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(name))
        })
        .map(|path| {
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
}

/// When the app hears that a session closed, its key store and history
/// are closed: nothing is left beside them that only an open database
/// keeps, and they open again at once. Logging out and straight back in
/// finds them free.
#[tokio::test(flavor = "multi_thread")]
async fn a_closed_session_has_let_go_of_its_key_store() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    for _ in 0..3 {
        // Logging in writes to both.
        let kim = Client::with_keys(&server, "Kim", &store).await;
        quit(kim).await;
        let files: Vec<String> = files_like(dir.path(), "kim.db")
            .into_iter()
            .map(|(path, _)| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(files.contains(&"kim.db".to_string()), "{files:?}");
        assert!(
            !files
                .iter()
                .any(|f| f.ends_with("-wal") || f.ends_with("-shm") || f.ends_with("-journal")),
            "still open: {files:?}"
        );
    }
}

/// A server that is faulty or hostile gives some members of a channel
/// one change to its group and the others another: here, one put back to
/// an older database, which forgets what it gave the first ones.
#[tokio::test(flavor = "multi_thread")]
async fn members_given_different_changes_are_warned_and_send_nothing() {
    let mut server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (kim_store, sam_store) = (dir.path().join("kim.db"), dir.path().join("sam.db"));
    let bo_store = dir.path().join("bo.db");
    let lobby = Target::Channel("Lobby".into());
    let secured = |e: &Event| *e == Event::Secured(Target::Channel("Lobby".into()));
    let mut root = Client::logged_in(&server, "Rae").await;
    let mut kim = Client::with_keys(&server, "Kim", &kim_store).await;
    let mut sam = Client::with_keys(&server, "Sam", &sam_store).await;
    share_channel(&mut root, &mut kim, "Lobby").await;
    sam.send(Command::AddChannel("lobby".into()));
    sam.wait(secured).await;
    sam.wait_online("Lobby", 2).await;
    kim.wait_online("Lobby", 2).await;
    // Bo's device is known to the server from before, and is not in the
    // channel yet.
    let bo = Client::with_keys(&server, "Bo", &bo_store).await;
    quit(bo).await;
    quit(root).await;
    quit(kim).await;
    quit(sam).await;
    server.kill();
    let before = server.database_copy();
    let bo_before = files_like(dir.path(), "bo.db");
    server.start_again().await;

    // Kim is given one change: Bo joins.
    let mut kim = Client::with_keys(&server, "Kim", &kim_store).await;
    kim.wait(secured).await;
    let mut bo = Client::with_keys(&server, "Bo", &bo_store).await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(secured).await;
    kim.wait_online("Lobby", 1).await;
    bo.wait_online("Lobby", 1).await;
    quit(kim).await;
    quit(bo).await;

    // The server forgets it, and gives Sam another: the same device of
    // Bo's joins again, so both groups hold the same devices and nobody
    // in either looks out of place. Bo's device is as it was too: one
    // that had seen the first change would refuse the older group.
    server.kill();
    server.restore_database(&before);
    // The app has let go of its key store and history by the time it
    // says it closed, so their files can go at once, Windows too.
    for (path, _) in files_like(dir.path(), "bo.db") {
        std::fs::remove_file(&path).unwrap();
    }
    for (path, bytes) in &bo_before {
        std::fs::write(path, bytes).unwrap();
    }
    server.start_again().await;
    let mut sam = Client::with_keys(&server, "Sam", &sam_store).await;
    sam.wait(secured).await;
    let mut bo = Client::with_keys(&server, "Bo", &bo_store).await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(secured).await;
    sam.wait_online("Lobby", 1).await;
    bo.wait_online("Lobby", 1).await;

    // Kim and Sam are in the same epoch of different groups. Neither
    // hears the other, and nothing else would say so.
    let mut kim = Client::with_keys(&server, "Kim", &kim_store).await;
    // The warning names who sees another group: for Kim that is Sam, Bo
    // or both, whoever said so by then, and for Sam it is Kim.
    let warning = "do not see the same conversation in Lobby. Its server may be faulty or hostile. Nothing more will be sent there until it is fixed.";
    let long = Duration::from_secs(15);
    let says = |text: &'static str| move |e: &Event| matches!(e, Event::Say(t) if t.contains(text));
    let Event::Say(heard) = kim.wait_up_to(long, says(warning)).await else {
        unreachable!()
    };
    assert!(
        ["Sam", "Bo", "Sam and Bo", "Bo and Sam"]
            .iter()
            .any(|who| heard.eq_ignore_ascii_case(&format!("Warning: you and {who} {warning}"))),
        "{heard}"
    );
    let Event::Say(heard) = sam.wait_up_to(long, says(warning)).await else {
        unreachable!()
    };
    assert!(
        heard.eq_ignore_ascii_case(&format!("Warning: you and Kim {warning}")),
        "{heard}"
    );
    let refused = "Cannot send to Lobby: people there do not see the same conversation, and its server may be faulty or hostile.";
    for client in [&mut kim, &mut sam] {
        client.send(Command::SendMessage {
            to: lobby.clone(),
            text: "can anyone read this".into(),
            reply_to: None,
        });
        client.wait_say(refused).await;
    }
    kim.send(Command::TalkStart(lobby.clone()));
    kim.wait_say("Cannot talk in Lobby: people there do not see the same conversation")
        .await;
}

/// The list of blocked servers is kept with the account's lists, where
/// only its devices read it: it is there after a restart, it has an
/// end, and it never takes the account's own server.
#[tokio::test(flavor = "multi_thread")]
async fn blocked_servers_are_kept_and_only_so_many() {
    use hermod_proto::BlockTarget;
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&server, "Kim", &store).await;
    for n in 0..hermod_proto::MAX_BLOCKED {
        kim.send(Command::Block(BlockTarget::Domain(format!(
            "s{n}.example.net"
        ))));
    }
    kim.wait_say(&format!(
        "Blocked everyone at s{}.example.net.",
        hermod_proto::MAX_BLOCKED - 1
    ))
    .await;
    // One more is refused, and one already listed is not one more.
    kim.send(Command::Block(BlockTarget::Domain(
        "one.example.org".into(),
    )));
    kim.wait_say("You block 500 servers already. Unblock one first.")
        .await;
    kim.send(Command::Block(BlockTarget::Domain("S7.Example.NET".into())));
    kim.wait_say("Blocked everyone at s7.example.net.").await;
    // Not a domain, and the account's own.
    for (asked, said) in [
        ("not a domain", "not a domain is not a server's domain."),
        ("", " is not a server's domain."),
        ("example.org", "You cannot block your own server."),
        ("EXAMPLE.ORG", "You cannot block your own server."),
    ] {
        kim.send(Command::Block(BlockTarget::Domain(asked.into())));
        kim.wait_say(said).await;
    }
    // Taking one away makes room.
    kim.send(Command::Unblock(BlockTarget::Domain(
        "s0.example.net".into(),
    )));
    kim.wait_say("Unblocked everyone at s0.example.net.").await;
    kim.send(Command::Block(BlockTarget::Domain(
        "one.example.org".into(),
    )));
    kim.wait_say("Blocked everyone at one.example.org.").await;
    kim.wait(|e| {
        matches!(e, Event::Blocked { domains, .. }
            if domains.len() == hermod_proto::MAX_BLOCKED
                && domains.contains(&"one.example.org".to_string())
                && !domains.contains(&"s0.example.net".to_string()))
    })
    .await;
    kim.send(Command::Quit);
    drop(kim);

    // Back on the same device: the list is as it was left.
    let url: &str = &server;
    let mut kim = Client::start_with(Login {
        server: url.into(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store),
        keep_trying: false,
    });
    kim.wait(|e| {
        matches!(e, Event::Blocked { domains, .. }
            if domains.len() == hermod_proto::MAX_BLOCKED
                && domains.contains(&"one.example.org".to_string()))
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_suspend_a_channel_for_everyone_until_they_lift_it() {
    use engine::ServerChannelAction;
    use hermod_core::commands;
    let server = start_server().await;
    let mut root = Client::logged_in(&server, "Rae").await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    // Sam's device keeps its keys, to log in again as the same device.
    let dir = tempfile::tempdir().unwrap();
    let sam_store = dir.path().join("sam.db");
    let mut sam = Client::with_keys(&server, "Sam", &sam_store).await;
    share_channel(&mut root, &mut sam, "Lobby").await;
    kim.send(Command::AddChannel("Lobby".into()));
    kim.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    // A private channel, which the server knows by its ID alone.
    kim.send(Command::CreatePrivateChannel("Den".into()));
    kim.wait(|e| *e == Event::Secured(Target::Channel("Den".into())))
        .await;
    let suspended = |channel: &str| {
        format!(
            "An Admin of example.org suspended {channel}. Nobody can open it until the suspension is lifted. It stays in your channels, with its history."
        )
    };
    let act =
        |action: ServerChannelAction, channel: &str| Command::ServerChannel(action, channel.into());
    let listed = |root: &mut Client| {
        root.send(Command::Send(ClientMessage::Admin(
            AdminRequest::PublicChannels,
        )));
    };

    // An ordinary user cannot obtain a public action reference.
    listed(&mut kim);
    kim.wait_say("Only server").await;
    kim.send(act(ServerChannelAction::Suspend(String::new()), "Lobby"));
    kim.wait_say("Choose a public channel").await;
    listed(&mut root);
    let Event::ServerChannels(first) = root.wait(|e| matches!(e, Event::ServerChannels(_))).await
    else {
        unreachable!()
    };
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].name, "Lobby");
    root.send(act(ServerChannelAction::Suspend("Spam.".into()), "lobby"));
    root.wait_say("Channel suspended. Nobody can open it until the suspension is lifted.")
        .await;
    kim.wait_say(&suspended("Lobby")).await;
    sam.wait_say(&suspended("Lobby")).await;
    sam.wait_lists(|channels, _| channels.iter().any(|c| c.name == "Lobby"))
        .await;
    root.send(act(ServerChannelAction::Suspend(String::new()), "Lobby"));
    root.wait_say("Choose a public channel").await;
    listed(&mut root);
    let Event::ServerChannels(channels) =
        root.wait(|e| matches!(e, Event::ServerChannels(_))).await
    else {
        unreachable!()
    };
    assert_eq!(channels.len(), 1);
    let lobby = &channels[0];
    assert!(!lobby.suspensions.is_empty() && lobby.revision > first[0].revision);
    assert_eq!(lobby.suspensions.len(), 1);
    assert!(!lobby.suspensions[0].inherited);
    assert!(commands::server_channel_line(lobby).ends_with(", suspension 1."));
    root.send(Command::ListedChannel {
        action: ServerChannelAction::Unsuspend,
        reference: first[0].reference,
        revision: first[0].revision,
    });
    root.wait_say("Choose a public channel").await;
    root.send(act(ServerChannelAction::Suspend(String::new()), "Den"));
    root.wait_say("Choose a public channel").await;

    // Only a report from the channel supplies a verified binding.
    review_and_send(
        &mut kim,
        engine::ReportRequest::about(
            engine::ReportWho::Channel("Den".into()),
            Some(Target::Channel("Den".into())),
        ),
    )
    .await;
    kim.wait_say("Report sent to").await;
    root.wait(|e|matches!(e,Event::Admin {reports,..} if reports.iter().any(|r|matches!(r.about,hermod_proto::CaseSubject::PrivateChannel{})))).await;
    let case = |act| Command::StaffReport { number: 1, act };
    let suspend = || {
        case(engine::ReportAct::Channel(ServerChannelAction::Suspend(
            "Review.".into(),
        )))
    };
    root.send(suspend());
    root.wait_say("Read that report again").await;
    root.send(case(engine::ReportAct::Show));
    root.wait(|e| matches!(e,Event::CaseDetail {number:1,detail,..} if detail.revision.is_some()))
        .await;
    root.send(suspend());
    root.wait_say("Channel suspended.").await;
    kim.wait_say(&suspended("Den")).await;

    // Someone who logs in while it lasts is told once, on opening it.
    drop(sam);
    let mut sam = Client::with_keys(&server, "Sam", &sam_store).await;
    sam.wait_say(&suspended("Lobby")).await;
    drop(sam);

    // Lifted: the staff are told, and the list no longer says so.
    root.send(act(ServerChannelAction::Unsuspend, "Lobby"));
    root.wait_say("The channel can be opened again.").await;
    root.send(case(engine::ReportAct::Show));
    root.wait(|e|matches!(e,Event::CaseDetail {number:1,detail,..} if detail.revision.is_some() && detail.summary.state == hermod_proto::ReportState::Resolved)).await;
    root.send(case(engine::ReportAct::Channel(
        ServerChannelAction::Unsuspend,
    )));
    root.wait_say("The channel can be opened again.").await;
    root.send(act(ServerChannelAction::Unsuspend, "Lobby"));
    root.wait_say("Choose a public channel").await;
    listed(&mut root);
    let Event::ServerChannels(channels) =
        root.wait(|e| matches!(e, Event::ServerChannels(_))).await
    else {
        unreachable!()
    };
    assert!(channels.iter().all(|c| c.suspensions.is_empty()));
    // It opens again for someone who logs in afterwards.
    let mut sam = Client::with_keys(&server, "Sam", &sam_store).await;
    sam.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    assert!(
        !sam.earlier().iter().any(|e| e.contains("suspended Lobby")),
        "{:?}",
        sam.earlier()
    );
}

/// A channel is typed with `#` in front or as a bare name, a person's
/// whole address with or without `@` in front, and one typed where the
/// other is asked for is told what to type.
#[tokio::test(flavor = "multi_thread")]
async fn channels_and_people_are_told_apart_as_they_are_typed() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let domain = "example.org";
    // The sign is not kept. One channel of a name is in an account's
    // lists, whichever sign it is typed with, and this server's own
    // domain after it is dropped.
    kim.send(Command::CreateChannel("&General".into()));
    kim.wait(|e| *e == Event::Secured(Target::Channel("General".into())))
        .await;
    for typed in [
        "&general".to_string(),
        "#general".to_string(),
        format!("#GENERAL@{domain}"),
    ] {
        kim.send(Command::AddChannel(typed));
        kim.wait_say("is already in your channels.").await;
    }
    sam.send(Command::AddChannel("&general".into()));
    sam.wait(|e| *e == Event::Secured(Target::Channel("General".into())))
        .await;
    // Presence may arrive before Kim applies the join. Wait for the
    // membership announcement too, so it cannot be taken for the
    // response to the kick below, which also names Sam.
    kim.wait_say("Sam joined General.").await;
    // Without the sign it reads as a person, and nothing is asked of
    // the server.
    kim.send(Command::AddChannel(format!("General@{domain}")));
    kim.wait_say(&format!(
        "A channel's address starts with #. If you mean the channel, type #General@{domain}."
    ))
    .await;
    kim.send(Command::CreateChannel("##Den".into()));
    kim.wait_say("A channel's name cannot start with #.").await;
    kim.send(Command::CreatePrivateChannel("##Den".into()));
    kim.wait_say("A channel's name cannot start with #.").await;
    // A channel where a person is asked for.
    let not_a_person = format!(
        "#General@{domain} is a channel, not a person. A person's address looks like kim@example.org."
    );
    kim.send(Command::AddContact(format!("#General@{domain}")));
    kim.wait_say(&not_a_person).await;
    kim.send(Command::Moderate {
        channel: "#General".into(),
        what: Moderate::Kick(format!("#General@{domain}")),
    });
    kim.wait_say(&not_a_person).await;
    // A person where a channel is asked for.
    kim.send(Command::InviteToChannel {
        channel: format!("@sam@{domain}"),
        who: "Sam".into(),
    });
    kim.wait_say(&format!(
        "@sam@{domain} is not a channel. A channel's address looks like #General@example.org."
    ))
    .await;
    // A person's whole address may have @ in front. Kim's device kicks
    // someone it sees in the channel: once it sees Sam there.
    kim.wait_lists(|channels, _| {
        channels
            .iter()
            .any(|c| c.name == "General" && c.online >= 1)
    })
    .await;
    kim.send(Command::Moderate {
        channel: "#General".into(),
        what: Moderate::Kick(format!("@sam@{domain}")),
    });
    let said = kim
        .wait(|e| matches!(e, Event::Say(t) if t.contains("Sam") || t.contains("sam")))
        .await;
    assert!(
        matches!(&said, Event::Say(t) if t == "Kicked sam@example.org from General."),
        "{said:?}"
    );
    sam.wait_say("You were kicked from General.").await;
}

/// The account's channels on its server, of each kind: how many it has
/// and can have. The engine asks again when one is made or deleted, and
/// the server's own message says when the pool is full.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_sees_how_many_channels_it_has_and_can_have() {
    use hermod_proto::ChannelPool;
    // A server as it starts, with a pool of two: only its staff make
    // public channels.
    let server = start_server_configured(
        "example.org",
        false,
        true,
        "\n[channels]\nprivate_per_account = 2\n",
    )
    .await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let pool = |allowed, used, most| ChannelPool {
        allowed,
        used,
        most,
    };
    kim.send(Command::ChannelLimits);
    let asked = kim
        .wait(|e| matches!(e, Event::ChannelLimits { asked: true, .. }))
        .await;
    assert_eq!(
        asked,
        Event::ChannelLimits {
            public: pool(false, 0, 0),
            private: pool(true, 0, 2),
            lines: vec![
                "Private channels: 0 of 2 used.".into(),
                "Public channels: you cannot create them on this server.".into(),
            ],
            asked: true,
        }
    );
    kim.send(Command::CreateChannel("Lobby".into()));
    kim.wait_say("Only server Admins and Owners can create public channels.")
        .await;
    // Each one she makes is counted, without her asking.
    let used = |n: u32| move |e: &Event| matches!(e, Event::ChannelLimits { private, asked: false, .. } if private.used == n);
    for (name, n) in [("Den", 1), ("Book club", 2)] {
        kim.send(Command::CreatePrivateChannel(name.into()));
        kim.wait_say(&format!("Created the private channel {name}"))
            .await;
        kim.wait_all(&[&used(n), &|e| {
            *e == Event::Secured(Target::Channel(name.into()))
        }])
        .await;
    }
    kim.send(Command::CreatePrivateChannel("Third".into()));
    kim.wait_say(
        "You have 2 private channels, the most this server allows one account. Deleting one frees a slot.",
    )
    .await;
    kim.send(Command::ChannelLimits);
    let Event::ChannelLimits { lines, .. } = kim
        .wait(|e| matches!(e, Event::ChannelLimits { asked: true, .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!(
        lines[0],
        "Private channels: 2 of 2 used. That is the most this server allows one account. Deleting one frees a slot."
    );
    // Deleting one frees its slot.
    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Close,
    });
    kim.wait_say("Den was deleted.").await;
    kim.wait(used(1)).await;
    kim.send(Command::CreatePrivateChannel("Third".into()));
    kim.wait_say("Created the private channel Third").await;
    kim.wait(used(2)).await;
    // The server's staff have no limit, and make public channels.
    let mut root = Client::logged_in(&server, "Rae").await;
    root.send(Command::ChannelLimits);
    let Event::ChannelLimits {
        public,
        private,
        lines,
        ..
    } = root
        .wait(|e| matches!(e, Event::ChannelLimits { asked: true, .. }))
        .await
    else {
        unreachable!()
    };
    assert_eq!((public, private), (pool(true, 0, 0), pool(true, 0, 0)));
    assert_eq!(
        lines,
        [
            "Private channels: 0 used, with no limit.",
            "Public channels: 0 used, with no limit."
        ]
    );
    root.send(Command::CreateChannel("Lobby".into()));
    root.wait_say("Created Lobby, a public channel on this server only.")
        .await;
}

/// A channel with as many members as its server allows takes no new
/// ones: the person is told how many it has, and gets in once there is
/// room. Those who are members already come and go.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_channel_says_how_many_members_it_has() {
    let server = start_server_configured(
        "example.org",
        false,
        true,
        "\n[channels]\npublic_members = 2\nprivate_members = 1\n",
    )
    .await;
    server.run(&["user", "make-admin", "Kim"], "");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut root = Client::logged_in(&server, "Rae").await;
    let lobby = Target::Channel("Lobby".into());
    kim.send(Command::CreateChannel("Lobby".into()));
    kim.wait(|e| *e == Event::Secured(lobby.clone())).await;
    sam.send(Command::AddChannel("Lobby".into()));
    sam.wait(|e| *e == Event::Secured(lobby.clone())).await;
    // The third is one too many, the server's owner like anyone.
    root.send(Command::AddChannel("Lobby".into()));
    root.wait_say("Lobby is full: it has 2 members, the most this server allows.")
        .await;
    root.send(Command::Remove(lobby.clone()));
    root.wait_say("Left Lobby.").await;
    // Sam leaves the channel, which gives up his place: Rae takes it.
    // Sam, who is no member now, finds the channel full.
    sam.send(Command::Remove(lobby.clone()));
    sam.wait_say("Left Lobby.").await;
    // Local removal precedes the host accepting the signed departure.
    kim.wait_say("Sam left Lobby.").await;
    root.send(Command::AddChannel("Lobby".into()));
    root.wait(|e| *e == Event::Secured(lobby.clone())).await;
    sam.send(Command::AddChannel("Lobby".into()));
    sam.wait_say("Lobby is full: it has 2 members, the most this server allows.")
        .await;
    // And back as they were: Rae leaves, and Sam is a member again.
    sam.send(Command::Remove(lobby.clone()));
    sam.wait_say("Left Lobby.").await;
    root.send(Command::Remove(lobby.clone()));
    root.wait_say("Left Lobby.").await;
    kim.wait_say("Rae left Lobby.").await;
    sam.send(Command::AddChannel("Lobby".into()));
    sam.wait(|e| *e == Event::Secured(lobby.clone())).await;
    root.send(Command::AddChannel("Lobby".into()));
    root.wait_say("Lobby is full: it has 2 members, the most this server allows.")
        .await;
    // A private channel has its own number: one, here.
    kim.send(Command::CreatePrivateChannel("Den".into()));
    kim.wait_say("Created the private channel Den").await;
    kim.wait(|e| *e == Event::Secured(Target::Channel("Den".into())))
        .await;
    kim.send(Command::ChannelLink("Den".into()));
    let Event::ChannelLink { link, .. } =
        kim.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    sam.send(Command::JoinLink(link));
    sam.wait_say("Den is full: it has 1 member, the most this server allows.")
        .await;
    // The owner makes room in public channels, and Rae gets in at the
    // next connection.
    root.send(Command::Send(ClientMessage::Admin(
        AdminRequest::SetSettings {
            change: hermod_proto::SettingsChange {
                public_members_per_channel: Some(3),
                ..Default::default()
            },
        },
    )));
    root.wait_say("Members per public channel: 3.").await;
    root.send(Command::Remove(lobby.clone()));
    root.send(Command::AddChannel("Lobby".into()));
    root.wait(|e| *e == Event::Secured(lobby.clone())).await;
}

/// Makes an invite link to `channel` as `terms` say, and gives it with
/// what the app says of it.
async fn invite_link(
    client: &mut Client,
    channel: &str,
    terms: engine::LinkTerms,
) -> (String, String) {
    client.send(Command::CreateChannelLink {
        channel: channel.into(),
        terms,
    });
    match client
        .wait(|e| matches!(e, Event::ChannelLink { .. }))
        .await
    {
        Event::ChannelLink {
            link,
            private,
            about,
            ..
        } => {
            assert!(private);
            (link, about)
        }
        _ => unreachable!(),
    }
}

/// The open invite links to `channel` that the server lists for this
/// account.
async fn invite_links(client: &mut Client, channel: &str) -> Vec<hermod_proto::TicketInfo> {
    client.send(Command::ChannelLinks(channel.into()));
    match client
        .wait(|e| matches!(e, Event::ChannelLinks { .. }))
        .await
    {
        Event::ChannelLinks { links, lines, .. } => {
            // A heading, then a line for each link, and never a link.
            assert_eq!(lines.len(), links.len() + 1, "{lines:?}");
            assert!(lines.iter().all(|l| !l.contains("hermod://")), "{lines:?}");
            links
        }
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invite_link_lets_in_as_many_people_as_it_says() {
    use engine::LinkTerms;
    // Over the WebSocket, where a server that is gone shows at once.
    let mut server = start_server_with("example.org", false, false).await;
    // Keys kept, so each comes back as the same device.
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::with_keys(&server, "Kim", &dir.path().join("kim.db")).await;
    let mut sam = Client::with_keys(&server, "Sam", &dir.path().join("sam.db")).await;
    let mut bo = Client::with_keys(&server, "Bo", &dir.path().join("bo.db")).await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;

    // A link for one person, with a label.
    let (link, about) = invite_link(
        &mut kim,
        "Den",
        LinkTerms {
            expires_in: Some(3600),
            uses: Some(1),
            label: Some("Choir".into()),
            ..LinkTerms::default()
        },
    )
    .await;
    assert_eq!(about, "It lasts 1 hour and lets 1 person in.");
    // The key and the ticket are after the #, which no server is sent.
    let (address, fragment) = link.split_once('#').unwrap();
    let origin = format!("https://{}", server.addr);
    assert_eq!(address, format!("{origin}/open"));
    let mut key_only = link.parse::<hermod_proto::ChannelLink>().unwrap();
    let key = key_only.key.unwrap();
    let ticket = key_only.ticket.take().expect("a ticket after the key");
    assert!(key_only.pin.take().is_some());
    assert!(fragment.contains(&format!(
        "k={}.{}.",
        hermod_proto::to_b64(&key),
        ticket.to_text()
    )));
    let links = invite_links(&mut kim, "Den").await;
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].label.as_deref(), Some("Choir"));
    assert_eq!((links[0].uses_left, links[0].used), (Some(1), 0));

    sam.send(Command::JoinLink(link.clone()));
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    // Used up, it is no longer open, and lets nobody else in: the
    // channel does not stay in Bo's list.
    assert!(invite_links(&mut kim, "Den").await.is_empty());
    bo.send(Command::JoinLink(link.clone()));
    bo.wait_say("This invite link has been used up. Ask one of the Admins of Den for a new one.")
        .await;

    // The key alone, with no ticket, lets nobody in either.
    bo.send(Command::JoinLink(key_only.share(Some(&origin))));
    bo.wait_say("This invite link is not complete, and lets nobody in. Ask one of the Admins of Den for a new one.")
        .await;

    // One that has ended says so.
    let (short, _) = invite_link(
        &mut kim,
        "Den",
        LinkTerms {
            expires_in: Some(1),
            uses: None,
            label: None,
            ..LinkTerms::default()
        },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(2100)).await;
    bo.send(Command::JoinLink(short));
    bo.wait_say("This invite link has expired. Ask one of the Admins of Den for a new one.")
        .await;

    // A member opens the channel again without a ticket: Sam's is spent.
    server.kill();
    sam.wait(|e| *e == Event::Reconnecting).await;
    server.start_again().await;
    // Each is back, with Den open and its keys in hand again.
    for client in [&mut kim, &mut sam] {
        let (back, secured) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
        client
            .wait_up_to(Duration::from_secs(60), |e| {
                assert!(
                    !matches!(e, Event::Say(t) if t.contains("invite")),
                    "a member was asked for an invite: {e:?}"
                );
                back.set(back.get() || matches!(e, Event::Say(t) if t == engine::RECONNECTED));
                secured.set(secured.get() || *e == Event::Secured(den.clone()));
                back.get() && secured.get()
            })
            .await;
    }
    // Sam's device checks who is in Den again first, and until then
    // says to try again in a moment.
    until_taken(
        &mut sam,
        || Command::TalkStart(den.clone()),
        |e| *e == talking(true, &den),
    )
    .await;
    kim.wait_say("Sam talking in Den").await;
    sam.send(Command::TalkStop);
    // And a new link brings Bo in.
    bo.wait_up_to(
        Duration::from_secs(60),
        |e| matches!(e, Event::Say(t) if t == engine::RECONNECTED),
    )
    .await;
    let (link, about) = invite_link(&mut kim, "Den", LinkTerms::default()).await;
    assert_eq!(about, "It lasts 7 days and lets 25 people in.");
    bo.send(Command::JoinLink(link));
    bo.wait(|e| *e == Event::Secured(den.clone())).await;
}

/// A change to the lists whose save never reached the server, as the
/// connection ended, is made again on the next connection: the refused
/// link is not tried again, and a new one lets Bo in.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_the_lost_connection_did_not_save_is_not_lost() {
    use engine::LinkTerms;
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    // Keys kept, so Bo comes back as the same device.
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut bo = Client::with_keys(&hub.addr, "Bo", &dir.path().join("bo.db")).await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    let (short, _) = invite_link(
        &mut kim,
        "Den",
        LinkTerms {
            expires_in: Some(1),
            ..LinkTerms::default()
        },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(2100)).await;

    // Refused, and the save that drops the link from Bo's lists is lost
    // with the connection.
    hub.loses_save_after_refusal_of("Bo");
    bo.send(Command::JoinLink(short));
    bo.wait_say("This invite link has expired. Ask one of the Admins of Den for a new one.")
        .await;
    bo.wait_up_to(LOGIN_WAIT, |e| *e == Event::Reconnecting)
        .await;
    bo.wait_up_to(
        LOGIN_WAIT,
        |e| matches!(e, Event::Say(t) if t == engine::RECONNECTED),
    )
    .await;

    // Back, Bo's device does not try the refused link again, and a new
    // one lets Bo in.
    let (link, _) = invite_link(&mut kim, "Den", LinkTerms::default()).await;
    bo.send(Command::JoinLink(link));
    bo.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.contains("expired")),
            "the refused link was tried again: {e:?}"
        );
        *e == Event::Secured(den.clone())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn invite_links_are_listed_and_revoked() {
    use engine::LinkTerms;
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    assert!(invite_links(&mut kim, "Den").await.is_empty());

    let (first, _) = invite_link(&mut kim, "Den", LinkTerms::default()).await;
    sam.send(Command::JoinLink(first.clone()));
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    // A member makes links too, sees those they made, and revokes them.
    let (sams, _) = invite_link(&mut sam, "Den", LinkTerms::default()).await;
    let mine = invite_links(&mut sam, "Den").await;
    assert_eq!(mine.len(), 1);
    assert!(mine[0].by.starts_with("sam@"), "{:?}", mine[0]);
    // An owner sees them all.
    let all = invite_links(&mut kim, "Den").await;
    assert_eq!(all.len(), 2);
    let kims = all.iter().find(|l| l.by.starts_with("kim@")).unwrap();
    assert_eq!((kims.uses_left, kims.used), (Some(24), 1));

    // A member revokes no link of someone else, and not all of them.
    sam.send(Command::RevokeChannelLink {
        channel: "Den".into(),
        link: kims.id,
    });
    sam.wait_say("This channel has no such invite link that you can revoke.")
        .await;
    sam.send(Command::RevokeChannelLinks("Den".into()));
    sam.wait_say("Only Admins and Owners of Den can revoke all its invite links.")
        .await;
    sam.send(Command::RevokeChannelLink {
        channel: "Den".into(),
        link: mine[0].id,
    });
    sam.wait_say("Revoked that invite link to Den. Nobody can join with it now. Those who joined with it stay.")
        .await;
    bo.send(Command::JoinLink(sams));
    bo.wait_say("This invite link no longer works. Ask one of the Admins of Den for a new one.")
        .await;

    // Revoking all ends Kim's, and one more made since. Sam stays in.
    invite_link(&mut kim, "Den", LinkTerms::default()).await;
    kim.send(Command::RevokeChannelLinks("Den".into()));
    kim.wait_say("Revoked 2 invite links to Den. Its key did not change, nobody is banned, and its members stay.")
        .await;
    assert!(invite_links(&mut kim, "Den").await.is_empty());
    bo.send(Command::JoinLink(first));
    bo.wait_say("This invite link no longer works.").await;
    sam.send(Command::TalkStart(den.clone()));
    kim.wait_say("Sam talking in Den").await;
    sam.send(Command::TalkStop);

    // A public channel has no such links.
    kim.send(Command::CreateChannel("Lobby".into()));
    kim.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    kim.send(Command::ChannelLinks("Lobby".into()));
    kim.wait_say("Lobby is a public channel").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invitation_carries_a_ticket_for_one_and_members_invite_unless_the_rules_say_not() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    befriend(&mut kim, &mut sam).await;
    sam.send(Command::AddContact("Bo@example.org".into()));
    bo.wait_say("sam wants to add you as a contact. Answer it under Invites and requests, or with contact requests.")
        .await;
    bo.send(Command::AddContact("Sam".into()));
    sam.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Bo" && c.mutual && c.online)))
        .await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;

    // The invitation's ticket is for one account, and is spent when
    // Sam joins.
    kim.send(Command::InviteToChannel {
        channel: "Den".into(),
        who: "Sam".into(),
    });
    kim.wait_say("Invited Sam to Den").await;
    sam.wait_say("Kim invites you to Den. A private channel made by kim@example.org.")
        .await;
    let open = invite_links(&mut kim, "Den").await;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].label.as_deref(), Some("Invitation"));
    assert_eq!(open[0].uses_left, Some(1));
    assert!(open[0].expires_at.is_some());
    accept_invitation(&mut sam, "Den").await;
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    assert!(invite_links(&mut kim, "Den").await.is_empty());

    // Only the channel's admins change who can invite.
    sam.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::MemberInvites(false),
    });
    sam.wait_say("Only Den's Owners, Admins and Moderators can do that.")
        .await;
    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::MemberInvites(false),
    });
    kim.wait_say("Only the staff of Den can invite people to it now. Invite links that members made before keep working until they end or are revoked.")
        .await;
    // Sam's device refuses by the rules it has: once Kim's change is there.
    wait_rules_say(&mut sam, "Den", "Private: only its staff invite others").await;
    sam.send(Command::ChannelLink("Den".into()));
    sam.wait_say("Only Den's staff can invite people to it.")
        .await;
    sam.send(Command::InviteToChannel {
        channel: "Den".into(),
        who: "Bo".into(),
    });
    sam.wait_say("Only Den's staff can invite people to it.")
        .await;
    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Show,
    });
    kim.wait_say("Private: only its staff invite others").await;
    // The staff still do.
    invite_link(&mut kim, "Den", engine::LinkTerms::default()).await;

    // Allowed again, a member's invitation brings Bo in.
    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::MemberInvites(true),
    });
    kim.wait_say("Members of Den can invite people to it.")
        .await;
    wait_rules_say(&mut sam, "Den", "Private: members invite others").await;
    sam.send(Command::InviteToChannel {
        channel: "Den".into(),
        who: "Bo".into(),
    });
    sam.wait_say("Invited Bo to Den").await;
    bo.wait_say("Sam invites you to Den. A private channel made by kim@example.org.")
        .await;
    accept_invitation(&mut bo, "Den").await;
    bo.wait(|e| *e == Event::Secured(den.clone())).await;
}

/// The channels on the public list of `domain`, or of the client's own
/// server, with the lines that say them.
async fn public_channels(
    client: &mut Client,
    domain: Option<&str>,
) -> (Vec<hermod_proto::ListedChannel>, Vec<String>) {
    client.send(Command::PublicChannels(domain.map(str::to_string)));
    let Event::PublicChannels {
        channels, lines, ..
    } = client
        .wait(|e| matches!(e, Event::PublicChannels { .. }))
        .await
    else {
        unreachable!()
    };
    (channels, lines)
}

/// Who waits to join `channel`, as its admin asked.
async fn join_requests(client: &mut Client, channel: &str) -> (Vec<String>, Vec<String>) {
    client.send(Command::JoinRequests(channel.into()));
    let Event::JoinRequests { waiting, lines, .. } = client
        .wait(|e| matches!(e, Event::JoinRequests { asked: true, .. }))
        .await
    else {
        unreachable!()
    };
    let waiting = waiting
        .into_iter()
        .map(|w| w.address.to_lowercase())
        .collect();
    (waiting, lines)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_lists_an_invite_only_channel_and_its_admins_answer_who_asks() {
    use hermod_proto::ListedChannel;
    let server = start_server_configured("example.org", false, true, "\n[channels]\n").await;
    server.run(&["user", "make-admin", "Kim"], "");
    server.run(&["user", "make-admin", "Sam"], "");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    let mut root = Client::logged_in(&server, "Rae").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    let moderate = |what| Command::Moderate {
        channel: "Den".into(),
        what,
    };

    // Not on the list, nobody finds it or asks.
    let (channels, lines) = public_channels(&mut sam, None).await;
    assert!(channels.is_empty());
    assert_eq!(lines, ["Your server has no channels on its public list."]);
    sam.send(Command::AskToJoin("Den".into()));
    sam.wait_say("There is no private channel called Den on the public list.")
        .await;
    let (waiting, lines) = join_requests(&mut kim, "Den").await;
    assert!(waiting.is_empty());
    assert_eq!(lines, ["Nobody is waiting to join Den."]);

    // Its owner lists it, with a description.
    kim.send(moderate(Moderate::List {
        description: Some("x".repeat(201)),
    }));
    kim.wait_say("A description has at most 200 characters, on one line.")
        .await;
    kim.send(moderate(Moderate::List {
        description: Some("For the choir".into()),
    }));
    kim.wait_say(
        "Den is on example.org's public list as Den, with this description: For the choir",
    )
    .await;
    kim.wait(|e| {
        matches!(e, Event::Lists { channels, .. }
            if channels.iter().any(|c| c.name == "Den" && c.listed.as_deref() == Some("Den")))
    })
    .await;
    kim.send(moderate(Moderate::Show));
    kim.wait_say("On example.org's public list as Den: the server and everyone who sees the list know that name and this description: For the choir People who see it there can ask to join.")
        .await;
    let (channels, lines) = public_channels(&mut sam, None).await;
    assert_eq!(
        channels,
        [ListedChannel {
            local: true,
            name: "Den".into(),
            description: Some("For the choir".into()),
            invite_only: true,
            requests: true,
        }]
    );
    assert_eq!(lines, ["Den: private. For the choir"]);
    // Its name does not let anyone in, and is not free for a new channel.
    sam.send(Command::AddChannel("Den".into()));
    sam.wait_say("Den is a private channel. Ask to join it, and its Admins can let you in.")
        .await;
    sam.send(Command::CreateChannel("Den".into()));
    sam.wait_say(
        "There is a private channel called Den on the public list already. Choose another name.",
    )
    .await;

    // Sam takes invitations from contacts only, and Kim is not one: the
    // answer to a request Sam made comes through all the same.
    sam.send(Command::SetInvitesFrom(engine::InvitesFrom::Contacts));
    sam.send(Command::AskToJoin("Den".into()));
    sam.wait_say("Asked to join Den. Its Admins see your address and that you asked. If one of them lets you in, you get an invitation to it.")
        .await;
    kim.wait_say("Sam asks to join Den.").await;
    assert!(kim.played().iter().any(|p| p == "tone JoinRequest"));
    kim.wait(|e| {
        matches!(e, Event::Lists { channels, .. }
            if channels.iter().any(|c| c.name == "Den" && c.asking == 1))
    })
    .await;
    sam.send(Command::AskToJoin("Den".into()));
    sam.wait_say("You have asked to join Den already. Its Admins have not answered.")
        .await;
    let (waiting, lines) = join_requests(&mut kim, "Den").await;
    assert_eq!(waiting, ["sam@example.org"]);
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0]
            .to_lowercase()
            .starts_with("sam (sam@example.org) asks to join den, "),
        "{lines:?}"
    );
    // Only the channel's admins and owners answer.
    kim.send(Command::AnswerJoinRequest {
        channel: "Den".into(),
        who: "Bo@example.org".into(),
        let_in: true,
    });
    kim.wait_say("Bo@example.org is not waiting to join Den")
        .await;
    // An invitation that only names Den is not the answer to what Sam
    // asked: anyone who knows the channel's name could send one. It
    // comes from Kim, who is no contact of Sam's, so Sam's device
    // drops it. The answer comes right behind it, with the token of
    // Sam's own request, and is the one invitation Sam gets. Kim's
    // device may look up Sam's keys first.
    ask_until_looked_up(
        &mut kim,
        || Command::InviteToChannel {
            channel: "Den".into(),
            who: "Sam".into(),
        },
        "Invited Sam to Den",
    )
    .await;
    kim.send(Command::AnswerJoinRequest {
        channel: "Den".into(),
        who: "sam@example.org".into(),
        let_in: true,
    });
    sam.wait_say("to Den. A private channel made by Kim@example.org.")
        .await;
    accept_invitation(&mut sam, "Den").await;
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    let said: Vec<&String> = sam
        .earlier()
        .iter()
        .filter(|e| e.starts_with("Say(") && e.contains("who is not a contact, to Den."))
        .collect();
    assert_eq!(said.len(), 1, "{said:#?}");
    let (waiting, lines) = join_requests(&mut kim, "Den").await;
    assert!(waiting.is_empty());
    assert_eq!(lines, ["Nobody is waiting to join Den."]);
    // A member sees no requests and lists nothing.
    sam.send(Command::JoinRequests("Den".into()));
    sam.wait_say("Only Admins and Owners of Den see and answer requests to join it.")
        .await;
    sam.send(moderate(Moderate::Unlist));
    sam.wait_say("Only Den's Owners, Admins and Moderators can do that.")
        .await;
    sam.send(Command::AskToJoin("Den".into()));
    sam.wait_say("Den is already in your channels.").await;

    // Bo is declined, is told only that, and does not ask again at once.
    bo.send(Command::AskToJoin("Den".into()));
    bo.wait_say("Asked to join Den.").await;
    kim.wait_say("Bo asks to join Den.").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    kim.send(Command::AnswerJoinRequest {
        channel: "Den".into(),
        who: "Bo@example.org".into(),
        let_in: false,
    });
    kim.wait_say("Declined Bo's request to join Den. They are told only that it was declined.")
        .await;
    bo.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.to_lowercase().contains("kim")),
            "the answer says who declined: {e:?}"
        );
        matches!(e, Event::Say(t) if t == "Your request to join Den was declined.")
    })
    .await;
    bo.send(Command::AskToJoin("Den".into()));
    bo.wait_say("You cannot ask to join Den right now. Try again later.")
        .await;

    // The admins turn requests off: the channel stays on the list.
    kim.send(moderate(Moderate::JoinRequests(false)));
    kim.wait_say(
        "Den takes no requests to join now. Requests that wait stay until an Admin answers them.",
    )
    .await;
    // The server lists the change once Kim's device has told it.
    let (channels, lines) = settled!(public_channels(&mut root, None).await, |got| {
        !got.0[0].requests
    });
    assert!(!channels[0].requests);
    assert_eq!(
        lines,
        ["Den: private, takes no requests to join. For the choir"]
    );
    root.send(Command::AskToJoin("Den".into()));
    root.wait_say(
        "Den takes no requests to join. You need an invitation or an invite link from a member.",
    )
    .await;
    kim.send(moderate(Moderate::JoinRequests(true)));
    kim.wait_say("People who see Den on the public list can ask to join it.")
        .await;

    // Kim blocks Rae. Rae's request is not said or shown to Kim, and
    // Rae is told nothing of that.
    kim.send(Command::Block(hermod_proto::BlockTarget::Person(
        "Rae".into(),
    )));
    kim.wait_say("Blocked rae@example.org.").await;
    // Kim's device holds to the block once the server has it, and says
    // whom it blocks then.
    kim.wait_up_to(Duration::from_secs(30), |e| {
        matches!(e, Event::Blocked { people, .. }
            if people.iter().any(|p| p.eq_ignore_ascii_case("rae@example.org")))
    })
    .await;
    let (channels, _) = settled!(public_channels(&mut root, None).await, |got| {
        got.0[0].requests
    });
    assert!(channels[0].requests);
    root.send(Command::AskToJoin("Den".into()));
    root.wait_say("Asked to join Den.").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (waiting, lines) = join_requests(&mut kim, "Den").await;
    assert!(waiting.is_empty(), "{waiting:?}");
    assert_eq!(lines, ["Nobody is waiting to join Den."]);
    assert!(
        !kim.earlier().iter().any(|said| said.contains("Rae asks")),
        "{:?}",
        kim.earlier()
    );

    // Off the list, it is as it was.
    kim.send(moderate(Moderate::Unlist));
    kim.wait_say(
        "Den is off example.org's public list. Requests to join it that waited are dropped.",
    )
    .await;
    assert!(public_channels(&mut root, None).await.0.is_empty());
    kim.send(moderate(Moderate::Unlist));
    kim.wait_say("Den is not on the public list.").await;

    // A public channel is on the list by its name, and has no listing.
    kim.send(Command::CreateChannel("Lobby".into()));
    kim.wait(|e| *e == Event::Secured(Target::Channel("Lobby".into())))
        .await;
    let (_, lines) = public_channels(&mut root, None).await;
    assert_eq!(lines, ["Lobby: public"]);
    kim.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::List { description: None },
    });
    kim.wait_say(
        "Lobby is a public channel: it is on the public list by its name, and anyone can join it.",
    )
    .await;
    root.send(Command::AskToJoin("Lobby".into()));
    root.wait_say("There is no private channel called Lobby on the public list.")
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_server_staff_list_a_channel_on_a_server_as_it_starts() {
    // The tests' servers let everyone make public channels unless their
    // config has channel rules: this one is as a server starts.
    let server = start_server_configured(
        "example.org",
        false,
        true,
        "\n[channels]\nprivate_per_account = 25\n",
    )
    .await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut root = Client::logged_in(&server, "Rae").await;
    for (client, name) in [(&mut kim, "Den"), (&mut root, "Loft")] {
        client.send(Command::CreatePrivateChannel(name.into()));
        client
            .wait(|e| *e == Event::Secured(Target::Channel(name.into())))
            .await;
        client.send(Command::Moderate {
            channel: name.into(),
            what: Moderate::List { description: None },
        });
    }
    kim.wait_say("Only server staff can put a channel on this server's public list.")
        .await;
    root.wait_say("Loft is on example.org's public list as Loft, with no description.")
        .await;
    let (_, lines) = public_channels(&mut kim, None).await;
    assert_eq!(lines, ["Loft: private"]);
    // Nothing of Kim's channel shows in her own list of channels.
    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Unlist,
    });
    kim.wait_say("Den is not on the public list.").await;
}

/// A new channel lives on its own server only. `&` and `#` in front of
/// a name say which kind is meant, and neither is part of the name.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_channel_is_on_its_server_only() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let local = |channels: &[hermod_proto::ChannelInfo], name: &str| {
        channels
            .iter()
            .find(|c| c.name == name)
            .map(|c| (c.local, c.on.clone()))
    };
    let here = Some((true, Some("example.org".to_string())));

    kim.send(Command::CreateChannel("Lobby".into()));
    kim.wait_say(
        "Created Lobby, a public channel on this server only. The server can see who is in it.",
    )
    .await;
    let (channels, _) = kim.wait_lists(|c, _| local(c, "Lobby").is_some()).await;
    assert_eq!(local(&channels, "Lobby"), here);
    // The sign is not part of the name.
    kim.send(Command::CreateChannel("&Yard".into()));
    kim.wait_say("Created Yard, a public channel on this server only.")
        .await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    kim.wait_say("Created the private channel Den, on this server only.")
        .await;
    let (channels, _) = kim.wait_lists(|c, _| local(c, "Den").is_some()).await;
    assert_eq!(local(&channels, "Yard"), here);
    assert_eq!(local(&channels, "Den"), here);

    // Its rules say so, and so does what the app says of it.
    kim.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Show,
    });
    kim.wait_say("On this server only: people on other servers cannot find or join it.")
        .await;

    // A link to it is one for this server's accounts.
    kim.send(Command::ChannelLink("Lobby".into()));
    let Event::ChannelLink { link, .. } =
        kim.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    assert!(link.starts_with(&format!(
        "https://{}/open#local-channel/example.org/Lobby",
        server.addr
    )));
    let opened = link.parse::<hermod_proto::ChannelLink>().unwrap();
    assert!(opened.local && opened.key.is_none() && opened.name == "Lobby");

    // Found by its bare name or with &, and not with #: no channel of
    // that name is open to other servers.
    sam.send(Command::AddChannel("#Lobby".into()));
    sam.wait_say("There is no channel called Lobby that is open to other servers.")
        .await;
    sam.send(Command::AddChannel("&nothing".into()));
    sam.wait_say("There is no channel called nothing that is on this server only.")
        .await;
    sam.send(Command::AddChannel("&lobby".into()));
    sam.wait_say("Added Lobby, a public channel on this server only.")
        .await;
    sam.send(Command::JoinLink(link));
    sam.wait_say("Lobby is already in your channels").await;

    // The signs are refused where they do not belong.
    for (typed, said) in [
        (
            "&Yard@example.org",
            "A channel written with & is on one server only",
        ),
        ("&&Yard", "A channel's name cannot start with &."),
        ("##Yard", "A channel's name cannot start with #."),
    ] {
        kim.send(Command::CreateChannel(typed.into()));
        kim.wait_say(said).await;
    }

    // This server talks to no other: nothing on it is made for other
    // servers, or opened to them.
    let alone = "This server does not talk to other servers, so its channels live on it only.";
    kim.send(Command::CreateChannel("#Wide".into()));
    kim.wait_say(alone).await;
    kim.send(Command::NewChannel(engine::NewChannel {
        name: "Wide".into(),
        open: true,
        ..Default::default()
    }));
    kim.wait_say(alone).await;
    kim.send(Command::NewChannel(engine::NewChannel {
        name: "Wider".into(),
        invite_only: true,
        open: true,
        ..Default::default()
    }));
    kim.wait_say(alone).await;
    kim.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::OpenToServers,
    });
    kim.wait_say(&format!("Could not open Lobby to other servers: {alone}"))
        .await;
    // Only an owner opens one.
    sam.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::OpenToServers,
    });
    sam.wait_say("owner").await;
    let (channels, _) = kim.wait_lists(|c, _| local(c, "Lobby").is_some()).await;
    assert_eq!(local(&channels, "Lobby"), here);
    assert!(local(&channels, "Wide").is_none() && local(&channels, "Wider").is_none());
}

/// Channels of one name are told apart: by their kind, by who made
/// them, and by a nickname of the account's own.
#[tokio::test(flavor = "multi_thread")]
async fn channels_of_one_name_are_told_apart() {
    use hermod_core::commands::channel_spoken;
    let server = start_server().await;
    let mut root = Client::logged_in(&server, "Rae").await;
    root.send(Command::CreateChannel("Help".into()));
    root.wait_say("Created Help, a public channel on this server only.")
        .await;
    // A public name that looks like another is refused, and the app
    // says which: these are Cyrillic letters.
    root.send(Command::CreateChannel("\u{41d}\u{435}lp".into()));
    root.wait_say("That name looks too much like Help, which already exists.")
        .await;

    // Sam logs in after that. The app gets the server's public list by
    // itself, and shows none of it.
    let mut sam = Client::logged_in(&server, "Sam").await;
    sam.send(Command::AddChannel("&nothing".into()));
    let first = sam
        .wait(|e| {
            matches!(e, Event::PublicChannels { .. })
                || matches!(e, Event::Say(t) if t.contains("no channel called nothing"))
        })
        .await;
    assert!(matches!(first, Event::Say(_)), "{first:?}");

    // A private channel with a public one's name is asked about
    // first, from the list the app has.
    sam.send(Command::CreatePrivateChannel("help".into()));
    let Event::Confirm { question, command } =
        sam.wait(|e| matches!(e, Event::Confirm { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(
        question,
        "There is already a public channel called Help on this server. Use the name anyway?"
    );
    // So is one whose name only looks like it.
    sam.send(Command::NewChannel(engine::NewChannel {
        name: "\u{41d}\u{435}lp".into(),
        invite_only: true,
        ..Default::default()
    }));
    let Event::Confirm {
        question: looks, ..
    } = sam.wait(|e| matches!(e, Event::Confirm { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(looks, question);
    // Nothing was made, and a name no public channel has is not asked
    // about.
    sam.send(Command::CreatePrivateChannel("Den".into()));
    let first = sam
        .wait(|e| {
            matches!(e, Event::Confirm { .. })
                || matches!(e, Event::Say(t) if t.contains("Created the private channel"))
        })
        .await;
    assert!(
        matches!(&first, Event::Say(t) if t.starts_with("Created the private channel Den, on this server only.")),
        "{first:?}"
    );
    let (channels, _) = sam
        .wait_lists(|c, _| c.iter().any(|c| c.name == "Den"))
        .await;
    assert_eq!(channels.len(), 1, "{channels:?}");
    // Yes sends what the app held back.
    assert!(
        matches!(&*command, Command::NewChannel(new) if new.anyway && new.invite_only && !new.open),
        "{command:?}"
    );
    sam.send(*command);
    sam.wait_say("Created the private channel help, on this server only.")
        .await;

    // Its row says what it is and who made it.
    let (channels, _) = sam
        .wait_lists(|c, _| c.iter().any(|c| c.name == "help" && c.maker.is_some()))
        .await;
    let help = channels.iter().find(|c| c.name == "help").unwrap();
    assert_eq!(help.maker.as_deref(), Some("sam@example.org"));
    assert_eq!(
        channel_spoken(help),
        "help, private, made by you, this server only"
    );

    // Kim is in the public one, and is invited to the other: the
    // invitation says what it is, and who made it.
    let mut kim = Client::logged_in(&server, "Kim").await;
    kim.send(Command::AddChannel("Help".into()));
    kim.wait_say("Added Help, a public channel on this server only.")
        .await;
    befriend(&mut kim, &mut sam).await;
    sam.send(Command::InviteToChannel {
        channel: "help".into(),
        who: "Kim".into(),
    });
    kim.wait_say(
        "Sam invites you to help. A private channel made by sam@example.org. It is not one of example.org's own channels.",
    )
    .await;
    let Event::Invitations { waiting, .. } = kim
        .wait(|e| matches!(e, Event::Invitations { waiting, .. } if !waiting.is_empty()))
        .await
    else {
        unreachable!()
    };
    // As the directory writes the name.
    assert_eq!(waiting[0].maker.as_deref(), Some("Sam@example.org"));
    assert_eq!(waiting[0].on, "example.org");
    assert!(waiting[0].private);
    kim.send(Command::AcceptInvitation(waiting[0].id.clone()));

    // Both are in the list, each with its kind.
    let (channels, _) = kim
        .wait_lists(|c, _| c.iter().any(|c| c.private && c.maker.is_some()))
        .await;
    let mut said: Vec<String> = channels.iter().map(channel_spoken).collect();
    said.sort();
    assert_eq!(
        said,
        [
            "Help, public, this server only",
            "help (2), private, made by Sam, this server only"
        ]
    );
    let private = channels.iter().find(|c| c.private).unwrap().name.clone();

    // A nickname comes first. It is kept with the account's settings.
    kim.send(Command::SetNickname {
        channel: private.clone(),
        nickname: Some("Friends".into()),
    });
    kim.wait_say("Friends is your nickname for help (2) now. It is kept on your own devices only.")
        .await;
    let (channels, _) = kim
        .wait_lists(|c, _| c.iter().any(|c| c.nickname.is_some()))
        .await;
    assert_eq!(
        channel_spoken(channels.iter().find(|c| c.private).unwrap()),
        "Friends (help (2), private, made by Sam, this server only)"
    );
    kim.send(Command::SetNickname {
        channel: "Nowhere".into(),
        nickname: Some("Friends".into()),
    });
    kim.wait_say("Nowhere is not in your channels.").await;

    // Another device of the account gets it, and who made the channel.
    let mut phone = Client::start(&server, "Kim", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    kim.wait(|e| *e == Event::LinkRequested).await;
    kim.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    phone
        .wait_lists(|c, _| {
            c.iter().any(|c| {
                c.nickname.as_deref() == Some("Friends")
                    && c.maker.as_deref() == Some("sam@example.org")
            })
        })
        .await;
    // Taken away on one device, it is gone on the other.
    phone.send(Command::SetNickname {
        channel: private.clone(),
        nickname: None,
    });
    phone.wait_say("help (2) has no nickname now.").await;
    kim.wait_lists(|c, _| c.iter().all(|c| c.nickname.is_none()))
        .await;

    // A link says what the channel is and who made it, and the app asks
    // before joining.
    sam.send(Command::ChannelLink("help".into()));
    let Event::ChannelLink { link, .. } =
        sam.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    let mut bo = Client::logged_in(&server, "Bo").await;
    bo.send(Command::AskJoinLink(link.clone()));
    let Event::Confirm { question, command } =
        bo.wait(|e| matches!(e, Event::Confirm { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(
        question,
        "Join help? A private channel made by sam@example.org. It is not one of example.org's own channels."
    );
    assert_eq!(*command, Command::JoinLink(link));
    root.send(Command::ChannelLink("Help".into()));
    let Event::ChannelLink { link, .. } =
        root.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };
    bo.send(Command::AskJoinLink(link));
    let Event::Confirm { question, .. } = bo.wait(|e| matches!(e, Event::Confirm { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(question, "Join Help? One of example.org's public channels.");
    // What is not a channel link is not asked about.
    bo.send(Command::AskJoinLink("hello".into()));
    let first = bo
        .wait(|e| matches!(e, Event::Confirm { .. } | Event::Say(_)))
        .await;
    assert!(matches!(first, Event::Say(_)), "{first:?}");
    // Nothing was joined before the answer. Yes joins.
    let (channels, _) = bo.wait_lists(|_, _| true).await;
    assert!(channels.is_empty(), "{channels:?}");
    bo.send(*command);
    let (channels, _) = bo
        .wait_lists(|c, _| c.iter().any(|c| c.name == "help" && c.maker.is_some()))
        .await;
    let said = channel_spoken(&channels[0]);
    assert!(
        said.starts_with("help, private, made by ") && said.ends_with(", this server only"),
        "{said}"
    );
    assert_eq!(channels[0].maker.as_deref(), Some("sam@example.org"));
}

fn binding_confirmation(e: &hermod_proto::RoomEvent) -> bool {
    matches!(e, hermod_proto::RoomEvent::Group { answer, .. }
        if matches!(**answer, hermod_proto::wire::Event::Bound { .. }))
}

/// A rules notification reopens the room. A signed State broadcast can
/// beat the acknowledgement of the new binding on that same connection.
#[tokio::test(flavor = "multi_thread")]
async fn an_announcement_before_binding_confirmation_does_not_stall_the_room() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let general = share_channel(&mut kim, &mut sam, "General").await;
    let (state, _) = hub.current_removal_state("Kim");
    let bound = hub.hold_next("Kim", binding_confirmation);
    hub.tell(
        "Kim",
        hermod_proto::RoomEvent::Due {
            room: state.position.group.room,
            id: 1,
            carry: false,
            due: hermod_proto::due::Due::Rules,
        },
    );
    let bound = tokio::time::timeout(WAIT, bound).await.unwrap().unwrap();
    hub.repeat_state("Kim");
    hub.tell("Kim", bound);
    sam.send(Command::SendMessage {
        to: general,
        text: "back in".into(),
        reply_to: None,
    });
    kim.wait(|e| {
        assert!(!matches!(e, Event::Say(t) if t.contains("waiting for a verified update")));
        text_of(e).as_deref() == Some("back in")
    })
    .await;
}

/// The server can finish saving a turn between Opened and the history
/// response. Its live notification and the page describe the same turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_recording_announced_during_reconnect_counts_once_in_catch_up() {
    reconnect_with_recording(true, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_newer_than_the_inflight_missed_page_is_fetched() {
    reconnect_with_recording(false, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_voice_reply_explains_the_reconnect_and_retries_the_page() {
    reconnect_with_recording(false, true).await;
}

async fn reconnect_with_recording(before_binding: bool, lose_page: bool) {
    use hermod_proto::RoomEvent;
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    // Only the lost page case reconnects the account. Keep Sam's device
    // keys so that the same device can open the missing recording.
    let directory = tempfile::tempdir().unwrap();
    let mut sam = if lose_page {
        Client::with_keys(&hub.addr, "Sam", &directory.path().join("sam.db")).await
    } else {
        Client::logged_in(&hub.addr, "Sam").await
    };
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    sam.send(Command::SetConnected(den.clone(), false));
    sam.wait_say("Disconnected Den. You stay a member.").await;
    kim.wait_lists(|c, _| {
        c.iter()
            .any(|c| c.name == "Den" && c.online == 0 && c.can_hear == 0)
    })
    .await;
    let stored = hub.hold_next("Kim", |e| matches!(e, RoomEvent::TurnStored { .. }));
    kim.send(Command::TalkStart(den.clone()));
    assert_eq!(kim.wait(is_talking).await, talking(true, &den));
    // A recorded turn must exceed the server's half-second minimum.
    tokio::time::sleep(Duration::from_millis(800)).await;
    kim.send(Command::TalkStop);
    assert_eq!(kim.wait(is_talking).await, talking(false, &den));
    let stored = tokio::time::timeout(WAIT, stored).await.unwrap().unwrap();
    let reply = if before_binding {
        hub.hold_next("Sam", binding_confirmation)
    } else {
        hub.hold_next("Sam", |e| matches!(e, RoomEvent::Missed { .. }))
    };
    sam.send(Command::SetConnected(den.clone(), true));
    sam.wait_say("Connected Den.").await;
    let mut reply = tokio::time::timeout(WAIT, reply).await.unwrap().unwrap();
    if let RoomEvent::Missed { turns, more, .. } = &mut reply {
        // Deliver a snapshot taken just before the server saved this
        // turn. A request from the same cursor will now see it.
        assert_eq!(turns.len(), 1);
        assert!(!*more);
        turns.clear();
    }
    hub.tell("Sam", stored);
    if lose_page {
        // No reply. Wait for the product's 30-second deadline and
        // require the real page from the reopened room, exactly once.
        drop(reply);
        sam.wait_up_to(
            Duration::from_secs(30) + WAIT,
            |e| matches!(e, Event::Say(s) if s.contains("did not return missed voice messages")),
        )
        .await;
        sam.wait(|e| *e == Event::Reconnecting).await;
    } else {
        hub.tell("Sam", reply);
    }
    sam.wait_all(&[
        &|e| matches!(e, Event::Say(s) if s == "Caught up: 1 missed voice message in Den."),
        &|e| matches!(e, Event::Missed(counts) if counts.iter().any(|(t, n)| *t == den && *n == 1)),
    ])
    .await;
}

/// A disconnected channel stays in the lists and the account stays a
/// member, while nothing comes from it and nobody counts the account
/// among those who can hear. Connected again, what was said comes from
/// the channel's history.
#[tokio::test(flavor = "multi_thread")]
async fn a_disconnected_channel_brings_nothing_until_it_is_connected_again() {
    use hermod_core::commands::Item;
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    kim.wait_say("Created the private channel Den").await;
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    kim.send(Command::InviteToChannel {
        channel: "Den".into(),
        who: "Sam".into(),
    });
    kim.wait_say("Invited Sam to Den").await;
    sam.wait_say("Kim invites you to Den").await;
    accept_invitation(&mut sam, "Den").await;
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    sam.wait_online("Den", 1).await;
    kim.wait_lists(|c, _| {
        c.iter()
            .any(|c| c.name == "Den" && c.can_hear == 1 && c.online == 1)
    })
    .await;

    // A contact is not disconnected, and Solo is for contacts.
    sam.send(Command::SetConnected(echo(), false));
    sam.wait_say("Only channels are connected and disconnected.")
        .await;
    sam.send(Command::Solo(Some(den.clone())));
    sam.wait_say("Solo is for contacts. To stop hearing Den, disconnect it or mute its voice.")
        .await;
    sam.send(Command::SetConnected(den.clone(), true));
    sam.wait_say("Den is connected already.").await;

    // Sam disconnects it. It stays in his lists, and says so.
    sam.send(Command::SetConnected(den.clone(), false));
    sam.wait_say("Disconnected Den. You stay a member.").await;
    let (channels, _) = sam
        .wait_lists(|c, _| c.iter().any(|c| c.disconnected))
        .await;
    let label = Item::Channel(channels[0].clone()).label();
    assert!(label.contains(": channel, disconnected"), "{label}");
    sam.send(Command::SetConnected(den.clone(), false));
    sam.wait_say("Den is disconnected already.").await;

    // Kim does not count him: not among those who can hear, and not as
    // online there.
    kim.wait_lists(|c, _| {
        c.iter()
            .any(|c| c.name == "Den" && c.can_hear == 0 && c.online == 0)
    })
    .await;
    kim.send(Command::WhoCanHear(den.clone()));
    let Event::Audience {
        hearers,
        disconnected,
        ..
    } = kim.wait(|e| matches!(e, Event::Audience { .. })).await
    else {
        unreachable!()
    };
    assert!(hearers.is_empty(), "{hearers:?}");
    assert_eq!(disconnected.len(), 1, "{disconnected:?}");
    assert!(disconnected[0].to_lowercase().contains("sam"));

    // Kim writes and talks there. None of it reaches Sam, and what
    // needs the channel open says that it is disconnected.
    kim.send(Command::SendMessage {
        to: den.clone(),
        text: "anyone there".into(),
        reply_to: None,
    });
    // The automatic admission check has finished. A disconnected
    // member does not require a second press to override a warning.
    kim.send(Command::TalkStart(den.clone()));
    kim.wait(|e| {
        assert!(
            !matches!(e, Event::Warning(_)),
            "unexpected warning after admission"
        );
        *e == talking(true, &den)
    })
    .await;
    // Hold the button for a voice message long enough to keep.
    tokio::time::sleep(Duration::from_millis(800)).await;
    kim.send(Command::TalkStop);
    kim.wait(|e| *e == talking(false, &den)).await;
    sam.send(Command::TalkStart(den.clone()));
    let first = sam
        .wait(|e| {
            matches!(e, Event::Item { .. } | Event::Missed(_))
                || matches!(e, Event::Say(t) if t.contains("is disconnected"))
        })
        .await;
    assert_eq!(
        first,
        Event::Say("Den is disconnected. Connect it first.".into())
    );
    sam.send(Command::SendMessage {
        to: den.clone(),
        text: "hello".into(),
        reply_to: None,
    });
    sam.wait_say("Den is disconnected. Connect it first.").await;
    assert!(!sam.played().iter().any(|p| p == "frame 1"));

    // Connected again, he is let in as the member he is, and what was
    // said comes from the channel's history: the message, and the voice
    // message as one he missed.
    sam.send(Command::SetConnected(den.clone(), true));
    sam.wait_say("Connected Den.").await;
    let missed = den.clone();
    sam.wait_all(&[
        &|e| {
            matches!(e, Event::Say(t)
                if t == "Caught up: 1 missed voice message in Den. 1 new message in Den.")
        },
        &move |e| {
            matches!(e, Event::Missed(counts) if counts.iter().any(|(t, n)| *t == missed && *n == 1))
        },
    ])
    .await;
    sam.send(Command::History(den.clone()));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    assert!(
        items.iter().any(|i| i.line().ends_with("anyone there")),
        "{items:?}"
    );
    let (channels, _) = sam
        .wait_lists(|c, _| {
            c.iter()
                .any(|c| c.name == "Den" && !c.disconnected && c.can_hear == 1)
        })
        .await;
    assert_eq!(channels.len(), 1);
    // And Kim counts him again.
    kim.wait_lists(|c, _| c.iter().any(|c| c.name == "Den" && c.can_hear == 1))
        .await;
    kim.send(Command::WhoCanHear(den));
    let Event::Audience {
        hearers,
        disconnected,
        ..
    } = kim.wait(|e| matches!(e, Event::Audience { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(hearers.len(), 1);
    assert!(disconnected.is_empty(), "{disconnected:?}");
}

/// Disconnecting a channel is the account's setting: every device of
/// the account follows it.
#[tokio::test(flavor = "multi_thread")]
async fn every_device_of_an_account_follows_a_disconnected_channel() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut laptop = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut laptop, "Lobby").await;
    let mut phone = Client::start(&server, "Sam", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    laptop.wait(|e| *e == Event::LinkRequested).await;
    laptop.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    phone.wait(|e| *e == Event::Secured(lobby.clone())).await;
    // Ask for the same two verified devices as before. A missing list
    // update must fail the test rather than polling indefinitely.
    let hearers = settled!(hearers_of(&mut kim, &lobby).await, |people| {
        people.iter().any(|h| h.devices == 2)
    });
    assert!(
        hearers.iter().any(|h| h.devices == 2),
        "Sam's two devices were not verified: {hearers:?}"
    );
    kim.wait_lists(|c, _| c.iter().any(|c| c.name == "Lobby" && c.can_hear == 1))
        .await;

    // Disconnected on the laptop, it is on the phone too: nothing comes
    // to either.
    laptop.send(Command::SetConnected(lobby.clone(), false));
    laptop.wait_say("Disconnected Lobby.").await;
    phone
        .wait_lists(|c, _| c.iter().any(|c| c.name == "Lobby" && c.disconnected))
        .await;
    kim.wait_lists(|c, _| {
        c.iter()
            .any(|c| c.name == "Lobby" && c.can_hear == 0 && c.online == 0)
    })
    .await;
    kim.send(Command::SendMessage {
        to: lobby.clone(),
        text: "anyone there".into(),
        reply_to: None,
    });
    kim.wait(|e| matches!(e, Event::Item { item, .. } if item.own && item.seq > 0))
        .await;
    for device in [&mut laptop, &mut phone] {
        device.send(Command::Who("Lobby".into()));
        let first = device
            .wait(|e| {
                matches!(e, Event::Item { .. })
                    || matches!(e, Event::Say(t) if t.contains("is disconnected"))
            })
            .await;
        assert!(matches!(first, Event::Say(_)), "{first:?}");
    }

    // Connected on the phone, it is on the laptop too, and both get
    // what was said.
    phone.send(Command::SetConnected(lobby.clone(), true));
    phone.wait_say("Connected Lobby.").await;
    for device in [&mut phone, &mut laptop] {
        device.wait_say("1 new message in Lobby.").await;
        device
            .wait_lists(|c, _| c.iter().any(|c| c.name == "Lobby" && !c.disconnected))
            .await;
    }
    kim.wait_lists(|c, _| c.iter().any(|c| c.name == "Lobby" && c.can_hear == 1))
        .await;
}

/// How many voices this client has played from their start.
fn voices_played(client: &Client) -> usize {
    client.played().iter().filter(|p| *p == "frame 1").count()
}

/// Listening to one channel at a time: only the selected channel is
/// heard live. The others stay connected, their messages arrive, and
/// their voice is kept as missed voice messages. The other members count
/// the account as hearing the selected channel only.
#[tokio::test(flavor = "multi_thread")]
async fn one_channel_at_a_time_plays_the_selected_channel_only() {
    use hermod_core::engine::{ListenAct, ListenMode};
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let hears = |name: &'static str, n: u32| {
        move |c: &[hermod_proto::ChannelInfo], _: &[hermod_proto::ContactInfo]| {
            c.iter().any(|c| c.name == name && c.can_hear == n)
        }
    };

    // All channels to start with, and the apps are told.
    sam.send(Command::Listen(ListenAct::Show));
    sam.wait_say("Listening to all channels: every connected channel is heard.")
        .await;
    kim.wait_lists(hears("Lobby", 1)).await;
    kim.wait_lists(hears("Den", 1)).await;

    sam.send(Command::Select(Some(lobby.clone())));
    sam.send(Command::Listen(ListenAct::Mode(ListenMode::One)));
    sam.wait_say("Listening to one channel at a time.").await;
    sam.wait(|e| {
        matches!(
            e,
            Event::Listening {
                mode: ListenMode::One,
                ..
            }
        )
    })
    .await;
    sam.send(Command::Listen(ListenAct::Mode(ListenMode::One)));
    sam.wait_say("You are listening to one channel at a time already.")
        .await;

    // Kim counts him in the selected channel only, and is told why.
    kim.wait_lists(hears("Den", 0)).await;
    kim.wait_lists(hears("Lobby", 1)).await;
    kim.send(Command::WhoCanHear(den.clone()));
    let Event::Audience {
        hearers, elsewhere, ..
    } = kim.wait(|e| matches!(e, Event::Audience { .. })).await
    else {
        unreachable!()
    };
    assert!(hearers.is_empty(), "{hearers:?}");
    assert_eq!(elsewhere.len(), 1, "{elsewhere:?}");

    // A message in the other channel arrives. Voice there is not played:
    // it is kept as a missed voice message.
    kim.send(Command::SendMessage {
        to: den.clone(),
        text: "over here".into(),
        reply_to: None,
    });
    sam.wait(|e| text_of(e).as_deref() == Some("over here"))
        .await;
    kim.send(Command::TalkStart(den.clone()));
    assert_eq!(kim.wait(is_talking).await, talking(true, &den));
    // Longer than the shortest talking the server keeps, counted from
    // when it gives the floor.
    tokio::time::sleep(Duration::from_millis(1000)).await;
    kim.send(Command::TalkStop);
    assert_eq!(kim.wait(is_talking).await, talking(false, &den));
    let missed = den.clone();
    sam.wait(|e| {
        matches!(e, Event::Missed(counts) if counts.iter().any(|(t, n)| *t == missed && *n == 1))
    })
    .await;
    assert_eq!(voices_played(&sam), 0, "{:?}", sam.played());

    // The selected channel is heard.
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    release_after_grant(&mut kim, &lobby).await;
    sam.wait_say("Kim done").await;
    assert_eq!(voices_played(&sam), 1, "{:?}", sam.played());

    // Selecting the other channel makes it the live one at once, with
    // nothing to connect, and the count follows.
    sam.send(Command::Select(Some(den.clone())));
    kim.send(Command::TalkStart(den.clone()));
    sam.wait_say("Kim talking in Den").await;
    release_after_grant(&mut kim, &den).await;
    sam.wait_say("Kim done").await;
    assert_eq!(voices_played(&sam), 2, "{:?}", sam.played());
    kim.wait_lists(hears("Den", 1)).await;
    kim.wait_lists(hears("Lobby", 0)).await;

    // Back to all channels: both are heard, and both count.
    sam.send(Command::Listen(ListenAct::Mode(ListenMode::All)));
    sam.wait_say("Listening to all channels.").await;
    kim.wait_lists(hears("Lobby", 1)).await;
    kim.wait_lists(hears("Den", 1)).await;
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    release_after_grant(&mut kim, &lobby).await;
    sam.wait_say("Kim done").await;
    assert_eq!(voices_played(&sam), 3, "{:?}", sam.played());
}

/// Someone with a device in a channel now hears it, whatever their
/// account said before: one that disconnected the channel, left it and
/// joined it again is counted among those who can hear, though no word
/// that it connected again ever came.
#[tokio::test(flavor = "multi_thread")]
async fn someone_in_a_channel_now_counts_as_hearing_it() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let hears = |n: u32| {
        move |c: &[hermod_proto::ChannelInfo], _: &[hermod_proto::ContactInfo]| {
            c.iter().any(|c| c.name == "Den" && c.can_hear == n)
        }
    };
    kim.wait_lists(hears(1)).await;
    sam.send(Command::SetConnected(den.clone(), false));
    kim.wait_lists(hears(0)).await;
    sam.send(Command::Remove(den.clone()));
    sam.wait_say("Left Den.").await;
    kim.wait_say("Sam left Den.").await;
    sam.send(Command::AddChannel("den".into()));
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    kim.wait_lists(hears(1)).await;
}

/// The push-to-talk key follows a voice only while that voice is
/// heard. One that Solo for a contact silences, or whose channel this device
/// disconnects, lets go of the key at once, and the apps are told: they
/// take where the key talks from what they were told last.
#[tokio::test(flavor = "multi_thread")]
async fn the_key_lets_go_of_a_voice_that_is_no_longer_heard() {
    use hermod_core::engine::ListenAct;
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let held = |want: Option<Target>| move |e: &Event| matches!(e, Event::TalkTargets { held, .. } if *held == want);
    sam.send(Command::Select(Some(lobby.clone())));
    sam.send(Command::Listen(ListenAct::Hold(30)));
    sam.wait_say("The hold time is 30 seconds.").await;
    sam.send(Command::Listen(ListenAct::TalkBack(true)));
    sam.wait_say("Talk back to the last channel heard is on.")
        .await;

    // Kim talks in Den, and the key goes there. Sam turns Solo on for
    // a contact while Kim still talks: the voice goes quiet, and the
    // key is back at the Lobby at once, said and told.
    kim.send(Command::TalkStart(den.clone()));
    sam.wait(held(Some(den.clone()))).await;
    sam.send(Command::Solo(Some(echo())));
    sam.wait_all(&[
        &held(None),
        &|e| matches!(e, Event::Say(t) if t == "Back to Lobby."),
    ])
    .await;
    sam.send(Command::Talk);
    sam.wait(|e| *e == talking(true, &lobby)).await;
    sam.send(Command::TalkStop);
    assert_eq!(sam.wait(is_talking).await, talking(false, &lobby));
    // The silenced voice ends: no hold time starts for it.
    kim.send(Command::TalkStop);
    kim.wait(|e| *e == talking(false, &den)).await;
    sam.send(Command::Solo(None));
    sam.wait_say("Solo off: every conversation is heard.").await;
    // Once what Sam just said is sent.
    tokio::time::sleep(Duration::from_millis(700)).await;
    sam.send(Command::Talk);
    assert_eq!(sam.wait(is_talking).await, talking(true, &lobby));
    sam.send(Command::TalkStop);
    assert_eq!(sam.wait(is_talking).await, talking(false, &lobby));

    // The same when the voice's channel is disconnected on this device
    // while it plays.
    kim.send(Command::TalkStart(den.clone()));
    sam.wait(held(Some(den.clone()))).await;
    sam.send(Command::SetConnected(den.clone(), false));
    sam.wait(held(None)).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    sam.send(Command::Talk);
    assert_eq!(sam.wait(is_talking).await, talking(true, &lobby));
    sam.send(Command::TalkStop);
    assert_eq!(sam.wait(is_talking).await, talking(false, &lobby));
    kim.send(Command::TalkStop);
}

/// A channel held for the push-to-talk key is let go when the
/// connection is lost, and the apps are told: the next connection
/// holds none, and would not say so by itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_lets_go_of_the_held_channel() {
    use hermod_core::engine::ListenAct;
    let mut server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let held = |want: Option<Target>| move |e: &Event| matches!(e, Event::TalkTargets { held, .. } if *held == want);
    sam.send(Command::Select(Some(lobby.clone())));
    sam.send(Command::Listen(ListenAct::Hold(30)));
    sam.wait_say("The hold time is 30 seconds.").await;
    sam.send(Command::Listen(ListenAct::TalkBack(true)));
    sam.wait_say("Talk back to the last channel heard is on.")
        .await;
    kim.send(Command::TalkStart(den.clone()));
    sam.wait(held(Some(den.clone()))).await;

    // The server goes while Kim talks. Den is held no longer, before
    // the 30 seconds are over.
    server.kill();
    // A server gone without a word is noticed once nothing came from it
    // for QUIC_SILENCE, twenty seconds, looked at every two: about 22 to
    // 26 seconds after it went here. The hold runs from Kim's last voice,
    // before then, and cannot be over before 30.
    sam.wait_up_to(Duration::from_secs(29), held(None)).await;
}

/// Scanning and talking back: after a voice on a channel, the
/// push-to-talk key talks there for the hold time, then to the selected
/// conversation again, and each move is announced.
#[tokio::test(flavor = "multi_thread")]
async fn scanning_and_talking_back_hold_the_push_to_talk_key() {
    use hermod_core::engine::{ListenAct, ListenMode, SwitchAnnounce};
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let held = |want: Option<Target>| move |e: &Event| matches!(e, Event::TalkTargets { held, .. } if *held == want);
    sam.send(Command::Select(Some(lobby.clone())));
    sam.wait(|e| {
        matches!(
            e,
            Event::TalkTargets {
                selected: Some(_),
                ..
            }
        )
    })
    .await;

    // With all channels and talking back off, as an account starts, a
    // voice elsewhere moves nothing.
    kim.send(Command::TalkStart(den.clone()));
    sam.wait_say("Kim talking in Den").await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
    sam.send(Command::Talk);
    assert_eq!(sam.wait(is_talking).await, talking(true, &lobby));
    sam.send(Command::TalkStop);
    assert_eq!(sam.wait(is_talking).await, talking(false, &lobby));

    // Talking back on, with a hold time of ten seconds: Sam talks in it,
    // and what he does there fits in it however busy the machine is,
    // as each wait below gives up after five seconds.
    sam.send(Command::Listen(ListenAct::Hold(31)));
    sam.wait_say("The hold time is 0 to 30 seconds.").await;
    sam.send(Command::Listen(ListenAct::Hold(10)));
    sam.wait_say("The hold time is 10 seconds.").await;
    sam.send(Command::Listen(ListenAct::TalkBack(true)));
    sam.wait_say("Talk back to the last channel heard is on.")
        .await;
    kim.send(Command::TalkStart(den.clone()));
    // The move is said, and the apps are told.
    sam.wait_all(&[
        &held(Some(den.clone())),
        &|e| matches!(e, Event::Say(t) if t == "To Den."),
    ])
    .await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
    // During the hold time the key talks to Den.
    sam.send(Command::Talk);
    assert_eq!(sam.wait(is_talking).await, talking(true, &den));
    sam.send(Command::TalkStop);
    assert_eq!(sam.wait(is_talking).await, talking(false, &den));
    // After it, to the selected channel again: said, and told.
    sam.wait_all(&[
        &held(None),
        &|e| matches!(e, Event::Say(t) if t == "Back to Lobby."),
    ])
    .await;
    sam.send(Command::Talk);
    assert_eq!(sam.wait(is_talking).await, talking(true, &lobby));
    sam.send(Command::TalkStop);
    assert_eq!(sam.wait(is_talking).await, talking(false, &lobby));

    // Scanning Den, with a sound in place of the name. The selected
    // channel is heard too.
    sam.send(Command::Listen(ListenAct::TalkBack(false)));
    sam.wait_say("Talk back to the last channel heard is off.")
        .await;
    sam.send(Command::Listen(ListenAct::Scan {
        channels: vec!["Den".into()],
        priority: Some("Den".into()),
        hold: 1,
        announce: SwitchAnnounce::Sound,
    }));
    sam.wait_say(
        "The scan list has 1 channel, Den is the priority channel, and the hold time is 1 second.",
    )
    .await;
    sam.send(Command::Listen(ListenAct::Mode(ListenMode::Scan)));
    sam.wait_say("Scanning 1 channel, one voice at a time.")
        .await;
    sam.wait(|e| {
        matches!(e, Event::Listening { mode: ListenMode::Scan, scan, priority: Some(p), hold: 1, .. }
            if scan == &["Den".to_string()] && p == "Den")
    })
    .await;
    let tones = |c: &Client| {
        c.played()
            .iter()
            .filter(|p| *p == "tone ChannelChanged")
            .count()
    };
    let before = tones(&sam);
    kim.send(Command::TalkStart(den.clone()));
    sam.wait(held(Some(den.clone()))).await;
    kim.send(Command::TalkStop);
    sam.wait(held(None)).await;
    // A sound each way, and nothing said of the move. The apps are told
    // of a move just before its sound plays, so it may come a moment
    // after.
    for _ in 0..50 {
        if tones(&sam) >= before + 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(tones(&sam), before + 2, "{:?}", sam.played());
    assert!(
        !sam.earlier()
            .iter()
            .rev()
            .take(12)
            .any(|e| e.contains("Back to Lobby")),
        "{:?}",
        sam.earlier()
    );
}

/// How an account listens is the account's: its other devices follow.
#[tokio::test(flavor = "multi_thread")]
async fn every_device_of_an_account_listens_the_same_way() {
    use hermod_core::engine::{ListenAct, ListenMode};
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut laptop = Client::logged_in(&server, "Sam").await;
    let _lobby = share_channel(&mut kim, &mut laptop, "Lobby").await;
    let mut phone = Client::start(&server, "Sam", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    laptop.wait(|e| *e == Event::LinkRequested).await;
    laptop.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    // As an account starts: all channels, four seconds, no talking back.
    phone
        .wait(|e| {
            matches!(e, Event::Listening { mode: ListenMode::All, scan, priority: None, hold: 4, talk_back: false, .. }
                if scan.is_empty())
        })
        .await;

    laptop.send(Command::Listen(ListenAct::ScanAdd("lobby".into())));
    laptop
        .wait_say("Added Lobby to the scan list. It has 1 channel.")
        .await;
    laptop.send(Command::Listen(ListenAct::Hold(7)));
    laptop.send(Command::Listen(ListenAct::TalkBack(true)));
    laptop.send(Command::Listen(ListenAct::Mode(ListenMode::Scan)));
    phone
        .wait(|e| {
            matches!(e, Event::Listening { mode: ListenMode::Scan, scan, hold: 7, talk_back: true, .. }
                if scan == &["Lobby".to_string()])
        })
        .await;
    // Taking the channel off the list on the phone reaches the laptop.
    phone.send(Command::Listen(ListenAct::ScanRemove("Lobby".into())));
    phone.wait_say("Took Lobby off the scan list.").await;
    laptop
        .wait(|e| matches!(e, Event::Listening { scan, .. } if scan.is_empty()))
        .await;
    phone.send(Command::Listen(ListenAct::ScanAdd("Nowhere".into())));
    phone.wait_say("Nowhere is not in your channels.").await;
}

/// Connect all and Disconnect all act on every channel at once.
#[tokio::test(flavor = "multi_thread")]
async fn all_channels_are_connected_or_disconnected_at_once() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let _lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let _den = share_channel(&mut kim, &mut sam, "Den").await;

    sam.send(Command::SetAllConnected(true));
    sam.wait_say("Every channel is connected already.").await;
    sam.send(Command::SetAllConnected(false));
    sam.wait_say("Disconnected 2 channels. You stay a member of each.")
        .await;
    sam.wait_lists(|c, _| c.len() == 2 && c.iter().all(|c| c.disconnected))
        .await;
    kim.wait_lists(|c, _| c.iter().all(|c| c.can_hear == 0 && c.online == 0))
        .await;
    sam.send(Command::SetAllConnected(false));
    sam.wait_say("Every channel is disconnected already.").await;
    sam.send(Command::SetAllConnected(true));
    sam.wait_say("Connected 2 channels.").await;
    sam.wait_lists(|c, _| c.len() == 2 && c.iter().all(|c| !c.disconnected))
        .await;
    kim.wait_lists(|c, _| c.iter().all(|c| c.can_hear == 1))
        .await;
}

/// Scanning plays one voice at a time: a voice that starts while
/// another plays is kept as a missed voice message, and the priority
/// channel's voice cuts in on another channel's.
#[tokio::test(flavor = "multi_thread")]
async fn while_scanning_the_priority_channel_cuts_in() {
    use hermod_core::engine::{ListenAct, ListenMode, SwitchAnnounce};
    let server = start_server_for_public_creation().await;
    server.run(&["user", "make-admin", "Bo"], "");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let den = share_channel(&mut bo, &mut sam, "Den").await;
    sam.send(Command::Listen(ListenAct::Scan {
        channels: vec!["Lobby".into(), "Den".into()],
        priority: Some("Den".into()),
        hold: 0,
        announce: SwitchAnnounce::Off,
    }));
    sam.send(Command::Listen(ListenAct::Mode(ListenMode::Scan)));
    sam.wait_say("Scanning 2 channels, one voice at a time.")
        .await;
    let missed = |n: u32| {
        let lobby = lobby.clone();
        move |e: &Event| matches!(e, Event::Missed(counts) if counts.iter().any(|(t, m)| *t == lobby && *m == n))
    };

    // Kim is heard in Lobby until Bo talks in the priority channel.
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    bo.send(Command::TalkStart(den.clone()));
    sam.wait_say("Den cuts in. What Kim was saying is kept as a missed voice message.")
        .await;
    sam.wait_say("Bo talking in Den").await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    kim.send(Command::TalkStop);
    kim.wait(|e| *e == talking(false, &lobby)).await;
    sam.wait(missed(1)).await;

    // While Bo talks, another voice in Lobby is not played either, and
    // nothing is said of it: it waits as a missed voice message. Kim
    // talks for longer than the shortest talking the server keeps, which
    // it counts from when it gives her the floor: her app says she is
    // talking before that.
    kim.send(Command::TalkStart(lobby.clone()));
    assert_eq!(kim.wait(is_talking).await, talking(true, &lobby));
    tokio::time::sleep(Duration::from_millis(1000)).await;
    kim.send(Command::TalkStop);
    let first = sam
        .wait(|e| {
            matches!(e, Event::Missed(_))
                || matches!(e, Event::Say(t) if t.contains("talking in Lobby"))
        })
        .await;
    assert!(missed(2)(&first), "{first:?}");
    bo.send(Command::TalkStop);
    sam.wait_say("Bo done").await;

    // With nothing playing, Lobby is heard again.
    kim.send(Command::TalkStart(lobby.clone()));
    sam.wait_say("Kim talking in Lobby").await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
}

/// What `client` is told of who can hear `channel`.
async fn hearers_of(client: &mut Client, channel: &Target) -> Vec<engine::Hearer> {
    client.send(Command::WhoCanHear(channel.clone()));
    match client.wait(|e| matches!(e, Event::Audience { .. })).await {
        Event::Audience { hearers, .. } => hearers,
        _ => unreachable!(),
    }
}

/// A guest pass: whoever joins with it is a member until it ends. The
/// guest is told when, the channel's members see it, the server puts
/// the guest out at the end, and the members' devices take the guest
/// out of the group, which gives it fresh keys: the channel keeps its
/// key. An admin can make a guest a member whose time does not end.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_pass_ends_and_the_guest_is_taken_out() {
    use engine::LinkTerms;
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let moderate = |what| Command::Moderate {
        channel: "Den".into(),
        what,
    };
    let pass = |guest| LinkTerms {
        uses: Some(1),
        guest: Some(guest),
        ..LinkTerms::default()
    };
    let guest_in = |name: &'static str| {
        move |channels: &[hermod_proto::ChannelInfo], _: &[hermod_proto::ContactInfo]| {
            channels
                .iter()
                .any(|c| c.name == name && c.guest_until.is_some())
        }
    };

    // No guest pass lasts more than 30 days.
    kim.send(Command::CreateChannelLink {
        channel: "Den".into(),
        terms: pass(31 * 86_400),
    });
    kim.wait_say("A guest pass lasts at most 30 days.").await;
    let (hour, about) = invite_link(&mut kim, "Den", pass(3600)).await;
    assert_eq!(
        about,
        "It lasts 7 days and lets 1 person in. Whoever joins with it is a guest for 1 hour."
    );
    let (short, _) = invite_link(&mut kim, "Den", pass(6)).await;
    let links = invite_links(&mut kim, "Den").await;
    assert_eq!(
        links.iter().map(|l| l.guest).collect::<Vec<_>>(),
        [Some(3600), Some(6)]
    );

    // Bo joins for an hour. He is told until when, and his list says
    // so. Kim sees it where she asks who can hear.
    bo.send(Command::JoinLink(hour));
    bo.wait_all(&[
        &|e| {
            matches!(e, Event::Say(t) if t == "This link is a guest pass: you are a member of Den for 1 hour from when you join.")
        },
        &|e| *e == Event::Secured(den.clone()),
        &|e| matches!(e, Event::Say(t) if t.starts_with("Your guest pass for Den ends ")),
    ])
    .await;
    bo.wait_lists(guest_in("Den")).await;
    // Once Bo's joining has reached Kim's device.
    let hearers = settled!(hearers_of(&mut kim, &den).await, |hearers| {
        hearers.len() == 1 && hearers[0].guest_until.is_some()
    });
    assert_eq!(hearers.len(), 1, "{hearers:?}");
    assert!(hearers[0].guest_until.is_some() && !hearers[0].listener);
    assert!(
        hearers[0].line().contains(", guest until "),
        "{}",
        hearers[0].line()
    );

    // Only someone who is a guest can be made a member, and only the
    // channel's admins and owners do it.
    kim.send(moderate(Moderate::KeepGuest("Sam".into())));
    kim.wait_say("Sam is not a guest in Den.").await;
    bo.send(moderate(Moderate::KeepGuest("Bo".into())));
    bo.wait_say("Only Den's Owners, Admins and Moderators can do that.")
        .await;
    kim.send(moderate(Moderate::KeepGuest("Bo".into())));
    kim.wait_say("Bo is now a member of Den: their guest pass no longer ends.")
        .await;
    bo.wait_say("You are now a member of Den: your guest pass no longer ends.")
        .await;
    bo.wait_lists(|channels, _| {
        channels
            .iter()
            .any(|c| c.name == "Den" && c.guest_until.is_none())
    })
    .await;
    // Kim's device sees it once the change has gone round.
    let hearers = settled!(hearers_of(&mut kim, &den).await, |hearers| {
        hearers[0].guest_until.is_none()
    });
    assert!(hearers[0].guest_until.is_none(), "{hearers:?}");

    // Sam joins for a few seconds. When they are over the server puts
    // him out, and the channel stays in his list, closed.
    sam.send(Command::JoinLink(short));
    sam.wait_all(&[
        &|e| *e == Event::Secured(den.clone()),
        &|e| matches!(e, Event::Say(t) if t.starts_with("Your guest pass for Den ends ")),
    ])
    .await;
    sam.wait_up_to(Duration::from_secs(20), |e| {
        matches!(e, Event::Say(t) if t.starts_with("Your guest pass for Den ended. It stays in your channels"))
    })
    .await;
    // The members' devices take Sam out of the group, and say why.
    kim.wait_up_to(
        Duration::from_secs(20),
        |e| matches!(e, Event::Say(t) if t == "Sam's guest pass for Den ended."),
    )
    .await;
    let hearers = settled!(hearers_of(&mut kim, &den).await, |hearers| {
        hearers.len() == 1 && hearers[0].address == "bo@example.org"
    });
    assert_eq!(
        hearers
            .iter()
            .map(|h| h.address.as_str())
            .collect::<Vec<_>>(),
        ["bo@example.org"]
    );
    // Bo's device may still be checking who is in Den under its new key.
    until_taken(
        &mut bo,
        || Command::TalkStart(den.clone()),
        |e| *e == talking(true, &den),
    )
    .await;
    kim.wait_say("Bo talking in Den").await;
    bo.send(Command::TalkStop);
    kim.wait_say("Bo done").await;
    // Sam is no member, and talks nowhere there.
    sam.send(Command::TalkStart(den.clone()));
    sam.wait(|e| matches!(e, Event::Say(_))).await;
    assert!(
        !kim.earlier().iter().any(|e| e.contains("Sam talking")),
        "a guest whose pass ended was heard"
    );
    // The channel kept its key.
    for client in [&kim, &bo] {
        assert!(
            !client
                .earlier()
                .iter()
                .any(|e| e.contains("changed its key")),
            "{:?}",
            client.earlier()
        );
    }
}

/// The host checks a member's signature before opening the room.
/// A dishonest relay then substitutes a forged ticket on the way
/// to Bo. Kim and Sam must each reject it from the sealed join.
/// Bo can still return with a genuine link from Kim.
#[tokio::test(flavor = "multi_thread")]
async fn a_ticket_a_server_made_in_a_members_name_lets_nobody_stay() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    async fn link(client: &mut Client) -> String {
        client.send(Command::ChannelLink("Den".into()));
        let Event::ChannelLink { link, .. } = client
            .wait(|e| matches!(e, Event::ChannelLink { .. }))
            .await
        else {
            unreachable!()
        };
        link
    }
    // Sam comes in with a link of Kim's, which the hub has no part in.
    let from_kim = link(&mut kim).await;
    sam.send(Command::JoinLink(from_kim));
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    // The hub switches the signature when Bo opens Sam's link.
    hub.signs_tickets_of("Sam");
    let from_sam = link(&mut sam).await;
    bo.send(Command::JoinLink(from_sam));
    // Someone who is no contact goes by the name in their address.
    const REFUSED: &str = "bo joined Den with an invite link that did not check out: nobody in the channel signed the link. Waiting for the server to request their removal.";
    kim.wait_up_to(
        Duration::from_secs(60),
        |e| matches!(e, Event::Say(said) if said == REFUSED),
    )
    .await;
    sam.wait_up_to(
        Duration::from_secs(60),
        |e| matches!(e, Event::Say(said) if said == REFUSED),
    )
    .await;
    bo.wait_up_to(Duration::from_secs(120), |e| {
        matches!(e, Event::Say(said) if said.starts_with(
            "The members' apps did not take the invite link you joined Den with: they could not check who made it."
        ))
    })
    .await;
    // Bo hears nothing of what is said in the channel after that, once
    // the members' devices have changed the group's keys for the last
    // time.
    tokio::time::sleep(Duration::from_secs(3)).await;
    kim.send(Command::SendMessage {
        to: den.clone(),
        text: "for members".into(),
        reply_to: None,
    });
    sam.wait_up_to(
        Duration::from_secs(30),
        |e| matches!(e, Event::Item { live: true, item, .. } if !item.own),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    bo.send(Command::History(den.clone()));
    let Event::History { items, .. } = bo.wait(|e| matches!(e, Event::History { .. })).await else {
        unreachable!()
    };
    assert!(
        !items.iter().any(|i| i.line().contains("for members")),
        "{items:?}"
    );

    // A link that Kim's device signed lets Bo in, and Bo stays.
    let from_kim = link(&mut kim).await;
    bo.send(Command::JoinLink(from_kim));
    bo.wait_up_to(Duration::from_secs(60), |e| {
        matches!(e, Event::Lists { channels, .. }
            if channels.iter().any(|c| c.name == "Den" && c.can_hear >= 2))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    kim.send(Command::SendMessage {
        to: den.clone(),
        text: "for Bo too".into(),
        reply_to: None,
    });
    bo.wait_up_to(
        Duration::from_secs(30),
        |e| matches!(e, Event::Item { live: true, item, .. } if !item.own),
    )
    .await;
}

/// The key of a private channel alone gets nobody into it,
/// whatever the channel's server lets in. Here the server
/// ([`RogueHub`]) lets Bo in as one would that works with someone who
/// holds the channel's key: Bo's device comes into the encrypted group
/// with no ticket to show, and nothing Bo signed reaches the members.
/// Before, the members' devices judged only a join that the server
/// handed such a signature on with, so Bo stayed. Now each of them
/// says that Bo showed no invite link and takes Bo out, and Bo reads
/// nothing that is said afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn the_key_alone_gets_nobody_into_an_invite_only_channel() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    async fn link(client: &mut Client) -> String {
        client.send(Command::ChannelLink("Den".into()));
        let Event::ChannelLink { link, .. } = client
            .wait(|e| matches!(e, Event::ChannelLink { .. }))
            .await
        else {
            unreachable!()
        };
        link
    }
    // Sam joins with a link of Kim's, and stays: the hub passes on
    // what is his.
    let for_sam = link(&mut kim).await;
    sam.send(Command::JoinLink(for_sam));
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    // The hub lets Bo in with nothing to show.
    hub.lets_in_bare("Bo");
    let for_bo = link(&mut kim).await;
    bo.send(Command::JoinLink(for_bo));
    // Someone who is no contact goes by the name in their address.
    const REFUSED: &str = "bo came into Den with no invite link to show, and is not on its staff. Waiting for the server to request their removal.";
    kim.wait_up_to(
        Duration::from_secs(60),
        |e| matches!(e, Event::Say(said) if said == REFUSED),
    )
    .await;
    sam.wait_up_to(
        Duration::from_secs(60),
        |e| matches!(e, Event::Say(said) if said == REFUSED),
    )
    .await;
    // Bo's device gives up, and says why.
    bo.wait_up_to(Duration::from_secs(120), |e| {
        matches!(e, Event::Say(said) if said.starts_with("The members' apps did not take the invite link you joined Den with"))
    })
    .await;
    // Bo reads nothing that is said in the channel after that, once
    // the members' devices have changed the group's keys for the last
    // time.
    tokio::time::sleep(Duration::from_secs(3)).await;
    kim.send(Command::SendMessage {
        to: den.clone(),
        text: "for members".into(),
        reply_to: None,
    });
    sam.wait_up_to(
        Duration::from_secs(30),
        |e| matches!(e, Event::Item { live: true, item, .. } if !item.own),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    bo.send(Command::History(den.clone()));
    let Event::History { items, .. } = bo.wait(|e| matches!(e, Event::History { .. })).await else {
        unreachable!()
    };
    assert!(
        !items.iter().any(|i| i.line().contains("for members")),
        "{items:?}"
    );
}

/// A talk ends on a device when no voice comes any more, whatever its
/// server sends. Here the server ([`RogueHub`]) never tells Sam's
/// device that Kim's talk ended, and sends it one packet of that talk
/// again, once a second. Before, any packet that named the talk kept
/// it going, opened or not, so the talk never ended there: no other
/// channel was scanned, the push-to-talk key stayed on that channel,
/// and voice activity never started.
#[tokio::test(flavor = "multi_thread")]
async fn a_talk_ends_when_only_repeated_voice_comes() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    hub.never_ends_talks_for("Sam");
    kim.send(Command::TalkStart(lobby.clone()));
    kim.wait(|e| *e == talking(true, &lobby)).await;
    sam.wait_say("Kim talking in Lobby").await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    kim.send(Command::TalkStop);
    kim.wait(|e| *e == talking(false, &lobby)).await;
    // Fifteen seconds without voice end it.
    sam.wait_up_to(
        Duration::from_secs(40),
        |e| matches!(e, Event::Say(said) if said == "Kim done."),
    )
    .await;
    assert!(frames_played(&sam) > 0, "{:?}", sam.played());
}

#[tokio::test(flavor = "multi_thread")]
async fn crossed_grants_and_old_mic_output_do_not_settle_the_next_press() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    hub.cross_next_press("Kim");
    kim.send(Command::TalkStart(lobby.clone()));
    hub_reaches("the first press", || hub.held_press()).await;
    kim.send(Command::TalkStop);
    kim.wait(|e| *e == talking(false, &lobby)).await;
    assert_eq!(kim.encoder_turns(), 0);
    for n in 1..=2 {
        let before = frames_played(&sam);
        kim.send(Command::TalkStart(lobby.clone()));
        kim.wait(|e| *e == talking(true, &lobby)).await;
        sam.wait_say("Kim talking in Lobby").await;
        hub_reaches("the crossed grant returned empty", || {
            hub.returned_crossed_grant()
        })
        .await;
        assert_eq!(kim.encoder_turns(), n);
        if n == 2 {
            kim.late_mic_output();
        }
        kim.send(Command::TalkStop);
        sam.wait_say("Kim done").await;
        wait_frames_past(&sam, before + 2).await;
        assert_eq!(frames_played(&sam), before + 3);
    }
}

/// A request for the floor that gets no answer costs one press, in
/// that conversation. Here the server ([`RogueHub`]) says nothing to
/// Kim's request in one channel. Before, the device counted one answer
/// still to come, whatever it was about, so it threw away the floor it
/// was given in any other conversation, said that the server did not
/// answer, and did so at every press until it connected again.
#[tokio::test(flavor = "multi_thread")]
async fn an_unanswered_request_for_the_floor_costs_one_press() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;

    hub.drops_next_floor_request_of("Kim");
    kim.send(Command::TalkStart(lobby.clone()));
    kim.wait_up_to(
        Duration::from_secs(30),
        |e| matches!(e, Event::Say(said) if said == "The server did not answer. Try again."),
    )
    .await;
    kim.send(Command::TalkStop);

    // In another channel the key works at once, and Sam hears Kim.
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());
    kim.send(Command::TalkStart(den.clone()));
    kim.wait(|e| *e == talking(true, &den)).await;
    sam.wait_say("Kim talking in Den").await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
    wait_frames_past(&sam, 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_delivered_before_the_ban_commit_opens_once_on_verification() {
    text_before_ban_commit(false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stored_page_before_the_ban_commit_is_fetched_again() {
    text_before_ban_commit(true).await;
}

async fn text_before_ban_commit(stored: bool) {
    use hermod_proto::{RoomEvent, StoredMessage};
    let server = start_server().await;
    server.run(&["user", "make-admin", "Sam"], "");
    let link = RogueHub::before(&server).await;
    let writer = RogueHub::before(&server).await;
    let mut sam = Client::logged_in(&writer.addr, "Sam").await;
    let mut kim = Client::logged_in(&link.addr, "Kim").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    let lobby = share_channel(&mut sam, &mut kim, "Lobby").await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(|e| *e == Event::Secured(lobby.clone())).await;
    for client in [&mut sam, &mut kim, &mut bo] {
        client.wait_online("Lobby", 2).await;
        hearers_until(client, &lobby, |h| h.len() == 2).await;
    }
    link.text_before_change("Kim");
    sam.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Ban("Bo".into()),
    });
    bo.wait_say("You are not allowed in Lobby").await;
    hears(&mut sam, &lobby, "bo@example.org", false).await;
    let page = stored.then(|| {
        (
            writer.next_stored_text(),
            link.hold_next("Kim", |e| matches!(e, RoomEvent::Message { .. })),
        )
    });
    sam.send(Command::SendMessage {
        to: lobby.clone(),
        text: "ban applied".into(),
        reply_to: None,
    });
    hub_reaches("Kim's early text", || {
        !link.text_trace().delivery_seqs.is_empty()
    })
    .await;
    if let Some((item, delivery)) = page {
        let RoomEvent::Message { room, seq, at, .. } = delivery.await.unwrap() else {
            unreachable!()
        };
        assert!(seq > 0);
        link.tell(
            "Kim",
            RoomEvent::History {
                room,
                messages: vec![StoredMessage {
                    seq,
                    at,
                    item: item.await.unwrap(),
                }],
                more: false,
            },
        );
    }
    assert!(link.commits_held() > 0);
    assert!(
        !texts_of(&mut kim, &lobby)
            .await
            .iter()
            .any(|t| t == "ban applied")
    );
    link.lets_commits_go();
    kim.wait(|e| {
        matches!(e, Event::Item {live,..} if *live!=stored)
            && text_of(e).as_deref() == Some("ban applied")
    })
    .await;
    assert_eq!(
        texts_of(&mut kim, &lobby)
            .await
            .iter()
            .filter(|t| *t == "ban applied")
            .count(),
        1
    );
}

/// While Kim is waiting for the authenticated update after a ban,
/// the outbox survives a reconnect. Delay only what she sees.
/// Neither the host's nomination nor any submission is changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_written_right_after_a_ban_waits_and_goes() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let bo_store = dir.path().join("bo.db");
    let mut bo = Client::with_keys(&hub.addr, "Bo", &bo_store).await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(|e| *e == Event::Secured(lobby.clone())).await;
    for client in [&mut kim, &mut sam, &mut bo] {
        client.wait_online("Lobby", 2).await;
    }

    hub.holds_commits_to("Kim");
    kim.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Ban("Bo".into()),
    });
    bo.wait_say("You are not allowed in Lobby").await;
    wait_rules_say(&mut kim, "Lobby", "Banned: Bo").await;
    hub_reaches("the signed membership update", || hub.commits_held() > 0).await;
    kim.send(Command::SendMessage {
        to: lobby.clone(),
        text: "still here".into(),
        reply_to: None,
    });
    kim.wait_say("Waiting to send to Lobby: checking who is in it and removing anyone who should not be there.")
        .await;

    // Kim's app connects again, the change goes through, and so does
    // the message.
    close(&mut kim).await;
    drop(kim);
    hub.lets_commits_go();
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    kim.wait_up_to(
        Duration::from_secs(60),
        |e| matches!(e, Event::Say(t) if t == "Sent your waiting message to Lobby."),
    )
    .await;
    let got = sam
        .wait_up_to(Duration::from_secs(30), |e| {
            text_of(e).as_deref() == Some("still here")
        })
        .await;
    assert_eq!(text_of(&got).as_deref(), Some("still here"));
    // Bo no longer has a channel to ask for by name. Drain all
    // delivery events and check the actual saved history as well.
    // This was the only message sent during Bo's entire session.
    close(&mut bo).await;
    use sqlx::ConnectOptions;
    let file_key = hermod_core::links::store_key(&bo_store).unwrap();
    let mut history = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(hermod_core::history::path_for(&bo_store))
        .read_only(true)
        .pragma("key", hermod_e2ee::cipher_pragma(&file_key).to_string())
        .connect()
        .await
        .unwrap();
    let saved: i64 = sqlx::query_scalar("SELECT count(*) FROM items")
        .fetch_one(&mut history)
        .await
        .unwrap();
    assert_eq!(saved, 0, "the banned device saved a message");
    assert!(
        !bo.earlier().iter().any(|e| e.contains("still here")),
        "{:?}",
        bo.earlier()
    );
}

/// Whom a member's device turned down stays turned down when the
/// device connects again. Here the channel's server ([`RogueHub`]) lets
/// Bo in with nothing to show, drops the change by which Kim's device
/// takes Bo out, and Kim's app closes. Before, a device remembered
/// whom it turned down only for as long as it was connected: when Kim
/// came back, Bo was a member like any other, and read all that was
/// said. Now the account's vault remembers, so Kim's device takes Bo
/// out as soon as it is back.
#[tokio::test(flavor = "multi_thread")]
async fn whom_a_device_turned_down_stays_out_when_it_connects_again() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    kim.send(Command::ChannelLink("Den".into()));
    let Event::ChannelLink { link, .. } =
        kim.wait(|e| matches!(e, Event::ChannelLink { .. })).await
    else {
        unreachable!()
    };

    // The hub lets Bo in with nothing to show, and keeps Bo in.
    hub.lets_in_bare("Bo");
    hub.drops_changes_of(Some("Kim"));
    bo.send(Command::JoinLink(link));
    const REFUSED: &str = "bo came into Den with no invite link to show, and is not on its staff. Waiting for the server to request their removal.";
    kim.wait_up_to(
        Duration::from_secs(60),
        |e| matches!(e, Event::Say(said) if said == REFUSED),
    )
    .await;
    close(&mut kim).await;
    drop(kim);

    // Kim's app starts again, with nothing in memory.
    hub.drops_changes_of(None);
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    // Bo's device is taken out until it gives up.
    bo.wait_up_to(Duration::from_secs(120), |e| {
        matches!(e, Event::Say(said) if said.starts_with("The members' apps did not take the invite link you joined Den with"))
    })
    .await;
    kim.wait_up_to(Duration::from_secs(60), |e| {
        *e == Event::Secured(den.clone())
    })
    .await;
    kim.send(Command::WhoCanHear(den.clone()));
    let Event::Audience {
        hearers,
        disconnected,
        ..
    } = kim.wait(|e| matches!(e, Event::Audience { .. })).await
    else {
        unreachable!()
    };
    assert!(
        hearers.is_empty() && disconnected.is_empty(),
        "Kim should be alone in Den"
    );
    kim.send(Command::SendMessage {
        to: den.clone(),
        text: "for members".into(),
        reply_to: None,
    });
    kim.wait(|e| {
        matches!(e, Event::Item { conversation, item, .. }
        if *conversation == den && item.own && item.seq > 0
        && text_of(e).as_deref() == Some("for members"))
    })
    .await;
    bo.send(Command::History(den.clone()));
    let Event::History { items, .. } = bo.wait(|e| matches!(e, Event::History { .. })).await else {
        unreachable!()
    };
    assert!(
        !items.iter().any(|i| i.line().contains("for members")),
        "{items:?}"
    );
}

/// A kick holds against the channel's server, which lets the kicked
/// account back in with the link it joined with before: the members'
/// devices remember the kick, see that the link was made before it,
/// and take the account out.
#[tokio::test(flavor = "multi_thread")]
async fn a_kick_holds_against_an_old_link() {
    kicked_and_let_back_in(false).await;
}

/// The same, for a server that lets the kicked account back in with
/// nothing to show at all, as one that was handed the key alone: the
/// members' devices take the account out.
#[tokio::test(flavor = "multi_thread")]
async fn a_kick_holds_against_the_key_alone() {
    kicked_and_let_back_in(true).await;
}

/// A kick with a change of key is refused where a new key keeps nobody
/// out: in a public channel, whose key comes from its name, and for
/// someone on the channel's staff, who need no invite link to come
/// in. A Moderator cannot do it at all. Nobody is kicked by any of
/// these.
#[tokio::test(flavor = "multi_thread")]
async fn a_kick_with_a_change_of_key_is_refused_where_it_keeps_nobody_out() {
    use hermod_proto::moderation::Level;
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    let kick_key = |channel: &str, who: &str| Command::Moderate {
        channel: channel.into(),
        what: Moderate::KickRekey(who.into()),
    };

    // A public channel.
    share_channel(&mut kim, &mut sam, "General").await;
    kim.send(kick_key("General", "Sam"));
    kim.wait_say("General is public: anyone can join it by its name, so a new key keeps nobody out. Kick Sam, or ban them to keep them out.")
        .await;

    // A private one, where Sam is a Moderator and Bo a member.
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    for joiner in [&mut sam, &mut bo] {
        kim.send(Command::ChannelLink("Den".into()));
        let Event::ChannelLink { link, .. } =
            kim.wait(|e| matches!(e, Event::ChannelLink { .. })).await
        else {
            unreachable!()
        };
        joiner.send(Command::JoinLink(link));
        joiner.wait(|e| *e == Event::Secured(den.clone())).await;
    }
    // Right away, while the change is still on its way to the server:
    // Sam counts as staff already.
    make_staff(&mut kim, "Den", "Sam", Level::Moderator).await;
    kim.send(kick_key("Den", "Sam"));
    kim.wait_say("Sam is on Den's staff, and the staff come into the channel without an invite link, whatever its key. Take them off the staff first.")
        .await;
    sam.wait_say("You are now a Moderator of Den").await;
    kim.send(kick_key("Den", "Kim"));
    kim.wait_say("You cannot kick yourself.").await;

    // A Moderator has the plain kick only.
    sam.send(kick_key("Den", "Bo"));
    let said = sam.wait(|e| matches!(e, Event::Say(_))).await;
    let Event::Say(said) = said else {
        unreachable!()
    };
    assert!(said.contains("Admins"), "{said}");
    sam.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Kick("Bo".into()),
    });
    bo.wait_say("You were kicked from Den.").await;

    // Nothing above changed the channel's key or put Sam out.
    for client in [&kim, &sam] {
        assert!(
            !client
                .earlier()
                .iter()
                .any(|said| said.contains("changed its key")),
        );
    }
    let hearers = hearers_of(&mut kim, &den).await;
    assert!(
        hearers.iter().any(|h| h.address == "sam@example.org"),
        "{hearers:?}"
    );
}

/// Kim kicks Sam from a private channel, and the members' devices
/// take his device out of the encrypted group. Then the channel's
/// server ([`RogueHub`]) works with Sam and lets him back in: with the
/// ticket he joined with before the kick, or with none (`bare`). The
/// members' devices say so and take him out, and he hears and reads
/// nothing said after.
async fn kicked_and_let_back_in(bare: bool) {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    // The hub keeps the ticket Sam joins with, for later.
    if !bare {
        hub.shows_old_ticket("Sam");
    }
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    async fn link(client: &mut Client) -> String {
        client.send(Command::ChannelLink("Den".into()));
        let Event::ChannelLink { link, .. } = client
            .wait(|e| matches!(e, Event::ChannelLink { .. }))
            .await
        else {
            unreachable!()
        };
        link
    }
    let hearing = |others: u32| {
        move |e: &Event| {
            matches!(e, Event::Lists { channels, .. }
                if channels.iter().any(|c| c.name == "Den" && c.can_hear == others))
        }
    };
    for joiner in [&mut sam, &mut bo] {
        let invite = link(&mut kim).await;
        joiner.send(Command::JoinLink(invite));
        joiner.wait(|e| *e == Event::Secured(den.clone())).await;
    }
    kim.wait_up_to(Duration::from_secs(30), hearing(2)).await;

    // Kim kicks Sam, in a later second than the link he joined with was
    // made: a kick counts against links made before it, to the second.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Kick("Sam".into()),
    });
    sam.wait_say("You were kicked from Den.").await;
    // Kim's and Bo's devices no longer count him, and say who kicked him.
    for (member, said) in [
        (&mut kim, "Sam was kicked from Den by you."),
        (&mut bo, "Sam was kicked from Den by Kim."),
    ] {
        says_and(member, said, hearing(1)).await;
    }

    // The server lets Sam back in. What his device shows the members is
    // the ticket he joined with before the kick, or nothing. The real
    // server behind the hub lets nobody in so, so Kim's link stands in
    // for what the server and Sam would do between them.
    let expected = if bare {
        hub.lets_in_bare("Sam");
        "sam came into den with no invite link to show, and is not on its staff. waiting for the server to request their removal."
    } else {
        "sam joined den with an invite link that did not check out: they were kicked after the link they showed was made. waiting for the server to request their removal."
    };
    let refused = |e: &Event| matches!(e, Event::Say(said) if said.to_lowercase() == expected);
    let again = link(&mut kim).await;
    sam.send(Command::JoinLink(again));
    for member in [&mut kim, &mut bo] {
        member.wait_up_to(Duration::from_secs(60), refused).await;
    }
    // Sam's device tries a few times more, and is taken out each time,
    // until it gives up. How many times, and how long that takes, the
    // machine decides; the members' devices write to the channel once
    // they no longer count Sam among those who can hear.
    sam.wait_up_to(
        Duration::from_secs(60),
        |e| matches!(e, Event::Say(t) if t.starts_with("The members' apps did not")),
    )
    .await;
    for member in [&mut kim, &mut bo] {
        let hearers = settled!(hearers_of(member, &den).await, |hearers| {
            !hearers.iter().any(|h| h.address == "sam@example.org")
        });
        assert!(
            !hearers.iter().any(|h| h.address == "sam@example.org"),
            "{hearers:?}"
        );
    }

    // Whatever Sam's device tried, it is not among those who can hear,
    // and it reads nothing that is said after.
    send_when_taken(&mut kim, &den, "for members").await;
    let got = bo
        .wait_up_to(
            Duration::from_secs(30),
            |e| matches!(e, Event::Item { live: true, item, .. } if !item.own),
        )
        .await;
    assert_eq!(text_of(&got).as_deref(), Some("for members"));
    for member in [&mut kim, &mut bo] {
        let hearers = hearers_of(member, &den).await;
        assert!(
            !hearers.iter().any(|h| h.address == "sam@example.org"),
            "{hearers:?}"
        );
    }
    while let Ok(Some(e)) =
        tokio::time::timeout(Duration::from_millis(1500), sam.events.recv()).await
    {
        assert_ne!(text_of(&e).as_deref(), Some("for members"), "{e:?}");
    }
}

/// A member who is kicked from a private channel needs a new
/// invite link to come back. The link Sam joined with has uses left,
/// and does not let him in again. The channel stays in his list,
/// closed, through all of it. A new link of Kim's lets him back in.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_kicked_from_an_invite_only_channel_needs_a_new_link() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    async fn link(client: &mut Client) -> String {
        client.send(Command::ChannelLink("Den".into()));
        let Event::ChannelLink { link, .. } = client
            .wait(|e| matches!(e, Event::ChannelLink { .. }))
            .await
        else {
            unreachable!()
        };
        link
    }
    let first = link(&mut kim).await;
    sam.send(Command::JoinLink(first.clone()));
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Kick("Sam".into()),
    });
    kim.wait_say("Kicked Sam from Den.").await;
    sam.wait_say("You were kicked from Den. It stays in your channels, closed, with its history. To come back, ask a member for a new invite link, and join with it.")
        .await;
    // Kim's device took Sam's out of the encrypted group: nobody but
    // her can hear the channel.
    kim.wait_up_to(Duration::from_secs(30), |e| {
        matches!(e, Event::Lists { channels, .. }
            if channels.iter().any(|c| c.name == "Den" && c.can_hear == 0))
    })
    .await;

    // The link he joined with lets him in no more.
    sam.send(Command::JoinLink(first));
    sam.wait_say("Den is already in your channels. Trying it again with this invite.")
        .await;
    sam.wait_say("This invite link has been used up. Ask one of the Admins of Den for a new one.")
        .await;

    // A new link does, and he stays. The channel never left his list:
    // the app tries it again, where it would say that he joined.
    let second = link(&mut kim).await;
    sam.send(Command::JoinLink(second));
    sam.wait_say("Den is already in your channels. Trying it again with this invite.")
        .await;
    kim.wait_up_to(
        Duration::from_secs(60),
        |e| matches!(e, Event::Say(said) if said == "Sam joined Den."),
    )
    .await;
    assert!(kim.played().iter().any(|p| p == "tone SomeoneJoined"));
    tokio::time::sleep(Duration::from_secs(3)).await;
    kim.send(Command::SendMessage {
        to: den.clone(),
        text: "welcome back".into(),
        reply_to: None,
    });
    sam.wait_up_to(
        Duration::from_secs(30),
        |e| matches!(e, Event::Item { live: true, item, .. } if !item.own),
    )
    .await;
}

/// Talk pressed while a room checks a change to its signed state, here
/// new rules, waits for the check instead of being refused, and starts
/// once it is done. Released before then, it ends without a turn.
#[tokio::test(flavor = "multi_thread")]
async fn talk_pressed_during_a_rules_check_waits_for_it() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(|e| *e == Event::Secured(lobby.clone())).await;
    for client in [&mut kim, &mut sam, &mut bo] {
        client.wait_online("Lobby", 2).await;
    }
    hub.gives_floor_to("Sam");

    // Kim changes the rules; Sam's device gets the new signed state, and
    // the hub holds the answer it needs to finish checking it.
    async fn rules_change(kim: &mut Client, hub: &RogueHub, bo_listens: bool) {
        hub.holds_snapshot_to("Sam");
        kim.send(Command::Moderate {
            channel: "Lobby".into(),
            what: Moderate::Listener("Bo".into(), bo_listens),
        });
        tokio::time::timeout(Duration::from_secs(10), async {
            while hub.commits_held() == 0 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("Sam's device did not start checking the new rules");
    }
    let checking =
        |e: &Event| matches!(e, Event::Say(t) if t.starts_with("Checking a change in Lobby"));

    // Held through the check, the press starts its turn after it.
    rules_change(&mut kim, &hub, true).await;
    sam.send(Command::TalkStart(lobby.clone()));
    sam.wait(|e| {
        assert_ne!(*e, talking(true, &lobby), "talked before the check");
        assert!(
            !matches!(e, Event::Say(t) if t.contains("still being set up")),
            "the press was refused: {e:?}"
        );
        checking(e)
    })
    .await;
    hub.lets_commits_go();
    sam.wait(|e| *e == talking(true, &lobby)).await;
    sam.send(Command::TalkStop);
    sam.wait(|e| *e == talking(false, &lobby)).await;

    // Released during the check, the press ends and no turn follows.
    rules_change(&mut kim, &hub, false).await;
    sam.send(Command::TalkStart(lobby.clone()));
    sam.wait(checking).await;
    sam.send(Command::TalkStop);
    sam.wait(|e| *e == talking(false, &lobby)).await;
    hub.lets_commits_go();
    while let Ok(Some(e)) =
        tokio::time::timeout(Duration::from_millis(1500), sam.events.recv()).await
    {
        assert_ne!(e, talking(true, &lobby), "a released press talked");
    }
}

/// A device takes nothing new from a Listener, whatever the server
/// does. Here the server is one that does not keep to the rules
/// ([`RogueHub`]): it gives Sam the floor itself and passes his voice
/// on, and it keeps the rules that make Sam a Listener from Sam's own
/// device, which so goes on as a member would. While Sam is a member,
/// Bo's device plays him, which shows that the hub's doing works. Once
/// Kim's rules list Sam as a Listener, Bo's device says nothing of his
/// talking, plays none of it and keeps none of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_drops_a_listeners_talk_that_the_server_lets_through() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(|e| *e == Event::Secured(lobby.clone())).await;
    for client in [&mut kim, &mut sam, &mut bo] {
        client.wait_online("Lobby", 2).await;
    }
    hub.gives_floor_to("Sam");
    let sam_talks = |e: &Event| matches!(e, Event::Say(t) if t.starts_with("Sam talking in"));
    async fn talks(sam: &mut Client, lobby: &Target) {
        sam.send(Command::TalkStart(lobby.clone()));
        sam.wait(|e| *e == talking(true, lobby)).await;
        tokio::time::sleep(Duration::from_millis(1000)).await;
        sam.send(Command::TalkStop);
        sam.wait(|e| *e == talking(false, lobby)).await;
    }

    // Sam is a member: the hub gives him the floor, and Bo hears him.
    talks(&mut sam, &lobby).await;
    bo.wait(sam_talks).await;
    let heard = frames_once_played(&bo).await;

    // Kim makes Sam a Listener. Sam's device is not told.
    // The hub keeps Sam's device wholly unaware: neither the rules nor
    // the channel's new signed state reach it. With the state alone,
    // Sam's device would pause sending to check the change, and a talk
    // pressed meanwhile is refused, which is not what this test is about.
    hub.keeps_rules_from("Sam");
    hub.holds_commits_to("Sam");
    kim.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Listener("Sam".into(), true),
    });
    let listed = async {
        loop {
            let hearers = hearers_of(&mut bo, &lobby).await;
            if hearers
                .iter()
                .any(|h| h.address == "sam@example.org" && h.listener)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), listed)
        .await
        .expect("Bo's device did not get the rules that list Sam");

    // Sam's device talks as before, and the hub lets it. Bo's device
    // says nothing, plays nothing and keeps nothing.
    talks(&mut sam, &lobby).await;
    let mut said = Vec::new();
    while let Ok(Some(e)) =
        tokio::time::timeout(Duration::from_millis(1500), bo.events.recv()).await
    {
        match e {
            Event::Say(text) => said.push(text),
            Event::Missed(counts) => {
                assert!(counts.is_empty(), "a Listener's talk was kept: {counts:?}");
            }
            Event::Item { .. } => panic!("a Listener's talk was kept as an item"),
            _ => {}
        }
    }
    assert!(
        !said.iter().any(|t| t.contains("Sam talking")),
        "a Listener was heard: {said:?}"
    );
    assert_eq!(frames_played(&bo), heard, "{:?}", bo.played());
}

/// Someone who joined a private channel with a listen-only link
/// signed that for the room the channel was in then. When the channel
/// changes its key, the Admin's device puts them on the new room's
/// signed list of Listeners, so every member's device holds them to
/// listening there too, whatever the channel's server lets through.
/// Before, what they signed named the room the channel left, and only
/// the server held them. Here the server ([`RogueHub`]) keeps the
/// channel's rules from Sam's device. It holds itself to listening in
/// the new room all the same, by what Sam signed for the room the
/// channel left.
#[tokio::test(flavor = "multi_thread")]
async fn a_listener_by_link_stays_one_when_the_channel_changes_its_key() {
    use engine::LinkTerms;
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    hub.hides_rules_from("Sam");
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (listen, _) = invite_link(
        &mut kim,
        "Den",
        LinkTerms {
            uses: Some(1),
            listener: true,
            ..LinkTerms::default()
        },
    )
    .await;
    let (plain, _) = invite_link(&mut kim, "Den", LinkTerms::default()).await;
    sam.send(Command::JoinLink(listen));
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    bo.send(Command::JoinLink(plain));
    bo.wait(|e| *e == Event::Secured(den.clone())).await;
    // Bo's device shows Sam as a listener, with `online` of the
    // channel's two other members there.
    async fn sam_listens(bo: &mut Client, den: &Target) {
        let listed = async {
            loop {
                let hearers = hearers_of(bo, den).await;
                if hearers.len() == 2
                    && hearers
                        .iter()
                        .any(|h| h.address == "sam@example.org" && h.listener)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(30), listed)
            .await
            .expect("Bo's device does not show Sam as a Listener");
    }
    // By what Sam signed for the link, in the room the channel is in.
    sam_listens(&mut bo, &den).await;

    // The channel changes its key: Kim bans someone who is not there.
    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Ban("Ingrid".into()),
    });
    for client in [&mut kim, &mut sam, &mut bo] {
        client
            .wait_up_to(
                Duration::from_secs(30),
                |e| matches!(e, Event::Say(t) if t.starts_with("Den changed its key")),
            )
            .await;
    }
    // In the new room, once all three are in its group, by the rules
    // Kim's device signed for it.
    for client in [&mut kim, &mut sam, &mut bo] {
        client
            .wait_up_to(Duration::from_secs(30), |e| {
                matches!(e, Event::Lists { channels, .. }
                    if channels.iter().any(|c| c.name == "Den" && c.can_hear == 2))
            })
            .await;
    }
    sam_listens(&mut bo, &den).await;

    // Sam's own device, which never saw the rules, holds him to what
    // he signed for the room the channel left, and does not talk.
    sam.send(Command::TalkStart(den.clone()));
    sam.wait_say(
        "You are a Listener in Den: you hear and read there, and cannot talk, write or react.",
    )
    .await;
}

/// What someone signed to join with a listen-only link stays with a
/// device from one connection to the next. Here the channel's server
/// ([`RogueHub`]) hands Bo's device none of the channel's rules, so it
/// knows Sam is a Listener only by what Sam signed. Then it ends Bo's
/// connection, and from then on hands Bo's device none of what
/// Listeners signed either. Before, Bo's device forgot
/// what Sam signed when the connection ended, so Sam was a member to
/// it, and it would have played him.
#[tokio::test(flavor = "multi_thread")]
async fn a_listener_by_link_stays_one_when_the_server_ends_the_connection() {
    use engine::LinkTerms;
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    // Bo's keys are kept in a store, as an app keeps them, so that his
    // device comes back with them.
    let dir = tempfile::tempdir().unwrap();
    let mut bo = Client::with_keys(&hub.addr, "Bo", &dir.path().join("bo.db")).await;
    hub.hides_rules_from("Bo");
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (listen, _) = invite_link(
        &mut kim,
        "Den",
        LinkTerms {
            uses: Some(1),
            listener: true,
            ..LinkTerms::default()
        },
    )
    .await;
    let (plain, _) = invite_link(&mut kim, "Den", LinkTerms::default()).await;
    sam.send(Command::JoinLink(listen));
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    bo.send(Command::JoinLink(plain));
    bo.wait(|e| *e == Event::Secured(den.clone())).await;
    async fn sam_listens(bo: &mut Client, den: &Target) {
        let listed = async {
            loop {
                let hearers = hearers_of(bo, den).await;
                if hearers
                    .iter()
                    .any(|h| h.address == "sam@example.org" && h.listener)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(30), listed)
            .await
            .expect("Bo's device does not show Sam as a Listener");
    }
    sam_listens(&mut bo, &den).await;

    // The server ends Bo's connection, and hides what Sam signed.
    hub.hides_joins_from("Bo");
    hub.ends_links_of("Bo");
    bo.wait_up_to(Duration::from_secs(30), is_resumed).await;
    bo.wait_up_to(Duration::from_secs(30), |e| {
        matches!(e, Event::Lists { channels, .. }
            if channels.iter().any(|c| c.name == "Den" && c.can_hear >= 2))
    })
    .await;
    sam_listens(&mut bo, &den).await;
}

/// A Listener hears and reads, and does not talk, write, react or
/// nudge. A listen-only link makes one from the moment of joining, and
/// the channel's admins and owners make a member one, or a full member
/// again, in the channel's signed rules.
#[tokio::test(flavor = "multi_thread")]
async fn a_listener_hears_and_reads_and_does_not_talk_or_write() {
    use engine::LinkTerms;
    const LISTENER: &str =
        "You are a Listener in Den: you hear and read there, and cannot talk, write or react.";
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let moderate = |what| Command::Moderate {
        channel: "Den".into(),
        what,
    };
    let write = |text: &str| Command::SendMessage {
        to: den.clone(),
        text: text.into(),
        reply_to: None,
    };
    let listens = |name: &'static str, listener: bool| {
        move |channels: &[hermod_proto::ChannelInfo], _: &[hermod_proto::ContactInfo]| {
            channels
                .iter()
                .any(|c| c.name == name && c.listener == listener)
        }
    };

    // Sam joins with a listen-only link, and Bo with one for members.
    let (listen, about) = invite_link(
        &mut kim,
        "Den",
        LinkTerms {
            uses: Some(1),
            listener: true,
            ..LinkTerms::default()
        },
    )
    .await;
    assert_eq!(
        about,
        "It lasts 7 days and lets 1 person in. Whoever joins with it only listens."
    );
    assert!(invite_links(&mut kim, "Den").await[0].listener);
    let (plain, _) = invite_link(&mut kim, "Den", LinkTerms::default()).await;
    sam.send(Command::JoinLink(listen));
    sam.wait_all(&[
        &|e| *e == Event::Secured(den.clone()),
        &|e| matches!(e, Event::Say(t) if t == LISTENER),
    ])
    .await;
    sam.wait_lists(listens("Den", true)).await;
    bo.send(Command::JoinLink(plain));
    bo.wait(|e| *e == Event::Secured(den.clone())).await;

    // Kim sees who only listens, once both joinings have reached her
    // device. Sam counts among those who can hear.
    let hearers = settled!(hearers_of(&mut kim, &den).await, |hearers| {
        hearers
            .iter()
            .any(|h| h.address == "sam@example.org" && h.listener)
            && hearers.iter().any(|h| h.address == "bo@example.org")
    });
    let sam_row = hearers
        .iter()
        .find(|h| h.address == "sam@example.org")
        .expect("Sam can hear");
    assert!(sam_row.listener, "{hearers:?}");
    assert!(sam_row.line().contains(", Listener,"), "{}", sam_row.line());
    assert!(
        hearers
            .iter()
            .any(|h| h.address == "bo@example.org" && !h.listener)
    );

    // Sam hears and reads, once Bo's device, which just joined, has
    // checked who else is there.
    until_taken(
        &mut bo,
        || Command::TalkStart(den.clone()),
        |e| *e == talking(true, &den),
    )
    .await;
    sam.wait_say("Bo talking in Den").await;
    bo.send(Command::TalkStop);
    sam.wait_say("Bo done").await;
    bo.send(write("welcome"));
    let got = sam
        .wait(|e| matches!(e, Event::Item { live: true, .. }) && text_of(e).is_some())
        .await;
    assert_eq!(text_of(&got).as_deref(), Some("welcome"));

    // He does not talk, write or nudge: his app says so, and nothing
    // reaches the others.
    sam.send(Command::TalkStart(den.clone()));
    sam.wait(|e| matches!(e, Event::Say(t) if t == LISTENER))
        .await;
    sam.send(write("hello"));
    sam.wait(|e| matches!(e, Event::Say(t) if t == LISTENER))
        .await;
    sam.send(Command::Nudge(den.clone()));
    sam.wait(|e| matches!(e, Event::Say(t) if t == LISTENER))
        .await;

    // Only the channel's admins and owners change who listens, and
    // nobody on its staff is a listener.
    bo.send(moderate(Moderate::Listener("Sam".into(), false)));
    bo.wait_say("Only Den's Owners, Admins and Moderators can do that.")
        .await;
    kim.send(moderate(Moderate::Listener("Kim".into(), true)));
    kim.wait_say("nobody on the staff is a Listener").await;
    kim.send(moderate(Moderate::Listener("Bo".into(), false)));
    kim.wait_say("Bo is not a Listener in Den.").await;

    // Kim makes Sam a full member: he talks and writes.
    kim.send(moderate(Moderate::Listener("Sam".into(), false)));
    kim.wait_say("Sam is a full member of Den again").await;
    sam.wait_say("You are a full member of Den again: you can talk, write and react there.")
        .await;
    sam.wait_lists(listens("Den", false)).await;
    // Bo's admission has been checked automatically. Lifting the
    // restriction must never start a microphone or require a second
    // press to override a warning about a verified admission.
    assert!(
        !sam.earlier()
            .iter()
            .any(|e| e.contains("Talking { on: true"))
    );
    sam.send(Command::TalkStart(den.clone()));
    let started = sam
        .wait(|e| matches!(e, Event::Warning(_)) || *e == talking(true, &den))
        .await;
    assert_eq!(started, talking(true, &den));
    kim.wait_say("Sam talking in Den").await;
    sam.send(Command::TalkStop);
    kim.wait_say("Sam done").await;
    sam.send(write("hello"));
    let got = kim
        .wait(|e| matches!(e, Event::Item { live: true, .. }) && text_of(e).is_some())
        .await;
    assert_eq!(text_of(&got).as_deref(), Some("hello"));
    assert!(
        !kim.earlier()
            .iter()
            .any(|e| e.to_lowercase().contains("nudge")),
        "a Listener's nudge came through"
    );

    // Kim makes Bo a listener in the channel's rules, and a member
    // again.
    kim.send(moderate(Moderate::Listener("Bo".into(), true)));
    kim.wait_say(
        "Bo is now a Listener in Den: they hear and read there, and cannot talk, write or react.",
    )
    .await;
    bo.wait(|e| matches!(e, Event::Say(t) if t == LISTENER))
        .await;
    bo.wait_lists(listens("Den", true)).await;
    kim.send(moderate(Moderate::Listener("Bo".into(), true)));
    kim.wait_say("Bo is a Listener in Den already.").await;
    bo.send(Command::TalkStart(den.clone()));
    bo.wait(|e| matches!(e, Event::Say(t) if t == LISTENER))
        .await;
    bo.send(write("me too"));
    bo.wait(|e| matches!(e, Event::Say(t) if t == LISTENER))
        .await;
    kim.send(moderate(Moderate::Show));
    kim.wait_say("Listeners: Bo.").await;
    kim.send(moderate(Moderate::Listener("Bo".into(), false)));
    bo.wait_say("You are a full member of Den again").await;
    bo.send(Command::TalkStart(den.clone()));
    kim.wait_say("Bo talking in Den").await;
    bo.send(Command::TalkStop);
}

/// With the account's setting on, the voice messages from contacts that
/// were missed play when the app connects again, the oldest first, and
/// are heard then. A channel's wait, as all of them do with the setting
/// off, which it is to start with.
#[tokio::test(flavor = "multi_thread")]
async fn missed_voice_messages_from_contacts_play_when_you_come_back() {
    let server = start_server_for_public_creation().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    befriend(&mut kim, &mut sam).await;
    befriend_bo(&mut bo, &mut sam).await;
    let den = share_channel(&mut kim, &mut sam, "Den").await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());

    // Off to start with: what Sam misses while away waits for him.
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    leave_voice(&mut kim, &den).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    // One summary for both, in the order they caught up.
    sam.wait_up_to(LOGIN_WAIT, |e| {
        matches!(e, Event::Say(t)
            if t == "Caught up: 1 missed voice message in Kim, 1 in Den."
                || t == "Caught up: 1 missed voice message in Den, 1 in Kim.")
    })
    .await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());

    // Turned on, nothing plays yet: he did not just come back.
    sam.send(Command::SetPlayMissed(true));
    sam.wait_all(&[
        &|e| {
            matches!(e, Event::Say(t)
                if t == "Missed voice messages from contacts now play when you come back.")
        },
        &|e| *e == Event::PlayMissed(true),
    ])
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());

    // Away again, Bo talks to him. When he is back, Kim's plays first,
    // which is the older, then Bo's; and the channel's waits.
    close(&mut sam).await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    leave_voice(&mut bo, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    let first = sam
        .wait(|e| plays_from(e, "kim") || plays_from(e, "bo"))
        .await;
    assert!(plays_from(&first, "kim"), "{first:?}");
    let heard = to_kim.clone();
    sam.wait(move |e| {
        assert!(!plays_from(e, "bo"), "Bo's played before Kim's was over");
        matches!(e, Event::Item { conversation, item, live: false }
            if *conversation == heard
                && matches!(item.kind, hermod_core::history::ItemKind::Voice { heard: true, .. }))
    })
    .await;
    sam.wait(|e| plays_from(e, "bo")).await;
    let waits = den.clone();
    sam.wait_all(&[
        &|e| matches!(e, Event::Say(t) if t == "No more missed voice messages."),
        &move |e| matches!(e, Event::Missed(counts) if *counts == vec![(waits.clone(), 1)]),
    ])
    .await;
    assert_eq!(frames_played(&sam), 6, "{:?}", sam.played());

    // The setting is the account's: it is on when he comes back, and
    // with nothing new missed, nothing plays.
    close(&mut sam).await;
    let mut sam = Client::start_with(Login {
        server: server.to_string(),
        username: "Sam".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store.clone()),
        keep_trying: false,
    });
    sam.wait(|e| *e == Event::PlayMissed(true)).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());

    // Off again, what is missed waits again.
    sam.send(Command::SetPlayMissed(false));
    sam.wait_all(&[
        &|e| {
            matches!(e, Event::Say(t)
                if t == "Missed voice messages from contacts now wait for you to play them.")
        },
        &|e| *e == Event::PlayMissed(false),
    ])
    .await;
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait_say("1 missed voice message in Kim.").await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());
}

/// A run of contacts' missed voice messages that the connection's end
/// cut short, here before it started, starts again when the connection
/// is back: nothing is new to the new connection, so nothing else
/// would start it, and the message would wait though the setting is on.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_of_missed_voice_messages_starts_again_when_the_connection_comes_back() {
    let mut server = start_server_with("example.org", false, false).await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    befriend(&mut kim, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    sam.send(Command::SetPlayMissed(true));
    sam.wait(|e| *e == Event::PlayMissed(true)).await;
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;

    // Sam is back, and the connection is lost in the moment before the
    // run starts.
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait_say("1 missed voice message in Kim.").await;
    server.kill();
    sam.wait(|e| *e == Event::Reconnecting).await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());
    server.start_again().await;
    sam.wait(is_resumed).await;
    sam.wait(|e| plays_from(e, "kim")).await;
    sam.wait_say("No more missed voice messages.").await;
    assert_eq!(frames_played(&sam), 3, "{:?}", sam.played());
}

/// With downloading ahead on, a missed voice message's audio comes as
/// the device catches up: playing it asks the server for nothing. On a
/// metered network with it on for Wi-Fi only, nothing comes ahead, and
/// playing downloads it.
#[tokio::test(flavor = "multi_thread")]
async fn missed_voice_messages_are_downloaded_ahead_when_allowed() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    befriend(&mut kim, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());
    let ahead = |when| Command::SetVoiceAhead {
        when,
        cap_mb: hermod_core::engine::MOBILE_CAP_MB,
    };
    let no_download = |e: &Event| {
        assert_ne!(
            *e,
            Event::Say("Downloading the voice message.".into()),
            "it was not downloaded ahead"
        );
        plays_from(e, "kim")
    };

    // On Wi-Fi only, on mobile data: nothing ahead.
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.send(Command::SetMetered(true));
    sam.send(ahead(VoiceAhead::OnWifi));
    sam.wait_say("1 missed voice message in Kim.").await;
    // What would have gone ahead had time to: a turn of three short
    // packets comes in well under a second.
    tokio::time::sleep(Duration::from_secs(5)).await;
    sam.send(Command::PlayMissed(to_kim.clone()));
    sam.wait_say("Downloading the voice message.").await;
    sam.wait(|e| plays_from(e, "kim")).await;
    sam.wait_say("No more missed voice messages.").await;

    // Always, on mobile data: ahead, within the day's cap.
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.send(Command::SetMetered(true));
    sam.send(ahead(VoiceAhead::Always));
    sam.wait_say("1 missed voice message in Kim.").await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    sam.send(Command::PlayMissed(to_kim.clone()));
    sam.wait(no_download).await;
    sam.wait_say("No more missed voice messages.").await;
    assert_eq!(frames_played(&sam), 3, "{:?}", sam.played());
}

/// A download can finish before the app gets to stop the run. While
/// someone is talking live, even a fully downloaded turn has not played.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_finished_during_live_talk_can_be_stopped_before_it_plays() {
    use hermod_proto::RoomEvent;
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::with_keys(&hub.addr, "Sam", &store).await;
    befriend(&mut kim, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());
    sam.send(Command::SetPlayMissed(true));
    sam.wait(|e| *e == Event::PlayMissed(true)).await;
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;

    let turn = hub.hold_next("Sam", |e| matches!(e, RoomEvent::Turn { .. }));
    let mut sam = Client::with_keys(&hub.addr, "Sam", &store).await;
    sam.wait_say("Downloading the voice message.").await;
    let turn = tokio::time::timeout(WAIT, turn).await.unwrap().unwrap();
    assert!(matches!(turn, RoomEvent::Turn { more: false, .. }));
    kim.send(Command::TalkStart(to_sam.clone()));
    kim.wait(|e| *e == talking(true, &to_sam)).await;
    sam.wait_say("Kim talking").await;
    hub.tell("Sam", turn);
    // A following notice on the same connection brackets the download.
    hub.tell(
        "Sam",
        RoomEvent::Error {
            edit: None,
            room: None,
            request: None,
            press: None,
            message: "Already connected.".into(),
        },
    );
    sam.wait(|e| {
        assert!(!plays_from(e, "kim"), "announced over live talk: {e:?}");
        matches!(e, Event::Say(t) if t == "Already connected.")
    })
    .await;
    sam.send(Command::StopPlaying);
    sam.send(Command::History(to_kim.clone()));
    sam.wait(|e| matches!(e, Event::History { .. })).await;
    kim.send(Command::TalkStop);
    sam.wait_say("Kim done").await;
    sam.send(Command::PlayMissed(to_kim));
    sam.wait(|e| {
        assert_ne!(*e, Event::Say("Downloading the voice message.".into()));
        plays_from(e, "kim")
    })
    .await;
}

/// Talking ends a run of contacts' missed voice messages that started by
/// itself, and so does Stop playing, also before the run has started.
/// What was not played to the end stays missed.
#[tokio::test(flavor = "multi_thread")]
async fn talking_or_stop_playing_ends_the_run_of_missed_voice_messages() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let link = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::with_keys(&link.addr, "Sam", &store).await;
    befriend(&mut kim, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());
    sam.send(Command::SetPlayMissed(true));
    sam.wait(|e| *e == Event::PlayMissed(true)).await;
    let missed = |n: u32| {
        let of = to_kim.clone();
        move |e: &Event| matches!(e, Event::Missed(counts) if *counts == vec![(of.clone(), n)])
    };

    // Two wait for Sam. The run starts with the first, and he talks.
    close(&mut sam).await;
    let first = leave_voice(&mut kim, &to_sam).await;
    leave_voice(&mut kim, &to_sam).await;
    // Seeing "Downloading" does not suspend the engine. Keep the real
    // answer in flight until Sam has taken the floor, even on busy CI.
    let download = link.hold_next("Sam", |e| matches!(e, hermod_proto::RoomEvent::Turn { .. }));
    let mut sam = Client::with_keys(&link.addr, "Sam", &store).await;
    sam.wait(missed(2)).await;
    sam.wait_say("Downloading the voice message.").await;
    let turn = tokio::time::timeout(WAIT, download).await.unwrap().unwrap();
    assert!(
        matches!(&turn, hermod_proto::RoomEvent::Turn { seq, more: false, .. } if *seq == first)
    );
    sam.send(Command::TalkStart(to_kim.clone()));
    sam.wait(|e| {
        assert!(!plays_from(e, "kim"), "it played on: {e:?}");
        *e == talking(true, &to_kim)
    })
    .await;
    link.tell("Sam", turn);
    tokio::time::sleep(Duration::from_secs(3)).await;
    sam.send(Command::TalkStop);
    sam.wait(|e| {
        assert!(!plays_from(e, "kim"), "it played on: {e:?}");
        *e == talking(false, &to_kim)
    })
    .await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());
    // Both are still missed, and play when asked for.
    sam.send(Command::PlayMissed(to_kim.clone()));
    sam.wait(|e| plays_from(e, "kim")).await;
    sam.wait(missed(1)).await;
    sam.send(Command::StopPlaying);

    // Stop playing while the run plays its first.
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    let mut sam = Client::with_keys(&link.addr, "Sam", &store).await;
    sam.wait(missed(2)).await;
    sam.wait(|e| plays_from(e, "kim")).await;
    sam.send(Command::StopPlaying);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let played = frames_played(&sam);
    assert!(played <= 3, "{:?}", sam.played());

    // Stop playing before the run has started: it does not start.
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    let mut sam = Client::with_keys(&link.addr, "Sam", &store).await;
    sam.wait_say("1 missed voice message in Kim.").await;
    sam.send(Command::StopPlaying);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());
    sam.send(Command::History(to_kim.clone()));
    let Event::History { items, .. } = sam
        .wait(|e| {
            assert!(!plays_from(e, "kim"), "it played: {e:?}");
            matches!(e, Event::History { .. })
        })
        .await
    else {
        unreachable!()
    };
    let waiting = items
        .iter()
        .filter(|i| {
            matches!(
                i.kind,
                hermod_core::history::ItemKind::Voice { heard: false, .. }
            )
        })
        .count();
    assert!(waiting >= 2, "{items:?}");
}

/// A run of contacts' missed voice messages leaves out whom the
/// account does not want to hear now: nobody while it is busy, and not
/// a contact whose notifications or voice are muted, or one that Solo
/// keeps quiet. Those wait, as they do with the setting off.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_of_missed_voice_messages_leaves_out_whom_you_do_not_want_to_hear() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    befriend(&mut kim, &mut sam).await;
    befriend_bo(&mut bo, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());
    let to_bo = Target::Contact("Bo".into());
    sam.send(Command::SetPlayMissed(true));
    sam.wait(|e| *e == Event::PlayMissed(true)).await;
    // Kim's wait, however many, and nothing else does.
    let only_kims = |n: u32| {
        let of = to_kim.clone();
        move |e: &Event| matches!(e, Event::Missed(counts) if *counts == vec![(of.clone(), n)])
    };
    let run_over = |e: &Event| matches!(e, Event::Say(t) if t == "No more missed voice messages.");

    // Busy: nothing plays by itself.
    sam.send(Command::SetStatus(Status {
        availability: Availability::Busy,
        message: String::new(),
    }));
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait(only_kims(1)).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());

    // Not busy, with Kim's notifications muted: Bo's plays, Kim's waits.
    sam.send(Command::SetStatus(Status::default()));
    sam.send(Command::SetMuted(to_kim.clone(), true));
    close(&mut sam).await;
    leave_voice(&mut bo, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait(|e| {
        assert!(!plays_from(e, "kim"), "Kim's played: {e:?}");
        plays_from(e, "bo")
    })
    .await;
    sam.wait_all(&[&run_over, &only_kims(1)]).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(frames_played(&sam), 3, "{:?}", sam.played());

    // Kim's voice muted: the same.
    sam.send(Command::SetMuted(to_kim.clone(), false));
    sam.send(Command::SetVoiceMuted(to_kim.clone(), true));
    close(&mut sam).await;
    leave_voice(&mut bo, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait_all(&[&run_over, &only_kims(1)]).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(frames_played(&sam), 3, "{:?}", sam.played());

    // Solo for Bo, turned on before the run starts: the same.
    sam.send(Command::SetVoiceMuted(to_kim.clone(), false));
    close(&mut sam).await;
    leave_voice(&mut bo, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.send(Command::Solo(Some(to_bo.clone())));
    sam.wait_all(&[&run_over, &only_kims(1)]).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(frames_played(&sam), 3, "{:?}", sam.played());

    // With none of that, Kim's play when he next comes back to more:
    // the one that waited all along, then the new one.
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait_all(&[&run_over, &|e| *e == Event::Missed(Vec::new())])
        .await;
    assert_eq!(frames_played(&sam), 6, "{:?}", sam.played());
}

/// A voice message that is no longer there does not end the run: it is
/// left out, and the ones after it play.
#[tokio::test(flavor = "multi_thread")]
async fn a_voice_message_that_is_gone_does_not_end_the_run() {
    use hermod_core::history::ItemKind;
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    befriend(&mut kim, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());
    let missed = |n: u32| {
        let of = to_kim.clone();
        move |e: &Event| matches!(e, Event::Missed(counts) if *counts == vec![(of.clone(), n)])
    };

    // With the setting off, two wait for Sam: his device knows them and
    // has downloaded neither.
    close(&mut sam).await;
    leave_voice(&mut kim, &to_sam).await;
    leave_voice(&mut kim, &to_sam).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait(missed(2)).await;
    sam.send(Command::SetPlayMissed(true));
    sam.wait(|e| *e == Event::PlayMissed(true)).await;
    close(&mut sam).await;

    // While he is away, Kim deletes the first for everyone and leaves a
    // third.
    kim.send(Command::History(to_sam.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let first = items
        .iter()
        .filter(|i| i.own && i.seq > 0 && matches!(i.kind, ItemKind::Voice { .. }))
        .min_by_key(|i| i.seq)
        .expect("Kim's first voice message, numbered by the server");
    kim.send(Command::DeleteItem {
        conversation: to_sam.clone(),
        id: first.id,
        everywhere: true,
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    leave_voice(&mut kim, &to_sam).await;

    // Back, the two that are left play, and the run says it is over.
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait_all(&[
        &|e| matches!(e, Event::Say(t) if t == "No more missed voice messages."),
        &|e| *e == Event::Missed(Vec::new()),
    ])
    .await;
    assert_eq!(frames_played(&sam), 6, "{:?}", sam.played());
}

/// A voice message that is deleted for everyone while it plays in a
/// run stops there, and the run goes on with the next one.
#[tokio::test(flavor = "multi_thread")]
async fn a_voice_message_deleted_while_it_plays_does_not_end_the_run() {
    use hermod_core::history::ItemKind;
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    befriend(&mut kim, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    let to_kim = Target::Contact("Kim".into());
    sam.send(Command::SetPlayMissed(true));
    sam.wait(|e| *e == Event::PlayMissed(true)).await;
    close(&mut sam).await;

    // Two wait for Sam. The first takes about four seconds to play:
    // 33 packets. The second is 3.
    leave_long_voice(&mut kim, &to_sam).await;
    leave_voice(&mut kim, &to_sam).await;
    kim.send(Command::History(to_sam.clone()));
    let Event::History { items, .. } = kim.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let first = items
        .iter()
        .filter(|i| i.own && i.seq > 0 && matches!(i.kind, ItemKind::Voice { .. }))
        .min_by_key(|i| i.seq)
        .expect("Kim's first voice message, numbered by the server")
        .id;

    // Back, the run starts with the first. Kim deletes it while it
    // plays.
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait(|e| plays_from(e, "kim")).await;
    // Until the speaker has its start.
    while frames_played(&sam) == 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    kim.send(Command::DeleteItem {
        conversation: to_sam.clone(),
        id: first,
        everywhere: true,
    });
    sam.wait(|e| matches!(e, Event::ItemRemoved { conversation, .. } if *conversation == to_kim))
        .await;
    // It stopped where it was: not all of it went to the speaker.
    let of_first = frames_played(&sam);
    assert!((1..33).contains(&of_first), "{:?}", sam.played());
    // The run goes on with the second, all of it, and says it is over.
    sam.wait_all(&[
        &|e| plays_from(e, "kim"),
        &|e| matches!(e, Event::Say(t) if t == "No more missed voice messages."),
        &|e| *e == Event::Missed(Vec::new()),
    ])
    .await;
    assert_eq!(frames_played(&sam), of_first + 3, "{:?}", sam.played());
    // The first is gone from Sam's device.
    sam.send(Command::History(to_kim.clone()));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let voice = items
        .iter()
        .filter(|i| matches!(i.kind, ItemKind::Voice { .. }))
        .count();
    assert_eq!(voice, 1, "{items:?}");
}

/// A move to a new key is an admin's as well as an owner's. With only
/// an admin connected, the admin's ban from a private channel
/// moves it, the server takes the move, and the owner's device follows
/// when it is next connected.
#[tokio::test(flavor = "multi_thread")]
async fn an_admin_moves_a_channel_to_a_new_key() {
    use engine::LinkTerms;
    use hermod_proto::moderation::Level;
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let kim_store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&server, "Kim", &kim_store).await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let once = || LinkTerms {
        uses: Some(1),
        ..LinkTerms::default()
    };

    // Bo and Sam are members, and Kim, who owns the channel, makes Bo
    // an admin.
    for joiner in [&mut bo, &mut sam] {
        let (member, _) = invite_link(&mut kim, "Den", once()).await;
        joiner.send(Command::JoinLink(member));
        joiner.wait(|e| *e == Event::Secured(den.clone())).await;
    }
    for client in [&mut kim, &mut bo, &mut sam] {
        client.wait_online("Den", 2).await;
    }
    // Kim's device may still be looking up Bo's keys: it sees him in
    // the channel before the answer comes.
    make_staff(&mut kim, "Den", "Bo", Level::Admin).await;
    bo.wait_say("You are now an Admin of Den").await;

    // Kim goes. Bo bans Sam, and his device moves the channel: an
    // admin's ban from a private channel is not left with the old
    // key.
    close(&mut kim).await;
    bo.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Ban("Sam".into()),
    });
    let mut said = Vec::new();
    let until = tokio::time::Instant::now() + Duration::from_secs(30);
    while let Ok(Some(e)) = tokio::time::timeout_at(until, bo.events.recv()).await {
        if let Event::Say(text) = e {
            let done = text.contains("Den changed its key");
            said.push(text);
            if done {
                break;
            }
        }
    }
    assert!(
        said.iter()
            .any(|t| t.starts_with("Banned Sam from Den. The channel's key changes")),
        "{said:?}"
    );
    assert!(
        said.iter().any(|t| t.contains("Den changed its key")),
        "{said:?}"
    );
    assert!(
        !said.iter().any(|t| t.starts_with("Could not change")),
        "{said:?}"
    );

    // Kim comes back, and her device follows the move.
    let mut kim = Client::with_keys(&server, "Kim", &kim_store).await;
    kim.wait_up_to(
        Duration::from_secs(20),
        |e| matches!(e, Event::Say(t) if t.contains("Den changed its key")),
    )
    .await;
    for client in [&mut kim, &mut bo] {
        client.wait_online("Den", 1).await;
    }
}

/// Joins `joiner` to private channel `channel` with a plain invite
/// link of `admin`'s.
async fn join_with_link(admin: &mut Client, joiner: &mut Client, channel: &str) {
    let (link, _) = invite_link(admin, channel, engine::LinkTerms::default()).await;
    joiner.send(Command::JoinLink(link));
    joiner
        .wait(|e| *e == Event::Secured(Target::Channel(channel.into())))
        .await;
}

/// Asks `client` who can hear `channel` until `ok` says the answer is
/// right, for a minute at most: changes the server raises from its
/// command line are looked for every 30 seconds.
async fn hearers_until(
    client: &mut Client,
    channel: &Target,
    ok: impl Fn(&[engine::Hearer]) -> bool,
) {
    let mut hearers = Vec::new();
    for _ in 0..300 {
        hearers = hearers_of(client, channel).await;
        if ok(&hearers) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("{hearers:?}");
}

/// Waits, up to 30 seconds, until `client` has said exactly `said` and
/// sent an event `then` matches, in either order.
async fn says_and(client: &mut Client, said: &str, then: impl Fn(&Event) -> bool) {
    let end = tokio::time::Instant::now() + Duration::from_secs(30);
    let (mut heard, mut seen) = (false, false);
    let mut got = Vec::new();
    while !(heard && seen) {
        let Ok(Some(e)) = tokio::time::timeout_at(end, client.events.recv()).await else {
            panic!("heard {heard}, seen {seen}, after {got:?}");
        };
        heard |= matches!(&e, Event::Say(t) if t == said);
        seen |= then(&e);
        got.push(e);
    }
}

/// Waits until `address` is among those `client` counts as hearing
/// `channel`, or is not (`wanted`).
async fn hears(client: &mut Client, channel: &Target, address: &str, wanted: bool) {
    hearers_until(client, channel, |hearers| {
        hearers.iter().any(|h| h.address == address) == wanted
    })
    .await;
}

/// A guest pass ends while only a plain member of the channel is
/// online: no Admin or Owner. The server asks that member's device,
/// which takes the guest out on what the guest signed, and the guest's
/// device gets no key after that.
#[tokio::test(flavor = "multi_thread")]
async fn a_guest_pass_ends_with_only_a_plain_member_online() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut removals = hub.removals_of("Bo");
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    join_with_link(&mut kim, &mut bo, "Den").await;
    let (pass, _) = invite_link(
        &mut kim,
        "Den",
        engine::LinkTerms {
            uses: Some(1),
            guest: Some(8),
            ..engine::LinkTerms::default()
        },
    )
    .await;
    sam.send(Command::JoinLink(pass));
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    hears(&mut bo, &den, "sam@example.org", true).await;
    // Kim, the channel's Owner, goes away.
    close(&mut kim).await;

    sam.wait_up_to(
        Duration::from_secs(30),
        |e| matches!(e, Event::Say(t) if t.starts_with("Your guest pass for Den ended.")),
    )
    .await;
    // Bo's device took Sam out, as the server asked, and says why.
    bo.wait_up_to(
        Duration::from_secs(30),
        |e| matches!(e, Event::Say(t) if t == "Sam's guest pass for Den ended."),
    )
    .await;
    hears(&mut bo, &den, "sam@example.org", false).await;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(30), removals.recv())
            .await
            .unwrap(),
        Some(RemovalResponse::Submitted),
    );
    send_when_taken(&mut bo, &den, "after the pass").await;
    drop(kim);
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    let got = kim
        .wait_up_to(
            Duration::from_secs(30),
            |e| matches!(e, Event::Item { item, .. } if !item.own && text_of(e).as_deref() == Some("after the pass")),
        )
        .await;
    assert_eq!(text_of(&got).as_deref(), Some("after the pass"));
    while let Ok(Some(e)) =
        tokio::time::timeout(Duration::from_millis(1500), sam.events.recv()).await
    {
        assert_ne!(text_of(&e).as_deref(), Some("after the pass"), "{e:?}");
    }
}

/// Waits until `client` counts `wanted` devices of `address` in
/// `channel`.
async fn devices_of(client: &mut Client, channel: &Target, address: &str, wanted: u32) {
    hearers_until(client, channel, |hearers| {
        hearers
            .iter()
            .find(|h| h.address == address)
            .map_or(0, |h| h.devices)
            == wanted
    })
    .await;
}

/// Kim loses her phone and forgets it from her laptop. The laptop
/// signs a list of her devices without the phone, and the phone's
/// places are taken out of every channel it was in, though it never
/// comes back to leave.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_device_is_cut_from_every_channel_by_the_accounts_other_device() {
    let server = start_server_for_public_creation().await;
    let mut laptop = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut laptop, &mut sam, "Lobby").await;
    laptop.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    laptop.wait(|e| *e == Event::Secured(den.clone())).await;
    join_with_link(&mut laptop, &mut sam, "Den").await;

    // The phone stays logged in, so it stays among Kim's devices when it
    // is gone: a login that does not is let go as it disconnects.
    let mut phone = Client::start_with(Login {
        server: server.addr.clone(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: Some("Kim's phone".into()),
        key_store: None,
        keep_trying: false,
    });
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    laptop.wait(|e| *e == Event::LinkRequested).await;
    laptop.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    phone
        .wait_all(&[&|e| *e == Event::Secured(lobby.clone()), &|e| {
            *e == Event::Secured(den.clone())
        }])
        .await;
    for channel in [&lobby, &den] {
        devices_of(&mut sam, channel, "kim@example.org", 2).await;
    }
    // The phone is lost: it never connects again.
    drop(phone);
    laptop.send(Command::Send(ClientMessage::ListDevices));
    let Event::Devices(devices) = laptop
        .wait(|e| matches!(e, Event::Devices(d) if d.len() == 2))
        .await
    else {
        unreachable!()
    };
    let lost = devices.iter().find(|d| !d.this_device).unwrap().id;
    laptop.send(Command::Send(ClientMessage::ForgetDevice {
        device: Some(lost),
    }));
    for channel in [&lobby, &den] {
        devices_of(&mut sam, channel, "kim@example.org", 1).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn staff_closure_requires_a_live_review_for_the_chosen_account() {
    let server = start_server().await;
    let mut root = Client::logged_in(&server, "Rae").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    async fn review(root: &mut Client) -> u32 {
        root.send(Command::ReviewClosure("sam".into()));
        let Event::StaffClosure { number, question } =
            root.wait(|e| matches!(e, Event::StaffClosure { .. })).await
        else {
            unreachable!()
        };
        assert!(question.starts_with("Close Sam permanently?"));
        number
    }
    let first = review(&mut root).await;
    root.send(Command::CancelClosure(first));
    root.send(Command::ConfirmClosure(first));
    root.wait_say("Review that account again before closing it.")
        .await;
    sam.send(Command::ChannelLimits);
    sam.wait(|e| matches!(e, Event::ChannelLimits { asked: true, .. }))
        .await;
    let fresh = review(&mut root).await;
    root.send(Command::ConfirmClosure(fresh));
    root.wait_say("Closed the account Sam.").await;
    sam.wait(|e| matches!(e,Event::Closed(why) if why.contains("closed your account")))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_your_account_checks_owned_channels_before_the_final_question() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let den = Target::Channel("Den".into());
    kim.send(Command::CreatePrivateChannel("Den".into()));
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    kim.send(Command::ReviewDeletion);
    kim.wait(|e|{
        assert!(!matches!(e,Event::AccountReview{..}),"asked before settlement");
        matches!(e,Event::Say(s) if s.contains("Den")&&s.contains("hand over the channel or delete it"))
    }).await;
    kim.wait_say("Finish the checklist").await;
    kim.send(Command::CancelAccount);
    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Close,
    });
    kim.wait_say("Den was deleted.").await;
    kim.send(Command::ReviewDeletion);
    let Event::AccountReview { number, question } =
        kim.wait(|e| matches!(e, Event::AccountReview { .. })).await
    else {
        unreachable!()
    };
    assert!(question.starts_with("Delete your account for good?"));
    kim.send(Command::ConfirmAccount(number));
    kim.wait_say("Your account was deleted.").await;
}

/// The server's staff delete Sam's account. The server signs that it
/// closed it, and the members' devices take Sam's devices out of every
/// channel he was in.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_account_leaves_every_group() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    join_with_link(&mut kim, &mut sam, "Den").await;
    for channel in [&lobby, &den] {
        hears(&mut kim, channel, "sam@example.org", true).await;
    }
    close(&mut sam).await;
    server.run(&["user", "delete", "Sam", "--confirm"], "");
    // Once for each channel, saying who closed the account.
    for _ in [&lobby, &den] {
        kim.wait_up_to(
            Duration::from_secs(60),
            |e| matches!(e, Event::Say(t) if t == "Sam's account was closed by example.org."),
        )
        .await;
    }
    for channel in [&lobby, &den] {
        hears(&mut kim, channel, "sam@example.org", false).await;
    }
}

/// Sam leaves a channel for good. What his device signs to leave goes
/// to the members, and the first of their devices the server asks
/// takes his place out at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_leave_removes_the_place_at_once() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    join_with_link(&mut kim, &mut sam, "Den").await;
    hears(&mut kim, &den, "sam@example.org", true).await;
    sam.send(Command::Remove(den.clone()));
    sam.wait_lists(|channels, _| !channels.iter().any(|c| c.name == "Den"))
        .await;
    hears(&mut kim, &den, "sam@example.org", false).await;
}

/// The server ([`RogueHub`]) asks Kim's device to carry out changes it
/// made up: a kick nobody on the staff signed, a closure no server
/// signed, a leave Sam's device did not sign, and a device list Sam's
/// account did not sign. Kim's device refuses each, and takes nobody
/// out.
#[tokio::test(flavor = "multi_thread")]
async fn a_hub_sending_false_dues_removes_nobody() {
    use hermod_proto::{
        binding::{Channel, Id},
        control::{AccountStanding, Authority, Standing},
        due::ActionKind,
        proposed::{Cause, Departure, Evidence},
        record::{Digest, Signed},
    };
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut removals = hub.removals_of("Kim");
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let lobby = share_channel(&mut kim, &mut sam, "Lobby").await;
    let sam_address = "sam@example.org";
    hears(&mut kim, &lobby, sam_address, true).await;
    let (live, places) = hub.current_removal_state("Kim");
    let place = places
        .into_iter()
        .find(|p| p.account.address == sam_address)
        .unwrap();
    let at = &live.position;
    let room = &at.group.room;
    let authority = Authority {
        channel: Channel {
            host: "example.org".into(),
            creation: Id::fresh(),
            origin_hash: hermod_proto::moderation::first_link(room),
        },
        revision: at.control_revision,
        private: false,
        roster: Digest([1; 32]),
        policy: None,
        transition: None,
    };
    let stranger = hermod_e2ee::AccountSecret::generate();
    let signer = ed25519_dalek::SigningKey::from_bytes(&[17; 32]);
    let now = live.issuer.at;
    let event = AccountStanding {
        account: place.account.clone(),
        issuer: live.issuer.clone(),
        sequence: 1,
        event: Id::fresh(),
        standing: Standing::Closed,
    };
    let causes = [
        Cause::Kick {
            authority,
            action: stranger.sign_channel_action(
                room,
                (&at.group.group, at.epoch),
                sam_address,
                ActionKind::Kick,
                now as u64,
            ),
        },
        Cause::Closed {
            event: Signed::sign(&event, &signer).unwrap(),
        },
        Cause::Left {
            departure: Signed::sign(
                &Departure {
                    place: place.clone(),
                    at: now,
                },
                &signer,
            )
            .unwrap(),
        },
        Cause::Delisted {
            account: place.account.clone(),
            list: stranger.sign_device_list(sam_address, 99, Vec::new()),
        },
    ];
    for source in causes {
        let mut false_state = live.clone();
        false_state.batch = Id::fresh();
        false_state.position.revision += 1;
        false_state.available.push(Evidence {
            id: Id::fresh(),
            source,
        });
        let state = Signed::sign(&false_state, &signer).unwrap();
        hub.tell(
            "Kim",
            hermod_proto::RoomEvent::Group {
                hub: None,
                answer: Box::new(hermod_proto::wire::Event::State { state }),
            },
        );
        hears(&mut kim, &lobby, sam_address, true).await;
        while let Ok(response) = removals.try_recv() {
            assert_ne!(response, RemovalResponse::Submitted);
        }
    }
    // Nobody went: Sam still hears, and hears what Kim says.
    let hearers = hearers_of(&mut kim, &lobby).await;
    assert!(
        hearers.iter().any(|h| h.address == sam_address),
        "{hearers:?}"
    );
    send_when_taken(&mut kim, &lobby, "still here").await;
    let got = sam
        .wait_up_to(
            Duration::from_secs(30),
            |e| matches!(e, Event::Item { item, .. } if !item.own && text_of(e).as_deref() == Some("still here")),
        )
        .await;
    assert_eq!(text_of(&got).as_deref(), Some("still here"));
}

/// A later invitation can be presented while a kick is pending. The
/// new phone must not join the held epoch. The server runs its startup
/// cleanup an hour on, then Kim commits the kick and the new phone
/// comes in. The old action must not take the new phone out.
#[tokio::test(flavor = "multi_thread")]
async fn a_kick_carried_out_an_hour_late_spares_a_device_that_came_back() {
    let mut server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let kim_store = dir.path().join("kim.db");
    let mut kim = Client::with_keys(&hub.addr, "Kim", &kim_store).await;
    let mut laptop = Client::logged_in(&hub.addr, "Sam").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    join_with_link(&mut kim, &mut laptop, "Den").await;
    devices_of(&mut kim, &den, "sam@example.org", 1).await;

    // The kick goes through; Kim's change to the group does not.
    hub.drops_changes_of(Some("Kim"));
    kim.send(Command::Moderate {
        channel: "Den".into(),
        what: Moderate::Kick("Sam".into()),
    });
    laptop.wait_say("You were kicked from Den.").await;
    // The notice and nomination travel independently. Make the
    // interrupted submission observable before linking a second device.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while hub.dropped() == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the nominated member did not submit the kick"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // No answer to the old change can keep a talk request alive.
    // Kim gets a definite stop even if the change never settles.
    kim.send(Command::TalkStart(den.clone()));
    kim.wait(|e| {
        assert_ne!(*e, talking(true, &den), "capture during a pending kick");
        *e == talking(false, &den)
    })
    .await;
    kim.wait_say("Membership is still being updated. Press again when the room is ready.")
        .await;
    kim.send(Command::TalkStop);
    // Sam links a phone, which comes in with a new link, and puts the
    // laptop away.
    let mut phone = Client::start_with(Login {
        server: hub.addr.clone(),
        username: "Sam".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(dir.path().join("phone.db")),
        keep_trying: false,
    });
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    laptop.wait(|e| *e == Event::LinkRequested).await;
    laptop.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    phone
        .wait_lists(|channels, _| channels.iter().any(|c| c.name == "Den"))
        .await;
    let (link, _) = invite_link(&mut kim, "Den", engine::LinkTerms::default()).await;
    phone.send(Command::JoinLink(link));
    let paused = |e: &Event| {
        assert_ne!(*e, Event::Secured(den.clone()), "joined during a hold");
        matches!(e, Event::Say(s) if s.contains("Den is paused while membership is updated"))
    };
    phone.wait(paused).await;
    assert!(hub.dropped() > 0, "the kick must still be in flight");
    close(&mut laptop).await;
    drop(laptop);
    close(&mut kim).await;
    drop(kim);

    // Exercise startup cleanup an hour on. Synchronize clocks again
    // before the phone proves a fresh, short-lived binding.
    server.start_again_with_clock(3600).await;
    server.start_again_with_clock(0).await;
    hub.drops_changes_of(None);
    phone
        .wait_up_to(Duration::from_secs(30), |e| {
            assert_ne!(
                *e,
                Event::Secured(den.clone()),
                "joined before Kim returned"
            );
            *e == Event::Say("Reconnected.".into())
        })
        .await;
    let mut kim = Client::with_keys(&hub.addr, "Kim", &kim_store).await;
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    phone
        .wait_up_to(Duration::from_secs(30), |e| {
            *e == Event::Secured(den.clone())
        })
        .await;
    devices_of(&mut kim, &den, "sam@example.org", 1).await;
    send_when_taken(&mut kim, &den, "welcome back").await;
    let got = phone
        .wait_up_to(
            Duration::from_secs(30),
            |e| matches!(e, Event::Item { item, .. } if !item.own && text_of(e).as_deref() == Some("welcome back")),
        )
        .await;
    assert_eq!(text_of(&got).as_deref(), Some("welcome back"));
}

/// A device that was away while the group moved on reads what it missed
/// through the keys of history alone. Kim writes in Testers while Sam's
/// device is off; then three changes to the group (Bo and Rae join, Bo
/// is banned) put it more epochs past Kim's message than MLS keeps
/// (two). Sam's device comes back, takes the changes, and opens the
/// message the server kept with the text history key of its epoch.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_away_reads_what_it_missed_through_history_keys() {
    let server = start_server_for_public_creation().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let sam_login = || Login {
        server: server.to_string(),
        username: "Sam".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(store.clone()),
        keep_trying: false,
    };
    let testers = Target::Channel("Testers".into());
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::start_with(sam_login());
    sam.wait_logged_in().await;
    kim.send(Command::CreateChannel("Testers".into()));
    kim.wait(|e| *e == Event::Secured(testers.clone())).await;
    sam.send(Command::AddChannel("testers".into()));
    kim.wait_say("Sam joined Testers").await;
    sam.wait(|e| *e == Event::Secured(testers.clone())).await;
    sam.send(Command::Quit);
    sam.wait(|e| matches!(e, Event::Closed(_))).await;

    kim.send(Command::SendMessage {
        to: testers.clone(),
        text: "while you were away".into(),
        reply_to: None,
    });
    kim.wait(|e| matches!(e, Event::Item { item, .. } if item.own && item.seq > 0))
        .await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    bo.send(Command::AddChannel("testers".into()));
    kim.wait_say("Bo joined Testers").await;
    bo.wait(|e| *e == Event::Secured(testers.clone())).await;
    let mut rae = Client::logged_in(&server, "Rae").await;
    rae.send(Command::AddChannel("testers".into()));
    kim.wait_say("Rae joined Testers").await;
    rae.wait(|e| *e == Event::Secured(testers.clone())).await;
    kim.send(Command::Moderate {
        channel: "Testers".into(),
        what: Moderate::Ban("Bo".into()),
    });
    kim.wait_say("Bo left Testers").await;

    let mut sam = Client::start_with(sam_login());
    sam.wait_say("1 new message in Testers").await;
    sam.send(Command::History(testers.clone()));
    let Event::History { items, .. } = sam.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    let texts: Vec<_> = items
        .iter()
        .filter_map(|i| match &i.kind {
            hermod_core::history::ItemKind::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["while you were away"]);
}

/// The texts of a conversation's history as `client` reads it now.
async fn texts_of(client: &mut Client, target: &Target) -> Vec<String> {
    client.send(Command::History(target.clone()));
    let Event::History { items, .. } = client.wait(|e| matches!(e, Event::History { .. })).await
    else {
        unreachable!()
    };
    items
        .iter()
        .filter_map(|i| match &i.kind {
            hermod_core::history::ItemKind::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Waits until the hub passed `account`'s devices `parts` parts of
/// history bundles.
async fn bundles_reach(hub: &RogueHub, account: &str, parts: usize) {
    for _ in 0..300 {
        if hub.bundles_to(account) >= parts {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{account} was handed no history");
}

/// Someone who joins a public channel is handed the last day of its
/// history by a member's device, and reads what was written before they
/// came; a new device of a member's own account is handed what the
/// account could read.
#[tokio::test(flavor = "multi_thread")]
async fn a_newcomer_to_a_public_channel_is_handed_the_last_day() {
    let server = start_server_for_public_creation().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let testers = Target::Channel("Testers".into());
    kim.send(Command::CreateChannel("Testers".into()));
    kim.wait(|e| *e == Event::Secured(testers.clone())).await;
    kim.send(Command::SendMessage {
        to: testers.clone(),
        text: "before you came".into(),
        reply_to: None,
    });
    kim.wait(|e| matches!(e, Event::Item { item, .. } if item.own && item.seq > 0))
        .await;

    let mut sam = Client::logged_in(&server, "Sam").await;
    sam.send(Command::AddChannel("testers".into()));
    sam.wait_say("Testers: you can read and hear the last day of history.")
        .await;
    sam.wait_say("1 new message in Testers.").await;
    assert_eq!(texts_of(&mut sam, &testers).await, ["before you came"]);

    // Kim's new device, once linked, is in Kim's channels, and reads
    // what Kim could.
    let mut phone = Client::start(&server, "Kim", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    kim.wait(|e| *e == Event::LinkRequested).await;
    kim.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    phone.wait_say("Testers: you can read").await;
    // Kim's own message, from the laptop: fetched, never said as new.
    phone
        .wait(|e| matches!(e, Event::Item { item, live: false, .. } if item.own))
        .await;
    assert_eq!(texts_of(&mut phone, &testers).await, ["before you came"]);
}

/// Someone invited into a private channel is handed nothing from
/// before they came: the channel's rules give newcomers no history.
#[tokio::test(flavor = "multi_thread")]
async fn a_newcomer_to_an_invite_only_channel_is_handed_nothing() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let club = Target::Channel("Book club".into());
    kim.send(Command::CreatePrivateChannel("Book club".into()));
    kim.wait(|e| *e == Event::Secured(club.clone())).await;
    kim.send(Command::SendMessage {
        to: club.clone(),
        text: "before you came".into(),
        reply_to: None,
    });
    kim.wait(|e| matches!(e, Event::Item { item, .. } if item.own && item.seq > 0))
        .await;
    // Sam was handed the contact conversation's history already.
    let handed = hub.bundles_to("Sam");
    kim.send(Command::InviteToChannel {
        channel: "Book club".into(),
        who: "Sam".into(),
    });
    accept_invitation(&mut sam, "Book club").await;
    sam.wait(|e| *e == Event::Secured(club.clone())).await;
    // The member's device answers, with nothing in it, once it has Sam in
    // its group: so Kim's next message is sealed for Sam too. Sam's
    // device, which takes what comes in order, says nothing of the
    // bundle before that message.
    bundles_reach(&hub, "Sam", handed + 1).await;
    kim.send(Command::SendMessage {
        to: club.clone(),
        text: "after you came".into(),
        reply_to: None,
    });
    sam.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.starts_with("Book club: you can")),
            "handed history: {e:?}"
        );
        matches!(e, Event::Item { item, .. } if !item.own)
    })
    .await;
    assert_eq!(texts_of(&mut sam, &club).await, ["after you came"]);
}

/// A server that says a joiner keeps more history than it does gets it
/// no more: the joiner's device keeps only what its own **Keep my
/// history for** allows.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_widens_a_hand_off_gets_the_joiner_no_more() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    hub.widens_history();
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let testers = Target::Channel("Testers".into());
    kim.send(Command::CreateChannel("Testers".into()));
    kim.wait(|e| *e == Event::Secured(testers.clone())).await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    sam.send(Command::SetKeep(hermod_proto::Retention {
        text_days: 30,
        text_count: 1000,
        voice_hours: 1,
        voice_count: 1000,
    }));
    sam.wait(|e| matches!(e, Event::Keep { changed: true, .. }))
        .await;
    sam.send(Command::AddChannel("testers".into()));
    sam.wait_say(
        "Testers: you can read the last day of history, and hear the last hour of history.",
    )
    .await;
}

/// A channel's Admin sets how far back newcomers can read and hear: the
/// app says so, the summary of the rules says it, and someone who joins
/// then is handed that, here nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_channel_that_gives_newcomers_no_history_hands_them_none() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let testers = Target::Channel("Testers".into());
    kim.send(Command::CreateChannel("Testers".into()));
    kim.wait(|e| *e == Event::Secured(testers.clone())).await;
    kim.send(Command::Moderate {
        channel: "Testers".into(),
        what: Moderate::NewcomerHistory(hermod_proto::moderation::NewcomerHistory::None),
    });
    kim.wait_say("People who join Testers get no history from before they joined.")
        .await;
    kim.send(Command::Moderate {
        channel: "Testers".into(),
        what: Moderate::Show,
    });
    kim.wait_say("People who join get no history from before they joined.")
        .await;
    kim.send(Command::SendMessage {
        to: testers.clone(),
        text: "before you came".into(),
        reply_to: None,
    });
    kim.wait(|e| matches!(e, Event::Item { item, .. } if item.own && item.seq > 0))
        .await;

    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    sam.send(Command::AddChannel("testers".into()));
    sam.wait(|e| *e == Event::Secured(testers.clone())).await;
    bundles_reach(&hub, "Sam", 1).await;
    kim.send(Command::SendMessage {
        to: testers.clone(),
        text: "after you came".into(),
        reply_to: None,
    });
    sam.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.starts_with("Testers: you can")),
            "handed history: {e:?}"
        );
        matches!(e, Event::Item { item, .. } if !item.own)
    })
    .await;
    assert_eq!(texts_of(&mut sam, &testers).await, ["after you came"]);
}

/// Waits until `what` holds of the hub ([`RogueHub`]), which says
/// nothing when it changes.
async fn hub_reaches(what: &str, holds: impl Fn() -> bool) {
    hub_reaches_within(what, 60, holds).await;
}

/// As [`hub_reaches`], waiting up to `seconds`.
async fn hub_reaches_within(what: &str, seconds: u32, holds: impl Fn() -> bool) {
    for _ in 0..seconds * 10 {
        if holds() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the hub never saw {what}");
}

/// Whether `account`'s devices turned down a hand-off of history as one
/// for a joiner that does not check out.
fn turned_down_history(hub: &RogueHub, account: &str) -> bool {
    let asked = hub.history_dues_to(account);
    hub.refused_by(account)
        .iter()
        .any(|(n, why)| *why == hermod_proto::due::DueRefusal::BadBacking && asked.contains(n))
}

/// Waits until `account`'s devices turned down a hand-off of history
/// ([`turned_down_history`]).
async fn history_turned_down(hub: &RogueHub, account: &str) {
    hub_reaches(&format!("{account} turn down a hand-off"), || {
        turned_down_history(hub, account)
    })
    .await;
}

/// A member's device hands no history to a device that came into an
/// private channel with no ticket that checks out, not even none: it
/// turns the hand-off down. The server ([`RogueHub`]) lets Bo in with
/// nothing to show, and drops the change of Kim's that takes Bo out, so
/// Bo is still in the group when Kim's device is asked. Before, it
/// handed Bo a bundle.
#[tokio::test(flavor = "multi_thread")]
async fn a_joiner_whose_ticket_is_refused_is_handed_no_history() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let bo = Client::logged_in(&hub.addr, "Bo").await;
    let den = Target::Channel("Den".into());
    kim.send(Command::CreatePrivateChannel("Den".into()));
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    send_when_taken(&mut kim, &den, "before you came").await;
    let (link, _) = invite_link(&mut kim, "Den", engine::LinkTerms::default()).await;
    hub.lets_in_bare("Bo");
    hub.request_refused_history();
    hub.drops_changes_of(Some("Kim"));
    bo.send(Command::JoinLink(link));
    kim.wait_up_to(Duration::from_secs(60), |e| {
        matches!(e, Event::Say(said) if said.starts_with("bo came into Den with no invite link to show"))
    })
    .await;
    history_turned_down(&hub, "Kim").await;
    assert!(!hub.asked_for_history("Bo"));
    assert_eq!(hub.bundles_to("Bo"), 0);
}

/// Nor to a device that is not on its account's signed list of devices,
/// as the member's device has it. The server ([`RogueHub`]) gives Kim's
/// device the first list of Sam's devices it saw, from before Sam linked
/// a phone, and drops the change of Kim's that takes the phone out. Sam's
/// own devices are not asked: Kim's is. Before, it handed the phone a
/// bundle.
///
/// The key log catches the old answer: it is of an older head than Kim's
/// device kept, so the log looks to it as if it went back, and Sam cannot
/// be checked. The hand-off waits for the phone to check out, and is
/// turned down when it has not after a minute.
#[tokio::test(flavor = "multi_thread")]
async fn a_joiner_off_its_accounts_device_list_is_handed_no_history() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let den = den_without_contacts(&mut kim, &mut sam).await;
    hub.hands_old_entry_of("Sam");
    hub.drops_changes_of(Some("Kim"));
    hub.keeps_history_dues_from("Sam");
    // Kim's device may still hand Sam's first device what it is owed
    // from joining Den: only what reaches the phone counts.
    let before_phone = hub.connections();

    let mut phone = Client::start(&hub.addr, "Sam", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    sam.wait(|e| *e == Event::LinkRequested).await;
    sam.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    phone.wait(|e| *e == Event::Secured(den.clone())).await;
    hub_reaches_within("Kim turn down a hand-off", 3 * 60, || {
        turned_down_history(&hub, "Kim")
    })
    .await;
    assert_eq!(hub.bundles_to_connections_after("Sam", before_phone), 0);
}

/// A verified member whose keys changed is handed no history until the
/// user accepts the new keys, as their voice is not heard until then;
/// then they are. Kim's device holds the hand-off meanwhile, and does
/// not turn it down: Sam's new device is in the group as it should be.
/// Before, it handed the history at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_verified_member_with_new_keys_is_handed_history_once_they_are_accepted() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    kim.send(Command::SetVerified("Sam".into(), true));
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && c.verified)))
        .await;
    let testers = Target::Channel("Testers".into());
    kim.send(Command::CreateChannel("Testers".into()));
    kim.wait(|e| *e == Event::Secured(testers.clone())).await;
    send_when_taken(&mut kim, &testers, "before you came").await;

    // Sam starts over on a new device, with new keys.
    let mut phone = Client::start(&hub.addr, "Sam", PASSWORD);
    phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await;
    phone.send(Command::StartOver);
    phone.confirm_key_review(false).await;
    phone.wait(|e| *e == Event::Linked).await;
    sam.wait(|e| matches!(e, Event::Closed(_))).await;
    kim.wait(|e| matches!(e, Event::KeysChanged { verified: true, .. }))
        .await;
    let handed = hub.bundles_to("Sam");
    let asked = hub.history_dues_to("Kim").len();
    phone.send(Command::AddChannel("testers".into()));
    phone.wait(|e| *e == Event::Secured(testers.clone())).await;
    hub_reaches("Kim asked to hand history", || {
        hub.history_dues_to("Kim").len() > asked
    })
    .await;
    // The floor comes after the due on Kim's connection: by then Kim's
    // device has taken the due, and sent whatever it was going to.
    kim.send(Command::TalkStart(echo()));
    kim.wait(|e| *e == talking(true, &echo())).await;
    kim.send(Command::TalkStop);
    kim.wait(|e| *e == talking(false, &echo())).await;
    assert_eq!(
        hub.bundles_to("Sam"),
        handed,
        "handed before the keys were accepted"
    );
    assert!(!turned_down_history(&hub, "Kim"));

    kim.send(Command::AcceptKeys("Sam".into()));
    bundles_reach(&hub, "Sam", handed + 1).await;
    phone
        .wait_up_to(
            Duration::from_secs(30),
            |e| matches!(e, Event::Say(t) if t.starts_with("Testers: you can read")),
        )
        .await;
}

/// A new device of either person in a contact conversation is handed
/// all of it the conversation keeps, here by the other person's device:
/// both of them read all of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_contacts_new_device_is_handed_the_conversation_by_the_other() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let to_sam = Target::Contact("Sam".into());
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "before your phone".into(),
        reply_to: None,
    });
    kim.wait(|e| matches!(e, Event::Item { item, .. } if item.own && item.seq > 0))
        .await;
    sam.wait(|e| matches!(e, Event::Item { item, .. } if !item.own))
        .await;

    // Sam's own device is never asked, so Kim's carries it.
    hub.keeps_history_dues_from("Sam");
    let mut phone = Client::start(&hub.addr, "Sam", PASSWORD);
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    sam.wait(|e| *e == Event::LinkRequested).await;
    sam.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    phone
        .wait_up_to(
            Duration::from_secs(60),
            |e| matches!(e, Event::Say(t) if t.starts_with("Kim: you can read")),
        )
        .await;
    phone.wait_say("1 new message").await;
    assert_eq!(
        texts_of(&mut phone, &Target::Contact("Kim".into())).await,
        ["before your phone"]
    );
}

/// Kim makes Testers and writes in it, or with `voice` only talks in it,
/// Rae joins and is handed it, and then Sam joins with the hub spoiling
/// what Sam's devices are sent of the history, for good with `always`.
/// Sam's hand-off gives keys that open none of it.
async fn sam_joins_with_spoiled_history(
    hub: &RogueHub,
    always: bool,
    voice: bool,
) -> (Client, Client, Client) {
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let testers = Target::Channel("Testers".into());
    kim.send(Command::CreateChannel("Testers".into()));
    kim.wait(|e| *e == Event::Secured(testers.clone())).await;
    if voice {
        leave_voice(&mut kim, &testers).await;
    } else {
        kim.send(Command::SendMessage {
            to: testers.clone(),
            text: "before you came".into(),
            reply_to: None,
        });
        kim.wait(|e| matches!(e, Event::Item { item, .. } if item.own && item.seq > 0))
            .await;
    }
    let mut rae = Client::logged_in(&hub.addr, "Rae").await;
    rae.send(Command::AddChannel("testers".into()));
    rae.wait_say("Testers: you can read").await;
    rae.wait_say(if voice {
        "1 missed voice message in Testers."
    } else {
        "1 new message in Testers."
    })
    .await;

    hub.spoils_history_to("Sam", always);
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    sam.send(Command::AddChannel("testers".into()));
    sam.wait_say("Testers: you can read").await;
    (kim, rae, sam)
}

/// Sam's device finds that the keys it was handed open none of the
/// stored messages of their epochs, says so to the server, and is handed
/// them again by another member's device; the keys of that one open
/// them.
#[tokio::test(flavor = "multi_thread")]
async fn a_hand_off_whose_keys_open_nothing_is_made_again_by_another() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let (_kim, _rae, mut sam) = sam_joins_with_spoiled_history(&hub, false, false).await;
    sam.wait_say("1 new message in Testers.").await;
    assert_eq!(hub.bad_bundles_from("Sam"), 1);
    assert!(hub.bundles_to("Sam") >= 2);
    assert_eq!(
        texts_of(&mut sam, &Target::Channel("Testers".into())).await,
        ["before you came"]
    );
}

/// When the second hand-off opens nothing either, the app says so, and
/// asks no more.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_hand_off_that_opens_nothing_is_said() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let (_kim, _rae, mut sam) = sam_joins_with_spoiled_history(&hub, true, false).await;
    sam.wait_say("Some history in Testers could not be opened.")
        .await;
    assert_eq!(hub.bad_bundles_from("Sam"), 1);
}

/// In a channel whose history is only voice, the keys Sam's device was
/// handed open none of the stored voice messages' talk notes: that is
/// found without playing them, and another member's device hands the
/// history again, whose keys open them.
#[tokio::test(flavor = "multi_thread")]
async fn a_hand_off_whose_voice_keys_open_nothing_is_made_again() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let (_kim, _rae, mut sam) = sam_joins_with_spoiled_history(&hub, false, true).await;
    sam.wait_say("1 missed voice message in Testers.").await;
    assert_eq!(hub.bad_bundles_from("Sam"), 1);
    assert!(hub.bundles_to("Sam") >= 2);
    assert_eq!(frames_played(&sam), 0, "{:?}", sam.played());
}

/// Links a new device of `account`, from `by`, one of its devices: the
/// new one is given back once linked.
async fn link_new_device(
    server: &str,
    account: &str,
    by: &mut Client,
    store: Option<&Path>,
) -> Client {
    let mut phone = Client::start_with(Login {
        server: server.into(),
        username: account.into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: store.map(Path::to_path_buf),
        keep_trying: false,
    });
    let Event::NeedsLink { code } = phone
        .wait_after_login(|e| matches!(e, Event::NeedsLink { .. }))
        .await
    else {
        unreachable!()
    };
    by.wait(|e| *e == Event::LinkRequested).await;
    by.send(Command::LinkDevice(code));
    phone.wait(|e| *e == Event::Linked).await;
    phone
}

/// A device new on the account's signed list is said on its other
/// devices, named, with when; one that was away says it when it is back,
/// from the list it saw last. A device says nothing of itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_of_ones_own_is_said_even_on_a_device_that_was_away() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut kim = Client::with_keys(&server, "Kim", &dir.path().join("kim.db")).await;
    let tablet_store = dir.path().join("tablet.db");
    let mut tablet = link_new_device(&server, "Kim", &mut kim, Some(&tablet_store)).await;
    let said = |e: &Event| matches!(e, Event::Say(t) if t.starts_with("A new device was linked to your account"));
    let Event::Say(words) = kim.wait(said).await else {
        unreachable!()
    };
    assert!(words.contains(", today at "), "{words}");
    assert!(
        words.ends_with("If this was not you, change your keys in Keys and devices."),
        "{words}"
    );
    close(&mut tablet).await;

    // A phone is linked while the tablet is away.
    let _phone = link_new_device(&server, "Kim", &mut kim, None).await;
    kim.wait(said).await;
    // Started again from its key store; the notice may come with the
    // login, so it is looked for from the first event.
    let mut tablet = Client::start_with(Login {
        server: server.addr.clone(),
        username: "Kim".into(),
        secret: Secret::Password(PASSWORD.into()),
        remember_as: None,
        key_store: Some(tablet_store),
        keep_trying: false,
    });
    let Event::Say(words) = tablet.wait(said).await else {
        unreachable!()
    };
    assert!(words.contains(", today at "), "{words}");
}

/// A verified contact's new device is noted in the conversation with
/// them, quietly: nothing is said of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_verified_contacts_new_device_is_noted_quietly() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    kim.send(Command::SetVerified("Sam".into(), true));
    kim.wait(|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam" && c.verified)))
        .await;

    let _phone = link_new_device(&server, "Sam", &mut sam, None).await;
    let to_sam = Target::Contact("Sam".into());
    kim.wait(|e| {
        assert!(
            !matches!(e, Event::Say(t) if t.contains("linked a new device")),
            "said: {e:?}"
        );
        matches!(e, Event::Item { conversation, item, live: false }
            if *conversation == to_sam
                && matches!(&item.kind, hermod_core::history::ItemKind::Text { text } if text == "Sam linked a new device."))
    })
    .await;
    assert_eq!(
        texts_of(&mut kim, &to_sam).await,
        ["Sam linked a new device."]
    );
}

/// An unverified contact's new device is not noted: what comes from it
/// is all there is.
#[tokio::test(flavor = "multi_thread")]
async fn an_unverified_contacts_new_device_is_not_noted() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    befriend(&mut kim, &mut sam).await;
    let mut phone = link_new_device(&server, "Sam", &mut sam, None).await;
    let to_kim = Target::Contact("Kim".into());
    phone.wait(|e| *e == Event::Secured(to_kim.clone())).await;
    phone.send(Command::SendMessage {
        to: to_kim,
        text: "from my phone".into(),
        reply_to: None,
    });
    let to_sam = Target::Contact("Sam".into());
    kim.wait(|e| matches!(e, Event::Item { item, .. } if !item.own))
        .await;
    // What Kim sends reaches the phone only once Kim has taken Sam's
    // list with it: any note of it would be kept by then.
    kim.send(Command::SendMessage {
        to: to_sam.clone(),
        text: "hello, phone".into(),
        reply_to: None,
    });
    phone
        .wait(|e| matches!(e, Event::Item { item, .. } if !item.own))
        .await;
    assert_eq!(
        texts_of(&mut kim, &to_sam).await,
        ["from my phone", "hello, phone"]
    );
}

/// A server that hands out a false key for Sam must log it: one it did not
/// log is not taken. Kim's device does not add Sam with it, and says why.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_the_server_did_not_log_is_not_taken() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    let _sam = Client::logged_in(&hub.addr, "Sam").await;
    // Sam's device reads its own log once a lookup of Sam checks out:
    // Sam's keys are published by then.
    hub_reaches("Sam's device read the key log", || {
        hub.log_reads("Sam") >= 1
    })
    .await;
    hub.hands_false_key_of("Sam");
    kim.send(Command::AddContact("Sam".into()));
    kim.wait_say("Could not check Sam's keys against example.org's key log. Trying again later.")
        .await;
    kim.wait_say("You cannot add sam@example.org").await;
    // Bo's keys, which the server logged, are taken.
    let _bo = Client::logged_in(&hub.addr, "Bo").await;
    hub_reaches("Bo's device read the key log", || hub.log_reads("Bo") >= 1).await;
    kim.send(Command::AddContact("Bo".into()));
    kim.wait(
        |e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Bo")),
    )
    .await;
}

/// Logs, in the stopped `server`'s database, a key and a device list for
/// `address` that none of its devices made, as a server that gives out a
/// false key for them has to: under their tag, after what is there.
async fn log_falsely(server: &Server, address: &str) {
    use hermod_proto::keylog::{Entry, Tagger};
    let path = server.config.parent().unwrap().join("hermod.db");
    let db = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
        .await
        .unwrap();
    let secret: Vec<u8> = sqlx::query_scalar("SELECT secret FROM key_log_vrf WHERE id = 1")
        .fetch_one(&db)
        .await
        .unwrap();
    let (tag, _) = Tagger::from_bytes(&secret).unwrap().tag(address);
    let next: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM key_log")
        .fetch_one(&db)
        .await
        .unwrap();
    let entries = [
        Entry::Identity {
            tag: tag.to_vec(),
            identity: vec![7; 32],
            at: 1,
        },
        Entry::Devices {
            tag: tag.to_vec(),
            version: 99,
            list: vec![8; 32],
            at: 1,
        },
    ];
    for (n, entry) in entries.iter().enumerate() {
        sqlx::query("INSERT INTO key_log (seq, entry) VALUES (?, ?)")
            .bind(next + n as i64)
            .bind(entry.to_bytes())
            .execute(&db)
            .await
            .unwrap();
    }
    db.close().await;
}

/// A server that gives out a false key for Kim has to log it under Kim's
/// tag, or nobody's device takes it. Kim's own device reads the log and
/// says what none of Kim's devices made: a key, and a device list. Its
/// own keys and lists, logged as it made them, are not said.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_logged_for_you_that_you_did_not_make_is_said() {
    let mut server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    hub_reaches("Kim's device read the key log", || {
        hub.log_reads("Kim") >= 1
    })
    .await;
    quit(kim).await;

    server.kill();
    log_falsely(&server, "kim@example.org").await;
    server.start_again().await;
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    kim.wait_all(&[
        &|e| matches!(e, Event::Say(s) if s.starts_with("Your server, example.org, lists a key for your account that none of your devices made.")),
        &|e| matches!(e, Event::Say(s) if s.starts_with("Your server, example.org, lists a device list for your account that none of your devices signed.")),
    ])
    .await;
}

/// A server that will not give its own account the entries up to a head
/// it signed may be hiding a false key: the account's device says so.
/// Here the server ([`RogueHub`]) gives Kim's device no entries, once a
/// new device list of Bo's has grown the log.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_withholds_its_key_log_is_said() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    hub_reaches("Kim's device read the key log", || {
        hub.log_reads("Kim") >= 1
    })
    .await;
    hub.withholds_log_from("Kim");
    // Bo's first device logs Bo's keys and list, which are published by
    // the time it reads the log; looking Bo up shows Kim's device the
    // grown log.
    let _bo = Client::logged_in(&hub.addr, "Bo").await;
    hub_reaches("Bo's device read the key log", || hub.log_reads("Bo") >= 1).await;
    kim.send(Command::AddContact("Bo".into()));
    kim.wait_say("Your server, example.org, would not show its whole key log. It may be hiding a false key for you.")
        .await;
}

/// A server that shows Kim one key log and Sam another is found out when
/// their epoch marks meet: each mark carries the heads of key logs its
/// device has. Here the server is restored from a backup between the two:
/// in one log Rae's first device publishes keys, and Kim's device sees
/// them; in the other Rae's next first device publishes others, and Sam's
/// sees them. The two logs are of one size with different roots. Kim's
/// device marks Lobby when Bo joins, with the first log's head, and the
/// server ([`RogueHub`]) hands that mark to Sam's device after the
/// restore, as a server that keeps the two apart would pass it on. Sam is
/// warned, and nothing more goes to the channel.
#[tokio::test(flavor = "multi_thread")]
async fn members_shown_different_key_logs_are_warned_and_send_nothing() {
    let mut server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let (kim_store, sam_store) = (dir.path().join("kim.db"), dir.path().join("sam.db"));
    let lobby = Target::Channel("Lobby".into());
    let secured = |e: &Event| *e == Event::Secured(Target::Channel("Lobby".into()));
    let mut kim = Client::with_keys(&hub.addr, "Kim", &kim_store).await;
    let mut sam = Client::with_keys(&hub.addr, "Sam", &sam_store).await;
    kim.send(Command::CreateChannel("Lobby".into()));
    kim.wait(secured).await;
    sam.send(Command::AddChannel("lobby".into()));
    sam.wait(secured).await;
    hub_reaches("both read the key log", || {
        hub.log_reads("Kim") >= 1 && hub.log_reads("Sam") >= 1
    })
    .await;
    quit(sam).await;
    quit(kim).await;
    server.kill();
    let before = server.database_copy();

    // One log: Rae's keys, as Kim's device sees them. Kim's device marks
    // Lobby with its head when Bo joins.
    server.start_again().await;
    let rae = Client::logged_in(&hub.addr, "Rae").await;
    hub_reaches("Rae's device read the key log", || {
        hub.log_reads("Rae") >= 1
    })
    .await;
    quit(rae).await;
    let reads = hub.log_reads("Kim");
    let mut kim = Client::with_keys(&hub.addr, "Kim", &kim_store).await;
    kim.wait(secured).await;
    hub_reaches("Kim's device read the key log", || {
        hub.log_reads("Kim") > reads
    })
    .await;
    let marks = hub.marks_by("Kim");
    let mut bo = Client::logged_in(&hub.addr, "Bo").await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(secured).await;
    hub_reaches("Kim's device marked Lobby", || hub.marks_by("Kim") > marks).await;
    quit(bo).await;
    quit(kim).await;

    // The other: the server forgets all that, and Rae's next device makes
    // other keys, as Sam's device sees them.
    server.kill();
    server.restore_database(&before);
    server.start_again().await;
    let reads = hub.log_reads("Rae");
    let rae = Client::logged_in(&hub.addr, "Rae").await;
    hub_reaches("Rae's device read the key log", || {
        hub.log_reads("Rae") > reads
    })
    .await;
    quit(rae).await;
    let reads = hub.log_reads("Sam");
    let mut sam = Client::with_keys(&hub.addr, "Sam", &sam_store).await;
    sam.wait(secured).await;
    hub_reaches("Sam's device read the key log", || {
        hub.log_reads("Sam") > reads
    })
    .await;

    hub.replay_last_mark("Kim", "Sam");
    sam.wait_say("example.org showed you and Kim different key logs. Someone may have been given a false key. Messages to Lobby are held until this is resolved.")
        .await;
    sam.send(Command::SendMessage {
        to: lobby.clone(),
        text: "hello".into(),
        reply_to: None,
    });
    sam.wait_say("Cannot send to Lobby: a server showed people there different key logs")
        .await;
}

/// A server restored from an older backup has a key log that went back.
/// Kim's device says so once, and carries on with the log as it is now:
/// it reads its own entries on from the newest head, says nothing of a
/// withheld log, and takes others' keys as the log has them.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_log_that_went_back_is_said_once_and_carried_on_with() {
    let mut server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("kim.db");
    let kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    hub_reaches("Kim's device read the key log", || {
        hub.log_reads("Kim") >= 1
    })
    .await;
    quit(kim).await;
    server.kill();
    let before = server.database_copy();

    // The log grows, and Kim's device reads it to its end.
    server.start_again().await;
    let rae = Client::logged_in(&hub.addr, "Rae").await;
    hub_reaches("Rae's device read the key log", || {
        hub.log_reads("Rae") >= 1
    })
    .await;
    quit(rae).await;
    let reads = hub.log_reads("Kim");
    let kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    hub_reaches("Kim's device read the key log", || {
        hub.log_reads("Kim") > reads
    })
    .await;
    quit(kim).await;

    // The server is restored from before that.
    server.kill();
    server.restore_database(&before);
    server.start_again().await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    hub_reaches("Sam's device read the key log", || {
        hub.log_reads("Sam") >= 1
    })
    .await;
    let mut kim = Client::with_keys(&hub.addr, "Kim", &store).await;
    kim.wait_say("example.org's key log changed its past. Its owners may have restored a backup, or it may be showing false keys. Keys you checked before are kept.")
        .await;
    // It carries on: Sam's keys are taken, and Sam is added.
    kim.send(Command::AddContact("Sam".into()));
    sam.wait(|e| matches!(e, Event::ContactRequests { waiting } if waiting.len() == 1))
        .await;
    kim.wait(
        |e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam")),
    )
    .await;
    // Once, and nothing of a withheld log.
    let said = kim.earlier();
    assert_eq!(
        said.iter()
            .filter(|s| s.contains("key log changed its past"))
            .count(),
        1,
        "{said:?}"
    );
    assert!(
        !said.iter().any(|s| s.contains("would not show")),
        "{said:?}"
    );
}

/// Two lookups of one account can be on their way at once, each sent
/// with the head of the key log the device kept. Each answer is checked
/// against the head of its own lookup: the second is not left with
/// nothing to check from. Here the hub holds Kim's answers until both
/// lookups of Sam have gone, and a lookup of an account there is none of
/// after them, whose answer comes last.
#[tokio::test(flavor = "multi_thread")]
async fn two_lookups_of_one_account_at_once_both_check_out() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    hub_reaches("Sam's device read the key log", || {
        hub.log_reads("Sam") >= 1
    })
    .await;
    let mut kim = Client::logged_in(&hub.addr, "Kim").await;
    // Kim's device keeps a head of the log once it read its own entries.
    hub_reaches("Kim's device read the key log", || {
        hub.log_reads("Kim") >= 1
    })
    .await;
    hub.holds_lookups_to("Kim");
    kim.send(Command::AddContact("Sam".into()));
    kim.send(Command::AddContact("Sam".into()));
    hub_reaches("both answers held", || hub.lookups_held() >= 2).await;
    kim.send(Command::AddContact("Nobody".into()));
    hub_reaches("the last answer held", || hub.lookups_held() >= 3).await;
    hub.lets_lookups_go();
    sam.wait(|e| matches!(e, Event::ContactRequests { waiting } if waiting.len() == 1))
        .await;
    // Completing the directory requests and saving the contact are
    // independent. Both answers must arrive.
    kim.wait_all(&[
        &|e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Sam")),
        &|e| matches!(e, Event::Say(s) if s.eq_ignore_ascii_case("There is no account called Nobody.")),
    ]).await;
    let said = kim.earlier();
    assert!(
        !said.iter().any(|s| s.contains("Could not check")),
        "{said:?}"
    );
}

/// A member's head of a key log of another size than the one Kim's
/// device keeps is asked about, and the answer judged from the head Kim's
/// device kept when it asked, though that grew meanwhile from lookups.
/// Here the hub holds Kim's lookups and the answer about the log while
/// Kim's device is shown a mark of Sam's with a newer head, then hands
/// them on in the order they came: the lookups grow Kim's head before the
/// answer comes. Before, that was taken for a split view.
///
/// Sam's device marks every room it is in, the conversation with Bo
/// too, in whatever order their groups change: what is handed on is
/// its last mark in Lobby, not its last mark.
#[tokio::test(flavor = "multi_thread")]
async fn a_head_that_grew_while_asking_is_not_a_split_view() {
    let server = start_server_for_public_creation().await;
    let hub = RogueHub::before(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let (kim_store, bo_store) = (dir.path().join("kim.db"), dir.path().join("bo.db"));
    let lobby = Target::Channel("Lobby".into());
    let secured = |e: &Event| *e == Event::Secured(Target::Channel("Lobby".into()));
    let mut kim = Client::with_keys(&hub.addr, "Kim", &kim_store).await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    kim.send(Command::CreateChannel("Lobby".into()));
    kim.wait(secured).await;
    sam.send(Command::AddChannel("lobby".into()));
    sam.wait(secured).await;
    hub_reaches("both read the key log", || {
        hub.log_reads("Kim") >= 1 && hub.log_reads("Sam") >= 1
    })
    .await;
    // Lobby is the only room Sam's device is in yet.
    hub_reaches("Sam's device marked Lobby", || hub.marks_by("Sam") >= 1).await;
    let rooms = hub.rooms_marked_by("Sam");
    let [lobby_room] = rooms.as_slice() else {
        panic!("Sam's device marked {rooms:?}");
    };
    quit(kim).await;

    // The log grows while Kim is away, and Sam's device sees it, and
    // marks Lobby with its head when Bo joins.
    let bo = Client::with_keys(&hub.addr, "Bo", &bo_store).await;
    hub_reaches("Bo's device read the key log", || hub.log_reads("Bo") >= 1).await;
    quit(bo).await;
    sam.send(Command::AddContact("Bo".into()));
    sam.wait(
        |e| matches!(e, Event::Lists { contacts, .. } if contacts.iter().any(|c| c.name == "Bo")),
    )
    .await;
    let marks = hub.marks_in("Sam", lobby_room);
    let mut bo = Client::with_keys(&hub.addr, "Bo", &bo_store).await;
    bo.send(Command::AddChannel("lobby".into()));
    bo.wait(secured).await;
    hub_reaches("Sam's device marked Lobby again", || {
        hub.marks_in("Sam", lobby_room) > marks
    })
    .await;

    // Proposer discovery now authenticates the newer head on
    // reconnect. Use Sam's first signed mark for the older head.
    let mut kim = Client::with_keys(&hub.addr, "Kim", &kim_store).await;
    kim.wait(secured).await;
    // A new entry is available on the server but the directory reply
    // carrying it has not reached Kim. Deliver that reply before the
    // consistency answer, in the order the server received the queries.
    let _rae = Client::logged_in(&hub.addr, "Rae").await;
    hub_reaches("Rae read the new log", || hub.log_reads("Rae") >= 1).await;
    hub.holds_lookups_to("Kim");
    hub.holds_log_answers_to("Kim");
    kim.send(Command::AddContact("Rae".into()));
    hub_reaches("Kim asked for Rae's entry", || hub.lookups_held() >= 1).await;
    hub_reaches("the answer about the log held", || {
        hub.replay_first_mark_in("Sam", "Kim", lobby_room);
        hub.log_answers_held() >= 1
    })
    .await;
    let held = hub.lookups_held();
    kim.send(Command::AddContact("Nobody".into()));
    hub_reaches("the last answer held", || hub.lookups_held() > held).await;
    hub.lets_lookups_go();
    kim.wait_say("There is no account called Nobody.").await;
    send_when_taken(&mut kim, &lobby, "still here").await;
    let said = kim.earlier();
    assert!(
        !said.iter().any(|s| s.contains("different key logs")),
        "{said:?}"
    );
}

async fn offered_for(client: &mut Client, name: &str) -> usize {
    let Event::OwnershipOffered { number, .. } = client
        .wait(|e| matches!(e,Event::OwnershipOffered{channel,..} if channel==name))
        .await
    else {
        unreachable!()
    };
    number
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_successor_needs_an_admitted_device_and_must_accept() {
    use engine::Ownership;
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    let choose = |what| Command::Ownership {
        channel: "Den".into(),
        what,
    };
    let offer = || choose(Ownership::Successor("Sam".into()));
    for command in [
        offer(),
        Command::HandOver {
            channel: "Den".into(),
            to: "Sam".into(),
        },
    ] {
        kim.send(command);
        kim.wait_say("Could not verify that choice for Den.").await;
    }
    join_with_link(&mut kim, &mut sam, "Den").await;
    // A presence note can precede the local directory check.
    // The join announcement follows release of the admission gate.
    kim.wait_say("Sam joined Den.").await;
    kim.wait_lists(|channels, _| channels.iter().any(|c| c.name == "Den" && c.online >= 1))
        .await;
    hears(&mut kim, &den, "sam@example.org", true).await;
    kim.send(offer());
    kim.wait_say("Waiting for acceptance. Ownership has not changed.")
        .await;
    let number = offered_for(&mut sam, "Den").await;
    sam.send(choose(Ownership::Accept(number)));
    sam.wait_say("You accepted the successor role. Ownership has not changed.")
        .await;
    sam.send(Command::Remove(den.clone()));
    sam.wait_lists(|channels, _| !channels.iter().any(|c| c.name == "Den"))
        .await;
    kim.wait_say("Your successor for Den is no longer eligible. Choose a new successor.")
        .await;
    hears(&mut kim, &den, "sam@example.org", false).await;
    join_with_link(&mut kim, &mut sam, "Den").await;
    // A presence note can precede the local directory check.
    // The join announcement follows release of the admission gate.
    kim.wait_say("Sam joined Den.").await;
    kim.wait_lists(|channels, _| channels.iter().any(|c| c.name == "Den" && c.online >= 1))
        .await;
    hears(&mut kim, &den, "sam@example.org", true).await;
    kim.send(offer());
    kim.wait_say("Waiting for acceptance. Ownership has not changed.")
        .await;
    let fresh = offered_for(&mut sam, "Den").await;
    assert_ne!(fresh, number);
    sam.send(choose(Ownership::Accept(fresh)));
    sam.wait_say("You accepted the successor role. Ownership has not changed.")
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handover_lapses_when_the_candidate_leaves_before_accepting() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    join_with_link(&mut kim, &mut sam, "Den").await;
    // A presence note can precede the local directory check.
    // The join announcement follows release of the admission gate.
    kim.wait_say("Sam joined Den.").await;
    kim.wait_lists(|channels, _| channels.iter().any(|c| c.name == "Den" && c.online >= 1))
        .await;
    kim.send(Command::HandOver {
        channel: "Den".into(),
        to: "Sam".into(),
    });
    kim.wait_say("Waiting for acceptance. Ownership has not changed.")
        .await;
    let number = offered_for(&mut sam, "Den").await;
    sam.send(Command::Remove(den.clone()));
    sam.wait_lists(|channels, _| !channels.iter().any(|c| c.name == "Den"))
        .await;
    kim.wait_say("The handover for Den lapsed. Make a new offer to hand it over.")
        .await;
    sam.send(Command::Ownership {
        channel: "Den".into(),
        what: engine::Ownership::Accept(number),
    });
    sam.wait_say("Could not verify that choice for Den.").await;
    kim.send(Command::ChannelStaff("Den".into()));
    kim.wait(|e|matches!(e,Event::ChannelStaff{staff,..} if staff.len()==1 &&
        staff[0].address=="kim@example.org" && staff[0].level==hermod_proto::moderation::Level::Owner)).await;
}

/// The only Owner of a channel others are in is told to hand it over or
/// delete it, and leaving alone leaves nothing. Handing it over makes
/// the member its Owner in her place, in one change of its staff, and
/// then she leaves.
#[tokio::test(flavor = "multi_thread")]
async fn the_only_owner_hands_a_channel_over_before_leaving() {
    use engine::LeaveKind;
    use hermod_proto::moderation::Level;
    let server = start_server().await;
    server.run(&["user", "make-admin", "Kim"], "");
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    share_channel(&mut kim, &mut sam, "General").await;
    let general = Target::Channel("General".into());
    let leaving = |client: &mut Client| client.send(Command::Leaving("General".into()));
    async fn told(client: &mut Client) -> engine::LeaveInfo {
        let Event::Leaving(info) = client.wait(|e| matches!(e, Event::Leaving(_))).await else {
            unreachable!()
        };
        info
    }

    // Sam is no Owner: he would only leave.
    leaving(&mut sam);
    assert_eq!(told(&mut sam).await.kind, LeaveKind::Leave);
    // Kim is the only one, and Sam is in it.
    leaving(&mut kim);
    let info = told(&mut kim).await;
    assert_eq!(info.kind, LeaveKind::HandOver);
    assert_eq!(info.members.len(), 1);
    assert_eq!(info.members[0].address, "sam@example.org");
    assert!(
        info.question
            .starts_with("You are the only Owner of General.")
    );
    // Leaving all the same says so again, and she stays.
    kim.send(Command::Remove(general.clone()));
    assert_eq!(told(&mut kim).await.kind, LeaveKind::HandOver);
    kim.wait_lists(|channels, _| channels.iter().any(|c| c.name == "General"))
        .await;

    kim.send(Command::HandOver {
        channel: "General".into(),
        to: "Sam".into(),
    });
    kim.wait_say("Waiting for acceptance. Ownership has not changed.")
        .await;
    let number = offered_for(&mut sam, "General").await;
    // Until the incoming Owner countersigns, Kim cannot leave.
    leaving(&mut kim);
    assert_eq!(told(&mut kim).await.kind, LeaveKind::HandOver);
    sam.send(Command::Ownership {
        channel: "General".into(),
        what: engine::Ownership::Accept(number),
    });
    sam.wait_say("You are now an Owner of General").await;
    kim.wait_say("You no longer have a role in General").await;
    sam.send(Command::ChannelStaff("General".into()));
    sam.wait(|e| {
        matches!(e, Event::ChannelStaff { staff, .. }
            if staff.len() == 1 && staff[0].level == Level::Owner && staff[0].address=="sam@example.org")
    }).await;
    kim.send(Command::Remove(general.clone()));
    kim.wait_say("Left General.").await;
    kim.wait_lists(|channels, _| !channels.iter().any(|c| c.name == "General"))
        .await;
    // Kim has queued her signed departure. Sam must first merge the
    // removal. A count requested against the old epoch goes stale.
    sam.wait_say("Kim left General.").await;
    leaving(&mut sam);
    let info = told(&mut sam).await;
    assert_eq!(info.kind, LeaveKind::LastOwner);
    let (_, command) = hermod_core::commands::leaving(&info);
    assert_eq!(command, Some(Command::SetConnected(general.clone(), false)));
    // Even a direct Remove cannot turn the only device into a target.
    sam.send(Command::Remove(general.clone()));
    sam.wait_say("Disconnected General. You stay a member.")
        .await;
    sam.wait_lists(|cs, _| cs.iter().any(|c| c.name == "General" && c.disconnected))
        .await;
    sam.send(Command::SetConnected(general.clone(), true));
    sam.wait(|e| *e == Event::Secured(general.clone())).await;
    // Wait for a confirmed write on the resumed membership, not just
    // the local checkpoint being readable before the host responds.
    sam.send(Command::SendMessage {
        to: general.clone(),
        text: "Still here".into(),
        reply_to: None,
    });
    sam.wait(|e| {
        matches!(e, Event::Item { item, .. } if item.own && item.seq > 0)
            && text_of(e).as_deref() == Some("Still here")
    })
    .await;
    leaving(&mut sam);
    assert_eq!(told(&mut sam).await.kind, LeaveKind::LastOwner);
}

/// The last member of a private channel deletes it by leaving: its
/// server keeps nothing of it, and its slot is free.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_member_of_an_invite_only_channel_deletes_it_by_leaving() {
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    kim.send(Command::Leaving("Den".into()));
    let Event::Leaving(info) = kim.wait(|e| matches!(e, Event::Leaving(_))).await else {
        unreachable!()
    };
    assert_eq!(info.kind, engine::LeaveKind::LastPrivate);
    assert_eq!(
        info.question,
        "You are the last member of Den. Leaving deletes it for good. Leave and delete Den?"
    );
    kim.send(Command::Remove(den));
    kim.wait_say("Den was deleted.").await;
    kim.wait_lists(|channels, _| !channels.iter().any(|c| c.name == "Den"))
        .await;
    kim.send(Command::ChannelLimits);
    kim.wait(
        |e| matches!(e, Event::ChannelLimits { private, asked: true, .. } if private.used == 0),
    )
    .await;
}

/// An Admin who deletes the local channel they made sees it leave their
/// list, and can make one of that name again.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_local_channel_leaves_the_list_and_its_name_is_free() {
    let server = start_server().await;
    let mut root = Client::logged_in(&server, "Rae").await;
    let lobby = Target::Channel("Lobby".into());
    root.send(Command::CreateChannel("Lobby".into()));
    root.wait(|e| *e == Event::Secured(lobby.clone())).await;
    root.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Close,
    });
    root.wait_say("Lobby was deleted.").await;
    root.wait_lists(|channels, _| channels.iter().all(|c| c.name != "Lobby"))
        .await;
    root.send(Command::CreateChannel("Lobby".into()));
    root.wait(|e| *e == Event::Secured(lobby.clone())).await;
}

/// Another device may already have saved a verified new head in the
/// account vault by the time this device settles its old local state.
#[tokio::test(flavor = "multi_thread")]
async fn a_returning_device_preserves_the_recreated_lobby_on_its_other_device() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("phone.db");
    let mut root = Client::logged_in(&server, "Rae").await;
    let mut sam = Client::logged_in(&server, "Sam").await;
    share_channel(&mut root, &mut sam, "Lobby").await;
    let mut phone = link_new_device(&server, "Sam", &mut sam, Some(&store)).await;
    secure_lobby(&mut phone, "Lobby").await;
    close(&mut phone).await;
    delete_lobby(&mut root).await;
    sam.wait_lists(|channels, _| channels.is_empty()).await;
    root.send(Command::CreateChannel("Lobby".into()));
    secure_lobby(&mut root, "Lobby").await;
    sam.send(Command::AddChannel("Lobby".into()));
    secure_lobby(&mut sam, "Lobby").await;
    root.wait_online("Lobby", 1).await;
    close(&mut sam).await;

    let mut phone = Client::with_keys(&server, "Sam", &store).await;
    secure_lobby(&mut phone, "Lobby").await;
    write_in_recreated_lobby(&root, &mut phone).await;
    let mut laptop = link_new_device(&server, "Sam", &mut phone, None).await;
    secure_lobby(&mut laptop, "Lobby").await;
}

/// A device downloading a snapshot has no leaf yet. It won't receive
/// the announcement that invalidated its in-flight admissions request.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_joiner_refreshes_a_snapshot_superseded_by_another_join() {
    let server = start_server().await;
    let hub = RogueHub::before(&server).await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    let mut sam = Client::logged_in(&hub.addr, "Sam").await;
    let mut bo = Client::logged_in(&server, "Bo").await;
    kim.send(Command::CreatePrivateChannel("Den".into()));
    let den = Target::Channel("Den".into());
    kim.wait(|e| *e == Event::Secured(den.clone())).await;
    let (listen, _) = invite_link(
        &mut kim,
        "Den",
        engine::LinkTerms {
            listener: true,
            ..Default::default()
        },
    )
    .await;
    let (plain, _) = invite_link(&mut kim, "Den", engine::LinkTerms::default()).await;
    hub.holds_snapshot_to("Sam");
    sam.send(Command::JoinLink(listen));
    hub_reaches("Sam's first snapshot", || hub.commits_held() == 1).await;
    bo.send(Command::JoinLink(plain));
    bo.wait(|e| *e == Event::Secured(den.clone())).await;
    hub.lets_commits_go();
    sam.wait(|e| *e == Event::Secured(den.clone())).await;
    kim.wait_online("Den", 2).await;
    sam.send(Command::TalkStart(den));
    sam.wait_say("You are a Listener in Den").await;
}

async fn delete_lobby(root: &mut Client) {
    root.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Close,
    });
    root.wait_say("Lobby was deleted.").await;
    root.wait_lists(|channels, _| channels.iter().all(|c| c.name != "Lobby"))
        .await;
}

async fn secure_lobby(client: &mut Client, name: &str) {
    client
        .wait(|e| {
            assert!(
                !matches!(e, Event::EraseCopy { .. }),
                "asked about a different creation"
            );
            *e == Event::Secured(Target::Channel(name.into()))
        })
        .await;
}

async fn write_in_recreated_lobby(sender: &Client, receiver: &mut Client) {
    sender.send(Command::SendMessage {
        to: Target::Channel("Lobby".into()),
        text: "after re-creation".into(),
        reply_to: None,
    });
    receiver.wait(|e| matches!(e, Event::Item {item,..} if !item.own &&
        matches!(&item.kind, hermod_core::history::ItemKind::Text {text} if text=="after re-creation"))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recreated_public_channel_can_be_joined_from_the_other_server_again() {
    let host = "example.org.hermod.test";
    let servers = start_federated(&[host, "example.net.hermod.test"], |_| String::new()).await;
    let mut root = Client::logged_in(&servers[0], "Rae").await;
    let mut sam = Client::logged_in(&servers[1], "Sam").await;
    let remote = hermod_proto::channel_address("Lobby", host);
    for pass in 0..2 {
        root.send(Command::CreateChannel("#Lobby".into()));
        secure_lobby(&mut root, "Lobby").await;
        sam.send(Command::AddChannel(remote.clone()));
        secure_lobby(&mut sam, &remote).await;
        root.wait_online("Lobby", 1).await;
        sam.wait_online(&remote, 1).await;
        if pass == 0 {
            delete_lobby(&mut root).await;
            sam.wait_lists(|channels, _| channels.is_empty()).await;
        }
    }
    write_in_recreated_lobby(&root, &mut sam).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offline_member_settles_the_old_lobby_then_joins_the_recreated_one() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let mut root = Client::logged_in(&server, "Rae").await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    share_channel(&mut root, &mut sam, "Lobby").await;
    close(&mut sam).await;
    delete_lobby(&mut root).await;
    root.send(Command::CreateChannel("Lobby".into()));
    secure_lobby(&mut root, "Lobby").await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait_say("Lobby was deleted.").await;
    sam.wait_lists(|channels, _| channels.is_empty()).await;
    sam.send(Command::AddChannel("Lobby".into()));
    secure_lobby(&mut sam, "Lobby").await;
    root.wait_online("Lobby", 1).await;
    sam.wait_online("Lobby", 1).await;
    write_in_recreated_lobby(&root, &mut sam).await;
}

/// Stop before Sam has installed any group. The list entry is real,
/// saved in the vault, but checking the name is all this device can do.
async fn listed_without_group(server: &Server, store: &Path) {
    let hub = RogueHub::before(server).await;
    hub.keeps_trees_from("Sam");
    let mut sam = Client::with_keys(&hub.addr, "Sam", store).await;
    sam.send(Command::AddChannel("Lobby".into()));
    sam.wait_say("Could not set up encryption for Lobby: waiting for a verified update.")
        .await;
    close(&mut sam).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_empty_copy_recovers_the_recreated_lobby_on_start() -> anyhow::Result<()> {
    use hermod_proto::{
        binding::{Channel, Id},
        federation::{ServerKey, key_id},
        record::Signed,
        retirement::{Answer, End},
    };
    let server = start_server().await;
    let dir = tempfile::tempdir()?;
    let store = dir.path().join("sam.db");
    let mut root = Client::logged_in(&server, "Rae").await;
    root.send(Command::CreateChannel("Lobby".into()));
    secure_lobby(&mut root, "Lobby").await;
    listed_without_group(&server, &store).await;
    delete_lobby(&mut root).await;
    root.send(Command::CreateChannel("Lobby".into()));
    secure_lobby(&mut root, "Lobby").await;

    // Reproduce the old client's unbound check and closed record through
    // the real encrypted store. No old keys, content or saved group.
    let secret = hermod_core::links::store_key(&store).unwrap();
    let mut device = hermod_e2ee::Device::open_with_key(Some(&store), Some(&secret)).await?;
    let key = RoomKey::for_channel("Lobby", "example.org", hermod_proto::Reach::Local);
    let (pending, query) = device.check_retirement("example.org", &key)?;
    assert!(query.check.creation.is_none());
    let signer = ed25519_dalek::SigningKey::from_bytes(&[31; 32]);
    let public = signer.verifying_key().to_bytes().to_vec();
    let trusted = [ServerKey {
        id: key_id(&public),
        key: public,
        generation: 1,
        since: 0,
        expires: 200,
    }];
    let reply = Signed::sign(
        &Answer {
            check: query.check,
            ended: Some(End {
                channel: Channel {
                    host: "example.org".into(),
                    creation: Id::fresh(),
                    origin_hash: hermod_proto::moderation::first_link(&key.id()),
                },
                generation: 1,
                group: None,
            }),
        },
        &signer,
    )
    .unwrap();
    assert!(matches!(
        device.settle_retirement(pending, &reply, &trusted, 100)?,
        Some(hermod_e2ee::retirement::Action::Ask(_))
    ));
    device.close().await?;

    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    secure_lobby(&mut sam, "Lobby").await;
    root.wait_online("Lobby", 1).await;
    write_in_recreated_lobby(&root, &mut sam).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retired_lobby_without_a_group_can_be_dropped_from_the_list() {
    let server = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("sam.db");
    let mut root = Client::logged_in(&server, "Rae").await;
    root.send(Command::CreateChannel("Lobby".into()));
    secure_lobby(&mut root, "Lobby").await;
    listed_without_group(&server, &store).await;
    delete_lobby(&mut root).await;
    let mut sam = Client::with_keys(&server, "Sam", &store).await;
    sam.wait_lists(|channels, _| channels.iter().any(|c| c.name == "Lobby"))
        .await;
    sam.send(Command::Moderate {
        channel: "Lobby".into(),
        what: Moderate::Close,
    });
    let Event::EraseCopy { number, question } =
        sam.wait(|e| matches!(e, Event::EraseCopy { .. })).await
    else {
        unreachable!()
    };
    assert!(question.contains("from your list"));
    sam.send(Command::EraseCopy(number));
    sam.wait_lists(|channels, _| channels.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_can_read_security_but_only_an_owner_can_change_email_policy() {
    use hermod_proto::email::{Change, Event as Mail, Request};
    let server = start_server().await;
    let mut kim = Client::logged_in(&server, "Kim").await;
    kim.send(Command::Email(Request::Status));
    kim.wait(|e|matches!(e,Event::Email(Mail::Status{status}) if status.verified_at.is_none() && status.pending.is_empty())).await;
    kim.send(Command::Email(Request::Set {
        change: Change {
            wait_seconds: Some(0),
            ..Default::default()
        },
    }));
    kim.wait(|e| matches!(e, Event::Email(Mail::Problem { .. })))
        .await;
    let mut login = signup_login(&server, "Sam", None);
    login.secret = Secret::Reset;
    let mut sam = Client::start_with(login);
    sam.wait(|e| matches!(e,Event::Closed(reason) if reason.contains("off on this server")))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rules_tick_covers_only_the_version_the_app_displayed() {
    use hermod_core::engine::email::EmailPrompt;
    use hermod_proto::email::{Change, Event as Mail, Request};
    let server = start_server().await;
    let mut owner = Client::logged_in(&server, "Rae").await;
    let set = |text: &str| {
        Command::Email(Request::Set {
            change: Change {
                rules: Some(text.to_owned()),
                ..Default::default()
            },
        })
    };
    owner.send(set("Be kind."));
    owner
        .wait(|e| matches!(e, Event::Email(Mail::Policy { policy }) if policy.rules == "Be kind."))
        .await;
    // The rules can change while a person is still reading them.
    let mut sam = Client::start_with(signup_login(&server, "Sam", None));
    sam.wait(|e| matches!(e, Event::EmailPrompt(EmailPrompt::Rules(rules)) if rules == "Be kind."))
        .await;
    owner.send(set("Give others a turn."));
    owner.wait(|e| matches!(e, Event::Email(Mail::Policy { policy }) if policy.rules == "Give others a turn.")).await;
    sam.send(Command::EmailAnswer("agree".into()));
    sam.wait(|e| matches!(e, Event::Closed(reason) if reason.contains("current server rules")))
        .await;

    let mut kim = Client::start(&server, "Kim", PASSWORD);
    kim.wait(
        |e| matches!(e, Event::Email(Mail::Rules { rules, .. }) if rules == "Give others a turn."),
    )
    .await;
}
