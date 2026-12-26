//! Port of `desktop/collab/signaling.test.ts`: the pure signaling protocol.
use lucid_relay_client::frames::Frame;
use lucid_relay_client::signaling::{
    IceCandidate, LoopbackSignaling, RelaySignaling, SdpDescription, Side, SignalMessage,
    SignalingChannel, is_ice, is_sdp,
};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

fn sdp(kind: &str, s: &str) -> SignalMessage {
    SignalMessage::Sdp(SdpDescription {
        kind: kind.into(),
        sdp: s.into(),
    })
}

fn ice(c: &str) -> SignalMessage {
    SignalMessage::Ice(IceCandidate {
        candidate: c.into(),
        ..Default::default()
    })
}

type Got = Rc<RefCell<Vec<SignalMessage>>>;

fn sink(got: &Got) -> Box<dyn FnMut(SignalMessage)> {
    let got = Rc::clone(got);
    Box::new(move |m| got.borrow_mut().push(m))
}

#[test]
fn ts_signaling_narrows_sdp_ice_messages() {
    let s = sdp("offer", "v=0...");
    let i = SignalMessage::Ice(IceCandidate {
        candidate: "candidate:1 ...".into(),
        sdp_mid: Some("0".into()),
        sdp_m_line_index: Some(0),
        username_fragment: None,
    });
    assert!(is_sdp(&s));
    assert!(!is_ice(&s));
    assert!(is_ice(&i));
    assert!(!is_sdp(&SignalMessage::Bye));
}

#[test]
fn ts_signaling_loopbacksignaling_delivers_each_endpoint_s_messages_to_the_other_async() {
    let hub = LoopbackSignaling::new();
    let mut a = hub.endpoint(Side::A);
    let mut b = hub.endpoint(Side::B);
    let got_a: Got = Rc::default();
    let got_b: Got = Rc::default();
    a.on_message(sink(&got_a));
    b.on_message(sink(&got_b));

    a.send(sdp("offer", "o"));
    b.send(sdp("answer", "a"));
    b.send(ice("c"));
    assert_eq!(got_a.borrow().len(), 0); // delivery is async (a real network hop) - not re-entrant
    hub.pump();

    assert_eq!(*got_b.borrow(), vec![sdp("offer", "o")]); // a -> b
    let kinds: Vec<bool> = got_a.borrow().iter().map(is_sdp).collect();
    assert_eq!(kinds, vec![true, false]); // b -> a, in order: sdp then ice
    assert!(is_ice(&got_a.borrow()[1]));
}

#[test]
fn ts_signaling_stops_delivering_after_close_both_directions() {
    let hub = LoopbackSignaling::new();
    let mut a = hub.endpoint(Side::A);
    let mut b = hub.endpoint(Side::B);
    let got_b: Got = Rc::default();
    b.on_message(sink(&got_b));
    a.close();
    a.send(SignalMessage::Bye);
    hub.pump();
    assert_eq!(got_b.borrow().len(), 0);
}

#[test]
fn ts_signaling_a_signal_frame_is_neither_a_host_nor_a_guest_session_frame() {
    let signal = sdp("offer", "o");
    assert!(is_sdp(&signal));
    assert!(!is_ice(&signal));
    let read = |v: serde_json::Value| Frame::from_json(&v).expect("a frame");
    let wrapped = read(
        json!({ "t": "signal", "signal": { "t": "sdp", "sdp": { "type": "offer", "sdp": "o" } } }),
    );
    assert_eq!(wrapped, Frame::Signal(signal));
    let event = read(json!({ "t": "event", "event": { "type": "token", "text": "x" } }));
    assert!(matches!(event, Frame::Host(_)));
    let welcome = read(json!({ "t": "welcome", "protocol": 1,
        "header": { "sessionId": "s", "title": "t", "model": "m", "hostName": "h", "startedAt": 0 },
        "transcript": [], "participants": [], "readOnly": true }));
    assert!(matches!(welcome, Frame::Host(_)));
}

#[test]
fn ts_signaling_routes_the_sdp_ice_handshake_host_guest_by_peer_id_the_relay_routing() {
    const GUEST_PEER: u32 = 7;
    // A mock relay frame-router: a signal to peer 0 reaches the host; a signal to GUEST_PEER reaches the guest.
    let host: Rc<RefCell<Option<RelaySignaling>>> = Rc::default();
    let guest: Rc<RefCell<Option<RelaySignaling>>> = Rc::default();
    let to_guest = Rc::clone(&guest);
    let to_host = Rc::clone(&host);
    *host.borrow_mut() = Some(RelaySignaling::new(
        Box::new(move |m, target| {
            assert_eq!(target, GUEST_PEER);
            to_guest.borrow_mut().as_mut().unwrap().deliver(m.clone());
        }),
        GUEST_PEER,
    ));
    *guest.borrow_mut() = Some(RelaySignaling::new(
        Box::new(move |m, target| {
            assert_eq!(target, 0);
            to_host.borrow_mut().as_mut().unwrap().deliver(m.clone());
        }),
        0,
    ));

    let at_host: Got = Rc::default();
    let at_guest: Got = Rc::default();
    host.borrow_mut()
        .as_mut()
        .unwrap()
        .on_message(sink(&at_host));
    guest
        .borrow_mut()
        .as_mut()
        .unwrap()
        .on_message(sink(&at_guest));

    // host offers -> guest; guest answers + trickles ICE -> host. Each send borrows only its own side.
    let send = |side: &Rc<RefCell<Option<RelaySignaling>>>, m: SignalMessage| {
        // Take the sender out so the router can borrow the other side while this one is not borrowed.
        let mut s = side.borrow_mut().take().unwrap();
        s.send(m);
        *side.borrow_mut() = Some(s);
    };
    send(&host, sdp("offer", "OFFER"));
    send(&guest, sdp("answer", "ANSWER"));
    send(&guest, ice("cand-1"));
    send(&host, ice("cand-2"));

    assert_eq!(
        *at_guest.borrow(),
        vec![sdp("offer", "OFFER"), ice("cand-2")]
    );
    assert_eq!(
        *at_host.borrow(),
        vec![sdp("answer", "ANSWER"), ice("cand-1")]
    );
}

#[test]
fn ts_signaling_stops_sending_delivering_after_close() {
    let sent: Got = Rc::default();
    let sent_in = Rc::clone(&sent);
    let mut s = RelaySignaling::new(
        Box::new(move |m, _| sent_in.borrow_mut().push(m.clone())),
        0,
    );
    let got: Got = Rc::default();
    s.on_message(sink(&got));
    s.close();
    s.send(SignalMessage::Bye); // no send after close
    s.deliver(SignalMessage::Bye); // no deliver after close
    assert_eq!(sent.borrow().len(), 0);
    assert_eq!(got.borrow().len(), 0);
}
