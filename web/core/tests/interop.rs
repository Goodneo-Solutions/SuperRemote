//! The browser's controller against the application's own code (hbb_common, libsodium).

use hbb_common::{
    bytes::BytesMut,
    pq_kx,
    protobuf::Message as _,
    rendezvous_proto as app,
    sodiumoxide::crypto::{box_, secretbox, sign},
    tcp::{Encrypt, KxTranscript, KX_VERSION_LATEST},
};
use protobuf::Message as _;
use superremote_web_core::{
    protos::{message as web_msg, rendezvous as web},
    Action, Codec, Config, Controller, Decoding, Display, Kind, Network, Voice, WindowInfo,
};

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn frame(action: &Action) -> Vec<u8> {
    match action {
        Action::Rendezvous(f) | Action::Relay(f) => f.clone(),
        other => panic!("not a frame: {other:?}"),
    }
}

/// The server's side of one exchange, as hbbs and hbbr run it.
fn server_exchange(
    sk: &sign::SecretKey,
    feed: impl FnOnce(&[u8]) -> Vec<Action>,
) -> (hbb_common::rendezvous_kx::Keys, Vec<Action>) {
    let (offer_msg, offer) = hbb_common::rendezvous_kx::offer(sk);
    let mut out = app::RendezvousMessage::new();
    out.set_key_exchange(offer_msg);
    let actions = feed(&out.write_to_bytes().unwrap());
    let answer = app::RendezvousMessage::parse_from_bytes(&frame(&actions[0])).unwrap();
    let Some(app::rendezvous_message::Union::KeyExchange(answer)) = answer.union else {
        panic!("no answer to the key exchange");
    };
    assert!(
        !answer.pq_ciphertext.is_empty(),
        "the answer carries the post-quantum part"
    );
    let keys = offer.accept(&answer, true).unwrap();
    assert!(keys.post_quantum);
    (keys, actions)
}

fn open(keys: &mut Encrypt, sealed: &[u8]) -> Vec<u8> {
    let mut bytes = BytesMut::from(sealed);
    keys.dec(&mut bytes).unwrap();
    bytes.to_vec()
}

/// Everything up to the login: the two servers and the device's key, as the application's code
/// does them. Answers with the controller, the device's keys and the login it was sent.
fn up_to_the_login(kind: Kind, decoding: Decoding) -> (Controller, Encrypt, web_msg::LoginRequest) {
    up_to_the_login_with(kind, decoding, "srg1.test", "")
}

/// As [`up_to_the_login`], with what the page holds for the server and the device's password.
fn up_to_the_login_with(
    kind: Kind,
    decoding: Decoding,
    shown: &str,
    password: &str,
) -> (Controller, Encrypt, web_msg::LoginRequest) {
    up_to_the_login_of_window(kind, decoding, shown, password, 0)
}

/// As [`up_to_the_login_with`], for a session of the device's window `window` (0: the desktop).
fn up_to_the_login_of_window(
    kind: Kind,
    decoding: Decoding,
    shown: &str,
    password: &str,
    window: u64,
) -> (Controller, Encrypt, web_msg::LoginRequest) {
    let (server_pk, server_sk) = sign::gen_keypair();
    let (device_pk, device_sk) = sign::gen_keypair();
    let id = "123456789".to_owned();
    let mut controller = Controller::new(Config {
        server_key: b64(&server_pk.0),
        device_id: id.clone(),
        grant: shown.to_owned(),
        password: password.to_owned(),
        my_name: "Tester".to_owned(),
        kind,
        decoding,
        ..Default::default()
    })
    .unwrap();
    controller.set_window(window);

    // The rendezvous server: exchange, then the request for the device under its keys.
    let (mut keys, actions) = server_exchange(&server_sk, |f| controller.rendezvous_in(f));
    let request =
        app::RendezvousMessage::parse_from_bytes(&open(&mut keys.recv, &frame(&actions[1])))
            .unwrap();
    let Some(app::rendezvous_message::Union::PunchHoleRequest(ph)) = request.union else {
        panic!("no request for the device");
    };
    assert_eq!(ph.id, id);
    assert_eq!(ph.provider_grant, shown);
    assert_eq!(ph.licence_key, b64(&server_pk.0));
    assert_eq!(ph.nat_type.enum_value(), Ok(app::NatType::SYMMETRIC));
    let conn_type = match kind {
        Kind::Terminal => app::ConnType::TERMINAL,
        Kind::Desktop => app::ConnType::DEFAULT_CONN,
    };
    assert_eq!(ph.conn_type.enum_value(), Ok(conn_type));

    // A heartbeat is not sealed and says nothing.
    assert!(controller.rendezvous_in(&[]).is_empty());

    // The device's answer through the server: the relay session and the vouched-for key.
    let vouched = sign::sign(
        &app::IdPk {
            id: id.clone(),
            pk: device_pk.0.to_vec().into(),
            ..Default::default()
        }
        .write_to_bytes()
        .unwrap(),
        &server_sk,
    );
    let mut rr = app::RelayResponse {
        uuid: "0b0f6a52-6f0b-4f43-9a55-6a2b8f3f8a11".to_owned(),
        relay_server: "relay.example.test:21117".to_owned(),
        ..Default::default()
    };
    rr.set_pk(vouched.into());
    let mut out = app::RendezvousMessage::new();
    out.set_relay_response(rr);
    let actions = controller.rendezvous_in(&keys.send.enc(&out.write_to_bytes().unwrap()));
    assert_eq!(actions[0], Action::CloseRendezvous);
    assert_eq!(
        actions[1],
        Action::OpenRelay("relay.example.test:21117".to_owned())
    );

    // The relay: exchange, then the pairing request under its keys.
    let (mut relay_keys, actions) = server_exchange(&server_sk, |f| controller.relay_in(f));
    let pairing =
        app::RendezvousMessage::parse_from_bytes(&open(&mut relay_keys.recv, &frame(&actions[1])))
            .unwrap();
    let Some(app::rendezvous_message::Union::RequestRelay(rf)) = pairing.union else {
        panic!("no pairing request");
    };
    assert_eq!(rf.uuid, "0b0f6a52-6f0b-4f43-9a55-6a2b8f3f8a11");
    assert_eq!(rf.licence_key, b64(&server_pk.0));

    // The device: its ephemeral key and ML-KEM-768 key, signed with its own key.
    let (box_pk, box_sk) = box_::gen_keypair();
    let responder = pq_kx::Responder::new();
    let signed_id = sign::sign(
        &app::IdPk {
            id: id.clone(),
            pk: box_pk.0.to_vec().into(),
            kx_version: KX_VERSION_LATEST,
            pq_kem_pk: responder.encapsulation_key().to_vec().into(),
            ..Default::default()
        }
        .write_to_bytes()
        .unwrap(),
        &device_sk,
    );
    let mut hello = web_msg::Message::new();
    hello.set_signed_id(web_msg::SignedId {
        id: signed_id,
        ..Default::default()
    });
    let actions = controller.relay_in(&hello.write_to_bytes().unwrap());
    let reply = web_msg::Message::parse_from_bytes(&frame(&actions[0])).unwrap();
    let pk = reply.public_key();
    assert_eq!(pk.kx_version, KX_VERSION_LATEST);
    let classic = Encrypt::decode(&pk.symmetric_value, &pk.asymmetric_value, &box_sk).unwrap();
    let key = responder.session_key(&classic, &pk.pq_ciphertext).unwrap();
    let mut device = Encrypt::new_split(
        key,
        false,
        &KxTranscript {
            initiator_pk: &pk.asymmetric_value,
            responder_pk: &box_pk.0,
            advertised: KX_VERSION_LATEST,
            picked: pk.kx_version,
        },
    )
    .unwrap();

    // The device's challenge, the controller's login with the grant and no password.
    let mut challenge = web_msg::Message::new();
    challenge.set_hash(web_msg::Hash {
        salt: "s".into(),
        challenge: "c".into(),
        ..Default::default()
    });
    let actions = controller.relay_in(&device.enc(&challenge.write_to_bytes().unwrap()));
    let login =
        web_msg::Message::parse_from_bytes(&open(&mut device, &frame(&actions[0]))).unwrap();
    let lr = login.login_request().clone();
    assert_eq!(lr.username, id);
    if shown.starts_with("srg1.") {
        assert_eq!(lr.provider_grant, shown);
        assert!(lr.password.is_empty());
    } else {
        // A ticket is the server's to read: the device is shown none of it.
        assert!(lr.provider_grant.is_empty());
    }
    (controller, device, lr)
}

fn admit(controller: &mut Controller, device: &mut Encrypt, pi: web_msg::PeerInfo) -> Vec<Action> {
    let mut admitted = web_msg::Message::new();
    let mut lresp = web_msg::LoginResponse::new();
    lresp.set_peer_info(pi);
    admitted.set_login_response(lresp);
    controller.relay_in(&device.enc(&admitted.write_to_bytes().unwrap()))
}

fn sent(device: &mut Encrypt, actions: &[Action]) -> web_msg::Message {
    assert_eq!(actions.len(), 1);
    web_msg::Message::parse_from_bytes(&open(device, &frame(&actions[0]))).unwrap()
}

#[test]
fn a_whole_session_against_the_application_s_code() {
    let (mut controller, mut device, lr) = up_to_the_login(Kind::Terminal, Decoding::default());
    assert!(lr.has_terminal());

    // Nothing of the terminal is sent before the device admits the controller.
    assert!(controller.open_terminal(1, 24, 80).is_empty());

    let actions = admit(
        &mut controller,
        &mut device,
        web_msg::PeerInfo {
            hostname: "host".into(),
            username: "user".into(),
            platform: "Linux".into(),
            ..Default::default()
        },
    );
    // A terminal session has nothing of a desktop: no displays, and no pointer is sent.
    assert_eq!(actions.len(), 1);
    assert!(controller.mouse(0, 1, 1, 0).is_empty());
    assert_eq!(
        actions[0],
        Action::Connected {
            hostname: "host".into(),
            username: "user".into(),
            platform: "Linux".into(),
            post_quantum: true,
            pq_authenticated: false,
            window_sessions: false
        }
    );

    let actions = controller.open_terminal(1, 24, 80);
    let open_msg =
        web_msg::Message::parse_from_bytes(&open(&mut device, &frame(&actions[0]))).unwrap();
    assert_eq!(open_msg.terminal_action().open().cols, 80);

    // Output, as it is and compressed the way the application compresses it.
    for compressed in [false, true] {
        let text = b"hello from the device\r\n".repeat(20);
        let data = if compressed {
            hbb_common::compress::compress(&text)
        } else {
            text.clone()
        };
        let mut out = web_msg::Message::new();
        let mut tr = web_msg::TerminalResponse::new();
        tr.set_data(web_msg::TerminalData {
            terminal_id: 1,
            data,
            compressed,
            ..Default::default()
        });
        out.set_terminal_response(tr);
        let actions = controller.relay_in(&device.enc(&out.write_to_bytes().unwrap()));
        assert_eq!(actions[0], Action::TerminalOutput { id: 1, data: text });
    }

    let actions = controller.terminal_input(1, b"ls\n");
    let typed =
        web_msg::Message::parse_from_bytes(&open(&mut device, &frame(&actions[0]))).unwrap();
    assert_eq!(typed.terminal_action().data().data, b"ls\n");
}

#[test]
fn a_desktop_session_against_the_application_s_code() {
    let decoding = Decoding {
        vp9: true,
        av1: true,
        vp8: false,
        h264: false,
    };
    let (mut controller, mut device, lr) = up_to_the_login(Kind::Desktop, decoding);
    // The login is for the desktop: no terminal, what the page decodes, a picture at a time.
    assert!(lr.union.is_none());
    assert!(lr.video_ack_required);
    let sd = &lr.option.supported_decoding;
    assert_eq!(
        (
            sd.ability_vp9,
            sd.ability_av1,
            sd.ability_vp8,
            sd.ability_h264,
            sd.ability_h265
        ),
        (1, 1, 0, 0, 0)
    );

    // Nothing of the desktop is sent before the device admits the controller.
    assert!(controller.mouse(0, 1, 1, 0).is_empty());

    let shown = |x, width, name: &str| web_msg::DisplayInfo {
        x,
        y: 0,
        width,
        height: 1080,
        name: name.into(),
        ..Default::default()
    };
    let actions = admit(
        &mut controller,
        &mut device,
        web_msg::PeerInfo {
            hostname: "host".into(),
            username: "user".into(),
            platform: "Windows".into(),
            displays: vec![shown(0, 1920, "one"), shown(1920, 2560, "two")],
            current_display: 1,
            ..Default::default()
        },
    );
    assert!(matches!(
        actions[0],
        Action::Connected {
            post_quantum: true,
            ..
        }
    ));
    let Action::Displays { current, displays } = &actions[1] else {
        panic!("no displays")
    };
    assert_eq!(*current, 1);
    assert_eq!(
        displays[1],
        Display {
            x: 1920,
            y: 0,
            width: 2560,
            height: 1080,
            name: "two".into(),
            cursor_embedded: false
        }
    );

    // A picture arrives as the device encoded it.
    let mut out = web_msg::Message::new();
    let mut vf = web_msg::VideoFrame {
        display: 1,
        ..Default::default()
    };
    vf.set_vp9s(web_msg::EncodedVideoFrames {
        frames: vec![web_msg::EncodedVideoFrame {
            data: vec![1, 2, 3].into(),
            key: true,
            pts: 40,
            ..Default::default()
        }],
        ..Default::default()
    });
    out.set_video_frame(vf);
    let actions = controller.relay_in(&device.enc(&out.write_to_bytes().unwrap()));
    assert_eq!(
        actions,
        vec![Action::Video {
            display: 1,
            codec: Codec::Vp9,
            key: true,
            pts: 40,
            data: vec![1, 2, 3]
        }]
    );
    let ack = sent(&mut device, &controller.video_received());
    assert!(ack.misc().video_received());

    // The pointer's picture, compressed the way the application compresses it.
    let rgba: Vec<u8> = (0..2 * 3 * 4).map(|v| v as u8).collect();
    let mut out = web_msg::Message::new();
    out.set_cursor_data(web_msg::CursorData {
        id: 7,
        hotx: 1,
        hoty: 2,
        width: 2,
        height: 3,
        colors: hbb_common::compress::compress(&rgba).into(),
        ..Default::default()
    });
    let actions = controller.relay_in(&device.enc(&out.write_to_bytes().unwrap()));
    assert_eq!(
        actions,
        vec![Action::Cursor {
            id: 7,
            hot_x: 1,
            hot_y: 2,
            width: 2,
            height: 3,
            rgba
        }]
    );

    // Text copied on the device, compressed or not, alone or among other formats.
    for compress in [false, true] {
        let content = if compress {
            hbb_common::compress::compress("copied".as_bytes())
        } else {
            b"copied".to_vec()
        };
        let text = web_msg::Clipboard {
            compress,
            content: content.into(),
            format: web_msg::ClipboardFormat::Text.into(),
            ..Default::default()
        };
        let html = web_msg::Clipboard {
            content: b"<b>copied</b>".to_vec().into(),
            format: web_msg::ClipboardFormat::Html.into(),
            ..Default::default()
        };
        let mut out = web_msg::Message::new();
        out.set_multi_clipboards(web_msg::MultiClipboards {
            clipboards: vec![html, text],
            ..Default::default()
        });
        let actions = controller.relay_in(&device.enc(&out.write_to_bytes().unwrap()));
        assert_eq!(actions, vec![Action::ClipboardText("copied".into())]);
    }

    // The device shows another display.
    let mut out = web_msg::Message::new();
    let mut misc = web_msg::Misc::new();
    misc.set_switch_display(web_msg::SwitchDisplay {
        display: 0,
        x: 0,
        y: 0,
        width: 1280,
        height: 720,
        ..Default::default()
    });
    out.set_misc(misc);
    let actions = controller.relay_in(&device.enc(&out.write_to_bytes().unwrap()));
    let Action::Displays { current, displays } = &actions[0] else {
        panic!("no displays")
    };
    assert_eq!(
        (*current, displays[0].width, displays[0].name.as_str()),
        (0, 1280, "one")
    );

    // What the person does: the pointer, keys, text, the clipboard, another display.
    let moved = sent(
        &mut device,
        &controller.mouse(
            1 | (2 << 3),
            300,
            200,
            superremote_web_core::MOD_SHIFT | superremote_web_core::MOD_CONTROL,
        ),
    );
    let me = moved.mouse_event();
    assert_eq!((me.mask, me.x, me.y), (17, 300, 200));
    assert_eq!(
        me.modifiers,
        vec![
            web_msg::ControlKey::Shift.into(),
            web_msg::ControlKey::Control.into()
        ]
    );
    let key = sent(
        &mut device,
        &controller.key_control(web_msg::ControlKey::Return as i32, true, 0),
    );
    assert!(key.key_event().down);
    assert_eq!(key.key_event().control_key(), web_msg::ControlKey::Return);
    let key = sent(
        &mut device,
        &controller.key_char('c' as u32, true, superremote_web_core::MOD_META),
    );
    assert_eq!(key.key_event().chr(), 'c' as u32);
    assert_eq!(
        key.key_event().modifiers,
        vec![web_msg::ControlKey::Meta.into()]
    );
    let key = sent(&mut device, &controller.key_text("你好"));
    assert_eq!(key.key_event().seq(), "你好");
    let cb = sent(&mut device, &controller.clipboard("from the page"));
    assert_eq!(cb.clipboard().content, b"from the page"[..]);
    assert_eq!(
        cb.clipboard().format.enum_value(),
        Ok(web_msg::ClipboardFormat::Text)
    );
    let sw = sent(&mut device, &controller.switch_display(1));
    assert_eq!(sw.misc().switch_display().display, 1);

    // The device ends the session and says why.
    let mut out = web_msg::Message::new();
    let mut misc = web_msg::Misc::new();
    misc.set_close_reason("Closed manually by the peer".into());
    out.set_misc(misc);
    let actions = controller.relay_in(&device.enc(&out.write_to_bytes().unwrap()));
    assert_eq!(
        actions,
        vec![Action::Failed("Closed manually by the peer".into())]
    );
    assert!(controller.mouse(0, 1, 1, 0).is_empty());
}

#[test]
fn a_server_with_another_key_is_refused() {
    let (server_pk, _) = sign::gen_keypair();
    let (_, other_sk) = sign::gen_keypair();
    let mut controller = Controller::new(Config {
        server_key: b64(&server_pk.0),
        device_id: "1".into(),
        grant: String::new(),
        my_name: String::new(),
        kind: Kind::Terminal,
        decoding: Decoding::default(),
        ..Default::default()
    })
    .unwrap();
    let (offer_msg, _) = hbb_common::rendezvous_kx::offer(&other_sk);
    let mut out = app::RendezvousMessage::new();
    out.set_key_exchange(offer_msg);
    let actions = controller.rendezvous_in(&out.write_to_bytes().unwrap());
    assert_eq!(
        actions,
        vec![Action::Failed("Signature mismatch in key exchange".into())]
    );
    // And nothing more is said on it.
    assert!(controller
        .rendezvous_in(&out.write_to_bytes().unwrap())
        .is_empty());
}

#[test]
fn a_device_without_the_post_quantum_exchange_is_refused() {
    let _ = (web::RendezvousMessage::new(), secretbox::KEYBYTES);
    let (server_pk, server_sk) = sign::gen_keypair();
    let (device_pk, device_sk) = sign::gen_keypair();
    let id = "42".to_owned();
    let mut controller = Controller::new(Config {
        server_key: b64(&server_pk.0),
        device_id: id.clone(),
        grant: "g".into(),
        my_name: String::new(),
        kind: Kind::Terminal,
        decoding: Decoding::default(),
        ..Default::default()
    })
    .unwrap();
    let (mut keys, _) = server_exchange(&server_sk, |f| controller.rendezvous_in(f));
    let vouched = sign::sign(
        &app::IdPk {
            id: id.clone(),
            pk: device_pk.0.to_vec().into(),
            ..Default::default()
        }
        .write_to_bytes()
        .unwrap(),
        &server_sk,
    );
    let mut rr = app::RelayResponse {
        uuid: "u".into(),
        ..Default::default()
    };
    rr.set_pk(vouched.into());
    let mut out = app::RendezvousMessage::new();
    out.set_relay_response(rr);
    controller.rendezvous_in(&keys.send.enc(&out.write_to_bytes().unwrap()));
    server_exchange(&server_sk, |f| controller.relay_in(f));
    let (box_pk, _) = box_::gen_keypair();
    let signed_id = sign::sign(
        &app::IdPk {
            id,
            pk: box_pk.0.to_vec().into(),
            kx_version: KX_VERSION_LATEST,
            ..Default::default()
        }
        .write_to_bytes()
        .unwrap(),
        &device_sk,
    );
    let mut hello = web_msg::Message::new();
    hello.set_signed_id(web_msg::SignedId {
        id: signed_id,
        ..Default::default()
    });
    let actions = controller.relay_in(&hello.write_to_bytes().unwrap());
    assert_eq!(
        actions,
        vec![Action::Failed(
            "the device offers no post-quantum key exchange".into()
        )]
    );
}

// --- RustDesk's network: no exchange with the servers, a token, the device's password ---

const RD_ID: &str = "987654321";

fn rustdesk_controller(server_pk: &sign::PublicKey, password: &str) -> Controller {
    Controller::new(Config {
        server_key: b64(&server_pk.0),
        device_id: RD_ID.to_owned(),
        my_name: "Tester".to_owned(),
        kind: Kind::Desktop,
        decoding: Decoding { vp9: true, ..Default::default() },
        network: Network::RustDesk,
        token: "account-token".to_owned(),
        password: password.to_owned(),
        ..Default::default()
    })
    .unwrap()
}

fn vouched(server_sk: &sign::SecretKey, device_pk: &sign::PublicKey) -> Vec<u8> {
    sign::sign(
        &app::IdPk { id: RD_ID.to_owned(), pk: device_pk.0.to_vec().into(), ..Default::default() }
            .write_to_bytes()
            .unwrap(),
        server_sk,
    )
}

/// A RustDesk device's side of its exchange (no ML-KEM key), at key exchange version `kx`.
/// Answers with the device's keys.
fn rustdesk_device_key(controller: &mut Controller, device_sk: &sign::SecretKey, kx: u32) -> Encrypt {
    let (box_pk, box_sk) = box_::gen_keypair();
    let signed_id = sign::sign(
        &app::IdPk {
            id: RD_ID.to_owned(),
            pk: box_pk.0.to_vec().into(),
            kx_version: kx,
            ..Default::default()
        }
        .write_to_bytes()
        .unwrap(),
        device_sk,
    );
    let mut hello = web_msg::Message::new();
    hello.set_signed_id(web_msg::SignedId { id: signed_id, ..Default::default() });
    let actions = controller.relay_in(&hello.write_to_bytes().unwrap());
    let reply = web_msg::Message::parse_from_bytes(&frame(&actions[0])).unwrap();
    let pk = reply.public_key();
    assert!(pk.pq_ciphertext.is_empty(), "nothing post-quantum is sent to a RustDesk device");
    assert_eq!(pk.kx_version, kx);
    let key = Encrypt::decode(&pk.symmetric_value, &pk.asymmetric_value, &box_sk).unwrap();
    if kx == 0 {
        Encrypt::new(key)
    } else {
        Encrypt::new_split(
            key,
            false,
            &KxTranscript {
                initiator_pk: &pk.asymmetric_value,
                responder_pk: &box_pk.0,
                advertised: kx,
                picked: pk.kx_version,
            },
        )
        .unwrap()
    }
}

fn challenge(controller: &mut Controller, device: &mut Encrypt) -> web_msg::LoginRequest {
    let mut msg = web_msg::Message::new();
    msg.set_hash(web_msg::Hash { salt: "salt".into(), challenge: "chal".into(), ..Default::default() });
    let actions = controller.relay_in(&device.enc(&msg.write_to_bytes().unwrap()));
    sent(device, &actions).login_request().clone()
}

/// What the application's own controller sends for a password.
fn app_password_proof(password: &str) -> Vec<u8> {
    use hbb_common::sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(password);
    h.update("salt");
    let salted = h.finalize();
    let mut h = Sha256::new();
    h.update(&salted[..]);
    h.update("chal");
    h.finalize().to_vec()
}

#[test]
fn a_rustdesk_device_through_rustdesk_s_servers() {
    let (server_pk, server_sk) = sign::gen_keypair();
    let (device_pk, device_sk) = sign::gen_keypair();
    let mut controller = rustdesk_controller(&server_pk, "secret");

    // Nothing is said before the socket is open, and the server says nothing first.
    assert!(controller.relay_open().is_empty());
    let actions = controller.rendezvous_open();
    assert_eq!(actions.len(), 1);
    assert!(controller.rendezvous_open().is_empty(), "the request goes once");
    let request = app::RendezvousMessage::parse_from_bytes(&frame(&actions[0])).unwrap();
    let Some(app::rendezvous_message::Union::PunchHoleRequest(ph)) = request.union else {
        panic!("no request for the device");
    };
    assert_eq!(ph.id, RD_ID);
    assert_eq!(ph.token, "account-token");
    assert_eq!(ph.licence_key, b64(&server_pk.0));
    assert!(ph.force_relay);
    assert_eq!(ph.version, "1.5.3");
    assert!(ph.provider_grant.is_empty(), "no grant goes to RustDesk's servers");

    // The device's answer through the server, in the clear: the relay session and its key.
    let mut rr = app::RelayResponse {
        uuid: "relay-session".to_owned(),
        relay_server: "relay.rustdesk.test:21117".to_owned(),
        ..Default::default()
    };
    rr.set_pk(vouched(&server_sk, &device_pk).into());
    let mut out = app::RendezvousMessage::new();
    out.set_relay_response(rr);
    let actions = controller.rendezvous_in(&out.write_to_bytes().unwrap());
    assert_eq!(actions[0], Action::CloseRendezvous);
    assert_eq!(actions[1], Action::OpenRelay("relay.rustdesk.test:21117".to_owned()));

    // The relay waits for the pairing request.
    let actions = controller.relay_open();
    let pairing = app::RendezvousMessage::parse_from_bytes(&frame(&actions[0])).unwrap();
    let Some(app::rendezvous_message::Union::RequestRelay(rf)) = pairing.union else {
        panic!("no pairing request");
    };
    assert_eq!(rf.uuid, "relay-session");
    assert_eq!(rf.id, RD_ID);
    assert!(rf.provider_grant.is_empty());

    // The device: RustDesk's exchange, then the password.
    let mut device = rustdesk_device_key(&mut controller, &device_sk, KX_VERSION_LATEST);
    let lr = challenge(&mut controller, &mut device);
    assert_eq!(&lr.password[..], &app_password_proof("secret")[..]);
    assert!(lr.provider_grant.is_empty());
    assert_eq!(lr.version, "1.5.3");

    let actions = admit(
        &mut controller,
        &mut device,
        web_msg::PeerInfo { hostname: "pc".into(), platform: "Windows".into(), ..Default::default() },
    );
    assert!(matches!(
        &actions[0],
        Action::Connected { hostname, post_quantum: false, .. } if hostname == "pc"
    ));
}

#[test]
fn a_rustdesk_device_from_before_key_exchange_versions() {
    let (server_pk, server_sk) = sign::gen_keypair();
    let (device_pk, device_sk) = sign::gen_keypair();
    let mut controller = rustdesk_controller(&server_pk, "secret");
    controller.rendezvous_open();
    let mut rr = app::RelayResponse {
        uuid: "u".to_owned(),
        relay_server: "r:21117".to_owned(),
        ..Default::default()
    };
    rr.set_pk(vouched(&server_sk, &device_pk).into());
    let mut out = app::RendezvousMessage::new();
    out.set_relay_response(rr);
    controller.rendezvous_in(&out.write_to_bytes().unwrap());
    controller.relay_open();
    let mut device = rustdesk_device_key(&mut controller, &device_sk, 0);
    let lr = challenge(&mut controller, &mut device);
    assert_eq!(&lr.password[..], &app_password_proof("secret")[..]);
}

#[test]
fn a_rustdesk_server_that_leaves_the_relay_to_the_controller() {
    let (server_pk, server_sk) = sign::gen_keypair();
    let (device_pk, _) = sign::gen_keypair();
    let mut controller = rustdesk_controller(&server_pk, "");
    controller.rendezvous_open();
    // The device is there: its key and a relay, and no relay session yet.
    let mut out = app::RendezvousMessage::new();
    out.set_punch_hole_response(app::PunchHoleResponse {
        pk: vouched(&server_sk, &device_pk).into(),
        relay_server: "relay.rustdesk.test:21117".to_owned(),
        ..Default::default()
    });
    let actions = controller.rendezvous_in(&out.write_to_bytes().unwrap());
    let asked = app::RendezvousMessage::parse_from_bytes(&frame(&actions[0])).unwrap();
    let Some(app::rendezvous_message::Union::RequestRelay(rf)) = asked.union else {
        panic!("the controller did not ask for the relay");
    };
    assert_eq!(rf.id, RD_ID);
    assert_eq!(rf.relay_server, "relay.rustdesk.test:21117");
    assert_eq!(rf.token, "account-token");
    assert_eq!(rf.uuid.len(), 36);
    // The server's answer names the relay; the session is the one the controller asked for.
    let mut out = app::RendezvousMessage::new();
    out.set_relay_response(app::RelayResponse {
        relay_server: "relay.rustdesk.test:21117".to_owned(),
        ..Default::default()
    });
    let actions = controller.rendezvous_in(&out.write_to_bytes().unwrap());
    assert_eq!(actions[1], Action::OpenRelay("relay.rustdesk.test:21117".to_owned()));
    let pairing = app::RendezvousMessage::parse_from_bytes(&frame(&controller.relay_open()[0])).unwrap();
    let Some(app::rendezvous_message::Union::RequestRelay(pair)) = pairing.union else {
        panic!("no pairing request");
    };
    assert_eq!(pair.uuid, rf.uuid);
}

#[test]
fn a_rustdesk_server_s_refusal_is_told_in_its_own_words() {
    let (server_pk, _) = sign::gen_keypair();
    let mut controller = rustdesk_controller(&server_pk, "");
    controller.rendezvous_open();
    let mut out = app::RendezvousMessage::new();
    out.set_punch_hole_response(app::PunchHoleResponse {
        failure: app::punch_hole_response::Failure::OFFLINE.into(),
        other_failure: "Please log in to connect.".to_owned(),
        ..Default::default()
    });
    assert_eq!(
        controller.rendezvous_in(&out.write_to_bytes().unwrap()),
        vec![Action::Failed("Please log in to connect.".to_owned())]
    );
}

#[test]
fn a_wrong_password_is_asked_for_again_on_the_same_connection() {
    let (server_pk, server_sk) = sign::gen_keypair();
    let (device_pk, device_sk) = sign::gen_keypair();
    // No password at first: the login goes without one, which asks the person at the device.
    let mut controller = rustdesk_controller(&server_pk, "");
    controller.rendezvous_open();
    let mut rr = app::RelayResponse { uuid: "u".to_owned(), relay_server: "r:21117".to_owned(), ..Default::default() };
    rr.set_pk(vouched(&server_sk, &device_pk).into());
    let mut out = app::RendezvousMessage::new();
    out.set_relay_response(rr);
    controller.rendezvous_in(&out.write_to_bytes().unwrap());
    controller.relay_open();
    let mut device = rustdesk_device_key(&mut controller, &device_sk, KX_VERSION_LATEST);
    assert!(controller.login("early").is_empty(), "no login before the device's challenge");
    let lr = challenge(&mut controller, &mut device);
    assert!(lr.password.is_empty());

    for refusal in ["Empty Password", "Wrong Password"] {
        let mut msg = web_msg::Message::new();
        let mut lresp = web_msg::LoginResponse::new();
        lresp.set_error(refusal.to_owned());
        msg.set_login_response(lresp);
        let actions = controller.relay_in(&device.enc(&msg.write_to_bytes().unwrap()));
        assert_eq!(actions, vec![Action::PasswordWanted(refusal.to_owned())]);
        let again = sent(&mut device, &controller.login("secret"));
        assert_eq!(&again.login_request().password[..], &app_password_proof("secret")[..]);
    }
    // The device asks its person to accept: the connection stays, nothing fails.
    let mut msg = web_msg::Message::new();
    let mut lresp = web_msg::LoginResponse::new();
    lresp.set_error("No Password Access".to_owned());
    msg.set_login_response(lresp);
    let actions = controller.relay_in(&device.enc(&msg.write_to_bytes().unwrap()));
    assert_eq!(actions, vec![Action::AwaitingAccept]);
    // Any other refusal ends the session.
    let mut msg = web_msg::Message::new();
    let mut lresp = web_msg::LoginResponse::new();
    lresp.set_error("Connection not allowed".to_owned());
    msg.set_login_response(lresp);
    let actions = controller.relay_in(&device.enc(&msg.write_to_bytes().unwrap()));
    assert_eq!(actions, vec![Action::Failed("Connection not allowed".to_owned())]);
}

#[test]
fn on_superremote_s_network_nothing_of_rustdesk_s_applies() {
    let (server_pk, _) = sign::gen_keypair();
    let mut controller = Controller::new(Config {
        server_key: b64(&server_pk.0),
        device_id: "1".into(),
        token: "t".into(),
        password: "p".into(),
        ..Default::default()
    })
    .unwrap();
    // The server speaks first there, and a frame that is not its offer ends the session.
    assert!(controller.rendezvous_open().is_empty());
    assert!(controller.relay_open().is_empty());
    let mut out = app::RendezvousMessage::new();
    out.set_punch_hole_response(app::PunchHoleResponse::default());
    assert!(matches!(
        controller.rendezvous_in(&out.write_to_bytes().unwrap())[..],
        [Action::Failed(_)]
    ));
}

fn password_proof(password: &str) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let first = Sha256::new().chain_update(password).chain_update("s").finalize();
    Sha256::new().chain_update(first).chain_update("c").finalize().to_vec()
}

#[test]
fn a_superremote_device_is_opened_with_its_password_and_the_post_quantum_exchange() {
    for shown in ["srt1.ticket", ""] {
        let (mut controller, mut device, lr) =
            up_to_the_login_with(Kind::Terminal, Decoding::default(), shown, "secret");
        assert_eq!(lr.password.to_vec(), password_proof("secret"));

        // A wrong password is asked for again on the same connection, and then taken.
        let mut refused = web_msg::Message::new();
        let mut lresp = web_msg::LoginResponse::new();
        lresp.set_error("Wrong Password".into());
        refused.set_login_response(lresp);
        let actions = controller.relay_in(&device.enc(&refused.write_to_bytes().unwrap()));
        assert_eq!(actions, vec![Action::PasswordWanted("Wrong Password".into())]);
        let again = sent(&mut device, &controller.login("better"));
        assert_eq!(again.login_request().password.to_vec(), password_proof("better"));
        assert!(again.login_request().provider_grant.is_empty());

        let actions = admit(&mut controller, &mut device, web_msg::PeerInfo::default());
        assert!(matches!(actions[0], Action::Connected { post_quantum: true, .. }));
    }
}

#[test]
fn without_a_password_the_person_at_the_superremote_device_is_asked() {
    let (_, _, lr) = up_to_the_login_with(Kind::Desktop, Decoding::default(), "", "");
    assert!(lr.password.is_empty() && lr.provider_grant.is_empty());
}

#[test]
fn a_grant_s_session_never_turns_to_a_password() {
    let (mut controller, mut device, _) = up_to_the_login(Kind::Terminal, Decoding::default());
    assert!(controller.login("p").is_empty());
    let mut refused = web_msg::Message::new();
    let mut lresp = web_msg::LoginResponse::new();
    lresp.set_error("Wrong Password".into());
    refused.set_login_response(lresp);
    let actions = controller.relay_in(&device.enc(&refused.write_to_bytes().unwrap()));
    assert!(matches!(actions[..], [Action::Failed(_)]));
}

// --- ML-DSA-65 identities (SRM7) ---

#[derive(Clone, Copy, PartialEq)]
enum DeviceSigns {
    Itself,
    Nothing,
    AnotherMessage,
    WithAnotherKey,
}

/// A session up to the device's admission, with the server pinned or not, the device's
/// ML-DSA-65 key registered on the server or not, and what the device signs. Answers whether
/// the page is told both ends proved themselves, or what the controller refused with.
#[derive(Clone, Copy, PartialEq)]
enum Pin {
    None,
    TheServer,
    AnotherServer,
}

fn identity_session(
    pin: Pin,
    registered: bool,
    device: DeviceSigns,
) -> Result<bool, String> {
    use hbb_common::pq_sign;
    let failed = |actions: &[Action]| match actions {
        [Action::Failed(text)] => Some(text.clone()),
        _ => None,
    };
    let (server_pk, server_sk) = sign::gen_keypair();
    let (device_pk, device_sk) = sign::gen_keypair();
    let device_identity = pq_sign::Identity::from_ed25519(&device_sk.0).unwrap();
    let id = "123456789".to_owned();
    let mut controller = Controller::new(Config {
        server_key: b64(&server_pk.0),
        device_id: id.clone(),
        grant: "srg1.test".to_owned(),
        ..Default::default()
    })
    .unwrap();
    if pin != Pin::None {
        let pinned = if pin == Pin::TheServer { server_sk.clone() } else { sign::gen_keypair().1 };
        let identity = pq_sign::Identity::from_ed25519(&pinned.0).unwrap();
        controller.pin_server(&b64(&pq_sign::pin(identity.public_key()))).unwrap();
    }

    let (offer_msg, offer) = hbb_common::rendezvous_kx::offer(&server_sk);
    let mut out = app::RendezvousMessage::new();
    out.set_key_exchange(offer_msg);
    let actions = controller.rendezvous_in(&out.write_to_bytes().unwrap());
    if let Some(text) = failed(&actions) {
        return Err(text);
    }
    let answer = app::RendezvousMessage::parse_from_bytes(&frame(&actions[0])).unwrap();
    let Some(app::rendezvous_message::Union::KeyExchange(answer)) = answer.union else {
        panic!("no answer to the key exchange");
    };
    let mut keys = offer.accept(&answer, true).unwrap();

    let vouched = sign::sign(
        &app::IdPk {
            id: id.clone(),
            pk: device_pk.0.to_vec().into(),
            pq_sign_pk: if registered {
                device_identity.public_key().to_vec().into()
            } else {
                Default::default()
            },
            ..Default::default()
        }
        .write_to_bytes()
        .unwrap(),
        &server_sk,
    );
    let mut rr = app::RelayResponse {
        uuid: "0b0f6a52-6f0b-4f43-9a55-6a2b8f3f8a11".to_owned(),
        relay_server: "relay.example.test:21117".to_owned(),
        ..Default::default()
    };
    rr.set_pk(vouched.into());
    let mut out = app::RendezvousMessage::new();
    out.set_relay_response(rr);
    controller.rendezvous_in(&keys.send.enc(&out.write_to_bytes().unwrap()));
    let _ = server_exchange(&server_sk, |f| controller.relay_in(f));

    let (box_pk, box_sk) = box_::gen_keypair();
    let responder = pq_kx::Responder::new();
    let signed_id = sign::sign(
        &app::IdPk {
            id: id.clone(),
            pk: box_pk.0.to_vec().into(),
            kx_version: KX_VERSION_LATEST,
            pq_kem_pk: responder.encapsulation_key().to_vec().into(),
            ..Default::default()
        }
        .write_to_bytes()
        .unwrap(),
        &device_sk,
    );
    let pq_signature = match device {
        DeviceSigns::Itself => device_identity.sign(pq_sign::DEVICE_IDENTITY_DOMAIN, &signed_id),
        DeviceSigns::Nothing => Vec::new(),
        DeviceSigns::AnotherMessage => device_identity.sign(pq_sign::DEVICE_IDENTITY_DOMAIN, b"another"),
        DeviceSigns::WithAnotherKey => pq_sign::Identity::from_ed25519(&sign::gen_keypair().1 .0)
            .unwrap()
            .sign(pq_sign::DEVICE_IDENTITY_DOMAIN, &signed_id),
    };
    let mut hello = web_msg::Message::new();
    hello.set_signed_id(web_msg::SignedId {
        id: signed_id,
        pq_signature,
        ..Default::default()
    });
    let actions = controller.relay_in(&hello.write_to_bytes().unwrap());
    if let Some(text) = failed(&actions) {
        return Err(text);
    }
    let reply = web_msg::Message::parse_from_bytes(&frame(&actions[0])).unwrap();
    let pk = reply.public_key();
    let classic = Encrypt::decode(&pk.symmetric_value, &pk.asymmetric_value, &box_sk).unwrap();
    let key = responder.session_key(&classic, &pk.pq_ciphertext).unwrap();
    let mut session = Encrypt::new_split(
        key,
        false,
        &KxTranscript {
            initiator_pk: &pk.asymmetric_value,
            responder_pk: &box_pk.0,
            advertised: KX_VERSION_LATEST,
            picked: pk.kx_version,
        },
    )
    .unwrap();
    let mut challenge = web_msg::Message::new();
    challenge.set_hash(web_msg::Hash { salt: "s".into(), challenge: "c".into(), ..Default::default() });
    controller.relay_in(&session.enc(&challenge.write_to_bytes().unwrap()));
    match &admit(&mut controller, &mut session, web_msg::PeerInfo::default())[0] {
        Action::Connected { post_quantum: true, pq_authenticated, .. } => Ok(*pq_authenticated),
        other => panic!("not connected: {other:?}"),
    }
}

#[test]
fn a_pinned_server_and_a_device_that_signs_are_both_proved_with_ml_dsa() {
    assert_eq!(identity_session(Pin::TheServer, true, DeviceSigns::Itself), Ok(true));
    // A device from before, with no ML-DSA-65 key on the pinned server: taken, and not proved.
    assert_eq!(identity_session(Pin::TheServer, false, DeviceSigns::Nothing), Ok(false));
    // A pin of another server's key: whoever answers is not the pinned server.
    assert!(identity_session(Pin::AnotherServer, true, DeviceSigns::Itself)
        .unwrap_err()
        .contains("post-quantum identity key"));
    // Without a pin nothing says whose ML-DSA-65 key the server's would be: the session is
    // post-quantum and its ends are known by their Ed25519 keys alone.
    assert_eq!(identity_session(Pin::None, true, DeviceSigns::Itself), Ok(false));
    assert_eq!(identity_session(Pin::None, false, DeviceSigns::Nothing), Ok(false));
}

#[test]
fn a_device_with_a_registered_ml_dsa_key_always_signs_with_it() {
    for wrong in [DeviceSigns::Nothing, DeviceSigns::AnotherMessage, DeviceSigns::WithAnotherKey] {
        assert!(identity_session(Pin::None, true, wrong)
            .unwrap_err()
            .contains("did not prove its post-quantum identity key"));
    }
    // A device from before, without a key on the server: a signature it sends says nothing.
    assert_eq!(identity_session(Pin::None, false, DeviceSigns::Itself), Ok(false));
}

#[test]
fn the_pin_and_the_signatures_are_the_application_s() {
    use hbb_common::pq_sign;
    let (_, sk) = sign::gen_keypair();
    let identity = pq_sign::Identity::from_ed25519(&sk.0).unwrap();
    let pin = pq_sign::pin(identity.public_key());
    assert!(superremote_web_core::crypto::pq_pinned(&pin, identity.public_key()));
    let other = pq_sign::Identity::from_ed25519(&sign::gen_keypair().1 .0).unwrap();
    assert!(!superremote_web_core::crypto::pq_pinned(&pin, other.public_key()));
    assert!(!superremote_web_core::crypto::pq_pinned(&pin[..16], identity.public_key()));
    assert!(!superremote_web_core::crypto::pq_pinned(&pin, &identity.public_key()[..100]));

    let signature = identity.sign(pq_sign::SERVER_KX_DOMAIN, b"message");
    assert!(superremote_web_core::crypto::pq_verify(identity.public_key(), superremote_web_core::crypto::SERVER_KX_DOMAIN, b"message", &signature));
    assert!(!superremote_web_core::crypto::pq_verify(identity.public_key(), superremote_web_core::crypto::DEVICE_IDENTITY_DOMAIN, b"message", &signature));
    assert!(!superremote_web_core::crypto::pq_verify(other.public_key(), superremote_web_core::crypto::SERVER_KX_DOMAIN, b"message", &signature));
    assert!(!superremote_web_core::crypto::pq_verify(identity.public_key(), superremote_web_core::crypto::SERVER_KX_DOMAIN, b"message", &[]));
    assert_eq!(superremote_web_core::crypto::SERVER_KX_DOMAIN, pq_sign::SERVER_KX_DOMAIN);
    assert_eq!(superremote_web_core::crypto::DEVICE_IDENTITY_DOMAIN, pq_sign::DEVICE_IDENTITY_DOMAIN);
}

#[test]
fn a_pin_is_taken_before_the_session_and_never_for_rustdesk() {
    let (server_pk, _) = sign::gen_keypair();
    let config = || Config { server_key: b64(&server_pk.0), device_id: "1".into(), ..Default::default() };
    let mut controller = Controller::new(config()).unwrap();
    assert!(controller.pin_server("not a pin").is_err());
    assert!(controller.pin_server(&b64(&[1u8; 16])).is_err());
    assert!(controller.pin_server(&b64(&[1u8; 32])).is_ok());
    // A pinned controller refuses a server that shows no ML-DSA-65 key (RustDesk's, or a stripped offer).
    let (mut offer, _) = hbb_common::rendezvous_kx::offer(&sign::gen_keypair().1);
    offer.pq_sign_pk = Default::default();
    offer.pq_signature = Default::default();
    let mut out = app::RendezvousMessage::new();
    out.set_key_exchange(offer);
    assert!(matches!(controller.rendezvous_in(&out.write_to_bytes().unwrap())[..], [Action::Failed(_)]));
    assert!(controller.pin_server(&b64(&[1u8; 32])).is_err(), "the session has started");
    let mut rustdesk = Controller::new(Config { network: Network::RustDesk, ..config() }).unwrap();
    assert!(rustdesk.pin_server(&b64(&[1u8; 32])).is_err());
}

#[test]
fn a_session_of_one_window_against_the_application_s_code() {
    let decoding = Decoding {
        vp9: true,
        ..Default::default()
    };
    // The whole desktop: no window in the login, and no window action is sent.
    let (mut controller, mut device, lr) =
        up_to_the_login_of_window(Kind::Desktop, decoding, "srg1.test", "", 0);
    assert_eq!(lr.window_id, 0);
    let actions = admit(
        &mut controller,
        &mut device,
        web_msg::PeerInfo {
            platform: "Windows".into(),
            platform_additions: r#"{"is_installed":true,"sr_window_sessions":true}"#.into(),
            ..Default::default()
        },
    );
    assert!(matches!(
        actions[0],
        Action::Connected {
            window_sessions: true,
            ..
        }
    ));
    assert!(controller.window_action(800, 600, true).is_empty());

    // The list: asked for as the application asks, and the device's answer as it gives it.
    let asked = sent(&mut device, &controller.request_windows());
    assert!(asked.window_list().request);
    let mut answer = web_msg::Message::new();
    answer.set_window_list(web_msg::WindowList {
        supported: true,
        windows: vec![
            web_msg::WindowEntry {
                id: u64::MAX - 1,
                app: "Notepad".into(),
                title: "notes.txt".into(),
                width: 1200,
                height: 800,
                focused: true,
                ..Default::default()
            },
            // A window without an id is no window.
            web_msg::WindowEntry::default(),
        ],
        ..Default::default()
    });
    let got = controller.relay_in(&device.enc(&answer.write_to_bytes().unwrap()));
    assert_eq!(
        got,
        vec![Action::Windows {
            supported: true,
            windows: vec![WindowInfo {
                id: u64::MAX - 1,
                app: "Notepad".into(),
                title: "notes.txt".into(),
                width: 1200,
                height: 800,
                minimized: false,
                focused: true,
            }],
        }]
    );

    // A session of that window: its login names it, and its actions reach the device.
    let (mut controller, mut device, lr) =
        up_to_the_login_of_window(Kind::Desktop, decoding, "srg1.test", "", u64::MAX - 1);
    assert_eq!(lr.window_id, u64::MAX - 1);
    // Nothing is sent before the device admits the controller.
    assert!(controller.window_action(800, 600, true).is_empty());
    let actions = admit(&mut controller, &mut device, web_msg::PeerInfo::default());
    assert!(matches!(
        actions[0],
        Action::Connected {
            window_sessions: false,
            ..
        }
    ));
    let action = sent(&mut device, &controller.window_action(800, 600, true));
    let a = action.window_action();
    assert_eq!((a.width, a.height, a.focus), (800, 600, true));
    // Set once the session is up, a window changes nothing.
    controller.set_window(7);
    let action = sent(&mut device, &controller.window_action(-5, 0, false));
    let a = action.window_action();
    assert_eq!((a.width, a.height, a.focus), (0, 0, false));
}

#[test]
fn a_terminal_has_no_window() {
    let (mut controller, _device, lr) =
        up_to_the_login_of_window(Kind::Terminal, Decoding::default(), "srg1.test", "", 9);
    assert_eq!(lr.window_id, 0);
    assert!(controller.request_windows().is_empty());
}

/// The help channel (DESIGN.md §3.8): both legs pass the relay's own exchange as hbbr runs it and
/// ask for the same pair; what the relay then carries between them makes the channel secure.
#[test]
fn two_help_legs_pair_through_the_relays_exchange_and_talk() {
    use superremote_web_core::help::{HelpAction, HelpChannel, Role};
    let (server_pk, server_sk) = sign::gen_keypair();
    let uuid = "00112233445566778899aabbccddeeff";
    let secret = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
    let frames = |actions: &[HelpAction]| -> Vec<Vec<u8>> {
        actions
            .iter()
            .map(|a| match a {
                HelpAction::Send(f) => f.clone(),
                other => panic!("not a frame: {other:?}"),
            })
            .collect()
    };
    let mut legs = Vec::new();
    for role in [Role::Staff, Role::Visitor] {
        let mut end = HelpChannel::new(&b64(&server_pk.0), uuid, secret, role).unwrap();
        let (mut keys, actions) = {
            let (offer_msg, offer) = hbb_common::rendezvous_kx::offer(&server_sk);
            let mut out = app::RendezvousMessage::new();
            out.set_key_exchange(offer_msg);
            let actions = end.relay_in(&out.write_to_bytes().unwrap());
            let sent = frames(&actions);
            let answer = app::RendezvousMessage::parse_from_bytes(&sent[0]).unwrap();
            let Some(app::rendezvous_message::Union::KeyExchange(answer)) = answer.union else {
                panic!("no answer to the relay's exchange");
            };
            (offer.accept(&answer, true).unwrap(), actions)
        };
        let sent = frames(&actions);
        let pairing =
            app::RendezvousMessage::parse_from_bytes(&open(&mut keys.recv, &sent[1])).unwrap();
        let Some(app::rendezvous_message::Union::RequestRelay(rf)) = pairing.union else {
            panic!("no pairing request");
        };
        assert_eq!(rf.uuid, uuid);
        assert_eq!(rf.licence_key, b64(&server_pk.0));
        // The staff member's hello waits at the relay; the visitor sends nothing more.
        assert_eq!(sent.len(), if role == Role::Staff { 3 } else { 2 });
        legs.push((end, sent));
    }
    let (mut visitor, _) = legs.pop().unwrap();
    let (mut staff, staff_sent) = legs.pop().unwrap();
    let answered = frames(&visitor.relay_in(&staff_sent[2]));
    let confirm = frames(&staff.relay_in(&answered[0]));
    assert_eq!(staff.relay_in(&answered[1]), vec![HelpAction::Secure]);
    assert_eq!(visitor.relay_in(&confirm[0]), vec![HelpAction::Secure]);
    let m = visitor.send(br#"{"t":"bye"}"#).unwrap();
    assert_eq!(staff.relay_in(&m), vec![HelpAction::Message(br#"{"t":"bye"}"#.to_vec())]);
}

/// Voice in a desktop session (DESIGN.md 3.7, SRM34) as the application's connection handles it:
/// a request with a time stamp, the device's answer carrying it back, the device's sound only
/// while voice is on, and sound switched on and off around it.
#[test]
fn voice_in_a_desktop_session_as_the_application_runs_it() {
    let decoding = Decoding {
        vp9: true,
        ..Default::default()
    };
    let (mut controller, mut device, lr) = up_to_the_login(Kind::Desktop, decoding);
    // The login asks for no sound.
    assert_eq!(
        lr.option.disable_audio.enum_value(),
        Ok(web_msg::option_message::BoolOption::Yes)
    );
    // Nothing before the device admits the controller.
    assert!(controller.request_voice(1000).is_empty());
    admit(&mut controller, &mut device, web_msg::PeerInfo::default());

    let to_device = |device: &mut Encrypt, actions: &[Action]| -> Vec<web_msg::Message> {
        actions
            .iter()
            .filter(|a| matches!(a, Action::Relay(_)))
            .map(|a| web_msg::Message::parse_from_bytes(&open(device, &frame(a))).unwrap())
            .collect()
    };
    let from_device = |controller: &mut Controller, device: &mut Encrypt, msg: web_msg::Message| {
        controller.relay_in(&device.enc(&msg.write_to_bytes().unwrap()))
    };
    let sound = |frame: &[u8]| {
        let mut m = web_msg::Message::new();
        m.set_audio_frame(web_msg::AudioFrame {
            data: frame.to_vec().into(),
            ..Default::default()
        });
        m
    };
    let format = |rate: u32, channels: u32| {
        let mut m = web_msg::Message::new();
        let mut misc = web_msg::Misc::new();
        misc.set_audio_format(web_msg::AudioFormat {
            sample_rate: rate,
            channels,
            ..Default::default()
        });
        m.set_misc(misc);
        m
    };

    // The device's sound before voice is not passed on, nor is anything of the page's sent.
    assert!(from_device(&mut controller, &mut device, sound(b"early")).is_empty());
    assert!(from_device(&mut controller, &mut device, format(48000, 2)).is_empty());
    assert!(controller.audio_frame(b"x").is_empty());
    assert!(controller.audio_format(48000, 1).is_empty());

    // The request, as the application's controller sends it.
    let sent = to_device(&mut device, &controller.request_voice(1_700_000_000_000));
    assert_eq!(sent.len(), 1);
    let req = sent[0].voice_call_request();
    assert!(req.is_connect);
    assert_eq!(req.req_timestamp, 1_700_000_000_000);
    assert_eq!(controller.voice(), Voice::Asking(1_700_000_000_000));
    // A second request while one is open sends nothing.
    assert!(controller.request_voice(5).is_empty());

    // An answer to another request changes nothing.
    let answer = |ts: i64, accepted: bool| {
        let mut m = web_msg::Message::new();
        m.set_voice_call_response(web_msg::VoiceCallResponse {
            accepted,
            req_timestamp: ts,
            ack_timestamp: ts + 1,
            ..Default::default()
        });
        m
    };
    assert!(from_device(&mut controller, &mut device, answer(42, true)).is_empty());
    assert_eq!(controller.voice(), Voice::Asking(1_700_000_000_000));

    // The person at the device accepts: sound is switched on, and voice is on.
    let got = from_device(&mut controller, &mut device, answer(1_700_000_000_000, true));
    assert_eq!(got.last(), Some(&Action::VoiceOn));
    let sent = to_device(&mut device, &got);
    assert_eq!(
        sent[0].misc().option().disable_audio.enum_value(),
        Ok(web_msg::option_message::BoolOption::No)
    );
    assert_eq!(controller.voice(), Voice::On);

    // The device's sound now comes through, and the page's goes to the device.
    assert_eq!(
        from_device(&mut controller, &mut device, format(24000, 1)),
        vec![Action::AudioFormat {
            sample_rate: 24000,
            channels: 1
        }]
    );
    assert_eq!(
        from_device(&mut controller, &mut device, sound(b"opus")),
        vec![Action::Audio(b"opus".to_vec())]
    );
    let sent = to_device(&mut device, &controller.audio_format(48000, 1));
    let f = sent[0].misc().audio_format();
    assert_eq!((f.sample_rate, f.channels), (48000, 1));
    let sent = to_device(&mut device, &controller.audio_frame(b"page"));
    assert_eq!(sent[0].audio_frame().data.to_vec(), b"page".to_vec());

    // The page ends it: the device is told, sound goes off again.
    let got = controller.end_voice();
    assert_eq!(got.last(), Some(&Action::VoiceOff("ended".into())));
    let sent = to_device(&mut device, &got);
    assert!(!sent[0].voice_call_request().is_connect);
    assert_eq!(
        sent[1].misc().option().disable_audio.enum_value(),
        Ok(web_msg::option_message::BoolOption::Yes)
    );
    assert_eq!(controller.voice(), Voice::Off);
    assert!(from_device(&mut controller, &mut device, sound(b"late")).is_empty());
    assert!(controller.end_voice().is_empty());

    // The device declines.
    let sent = to_device(&mut device, &controller.request_voice(77));
    assert_eq!(sent[0].voice_call_request().req_timestamp, 77);
    assert_eq!(
        from_device(&mut controller, &mut device, answer(77, false)),
        vec![Action::VoiceOff("declined".into())]
    );

    // The device asks (SuperRemote's other direction); the page declines, then accepts.
    let ask = |ts: i64, is_connect: bool| {
        let mut m = web_msg::Message::new();
        m.set_voice_call_request(web_msg::VoiceCallRequest {
            req_timestamp: ts,
            is_connect,
            ..Default::default()
        });
        m
    };
    assert_eq!(
        from_device(&mut controller, &mut device, ask(900, true)),
        vec![Action::VoiceRequest]
    );
    // The device's sound is still not passed on before the page's person accepts.
    assert!(from_device(&mut controller, &mut device, sound(b"x")).is_empty());
    let got = controller.answer_voice(false, 901);
    let sent = to_device(&mut device, &got);
    let r = sent[0].voice_call_response();
    assert!(!r.accepted);
    assert_eq!(r.req_timestamp, 900);
    assert_eq!(got.last(), Some(&Action::VoiceOff("declined".into())));
    // No answer without a request.
    assert!(controller.answer_voice(true, 1).is_empty());

    from_device(&mut controller, &mut device, ask(950, true));
    let got = controller.answer_voice(true, 951);
    let sent = to_device(&mut device, &got);
    assert!(sent[0].voice_call_response().accepted);
    assert_eq!(sent[0].voice_call_response().req_timestamp, 950);
    assert_eq!(
        sent[1].misc().option().disable_audio.enum_value(),
        Ok(web_msg::option_message::BoolOption::No)
    );
    assert_eq!(got.last(), Some(&Action::VoiceOn));

    // The device ends it: voice goes off and sound with it.
    let got = from_device(&mut controller, &mut device, ask(0, false));
    assert_eq!(got.last(), Some(&Action::VoiceOff("ended".into())));
    let sent = to_device(&mut device, &got);
    assert_eq!(
        sent[0].misc().option().disable_audio.enum_value(),
        Ok(web_msg::option_message::BoolOption::Yes)
    );
    assert_eq!(controller.voice(), Voice::Off);
}

#[test]
fn a_terminal_has_no_voice() {
    let (mut controller, mut device, _) = up_to_the_login(Kind::Terminal, Decoding::default());
    admit(&mut controller, &mut device, web_msg::PeerInfo::default());
    assert!(controller.request_voice(1).is_empty());
    let mut m = web_msg::Message::new();
    m.set_voice_call_request(web_msg::VoiceCallRequest {
        req_timestamp: 3,
        is_connect: true,
        ..Default::default()
    });
    assert!(controller
        .relay_in(&device.enc(&m.write_to_bytes().unwrap()))
        .is_empty());
}
