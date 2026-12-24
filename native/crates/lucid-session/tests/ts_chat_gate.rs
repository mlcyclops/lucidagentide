//! Tests ported from the TS `chat_gate` suite.
use lucid_session::chat_gate::ChatGate;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(80);

fn waiter(g: &Arc<ChatGate>, tx: &mpsc::Sender<&'static str>, label: &'static str) {
    let g = Arc::clone(g);
    let tx = tx.clone();
    thread::spawn(move || {
        g.when_idle();
        let _ = tx.send(label);
    });
}

#[test]
fn ts_chat_gate_idle_gate_when_idle_resolves_immediately() {
    let g = ChatGate::new();
    assert!(!g.active());
    g.when_idle();
}

#[test]
fn ts_chat_gate_active_gate_when_idle_pends_until_the_chat_turn_ends() {
    let g = Arc::new(ChatGate::new());
    g.begin();
    assert!(g.active());
    let (tx, rx) = mpsc::channel();
    waiter(&g, &tx, "w");
    assert!(rx.recv_timeout(TICK).is_err());
    g.end();
    assert!(!g.active());
    assert_eq!(rx.recv_timeout(Duration::from_secs(30)), Ok("w"));
}

#[test]
fn ts_chat_gate_end_releases_all_queued_waiters() {
    let g = Arc::new(ChatGate::new());
    g.begin();
    let (tx, rx) = mpsc::channel();
    waiter(&g, &tx, "a");
    waiter(&g, &tx, "b");
    assert!(rx.recv_timeout(TICK).is_err());
    g.end();
    assert!(rx.recv_timeout(Duration::from_secs(30)).is_ok());
    assert!(rx.recv_timeout(Duration::from_secs(30)).is_ok());
}

#[test]
fn ts_chat_gate_end_when_already_idle_is_a_harmless_no_op() {
    let g = ChatGate::new();
    g.end();
    assert!(!g.active());
}

#[test]
fn ts_chat_gate_chat_preempts_a_back_to_back_extraction_loop() {
    let g = Arc::new(ChatGate::new());
    let order = Arc::new(std::sync::Mutex::new(Vec::<&'static str>::new()));
    g.begin();
    let mut hs = vec![];
    for label in ["ingest-1", "ingest-2"] {
        let (g, order) = (Arc::clone(&g), Arc::clone(&order));
        hs.push(thread::spawn(move || {
            g.when_idle();
            order.lock().unwrap().push(label);
        }));
    }
    thread::sleep(TICK);
    order.lock().unwrap().push("chat-reply");
    g.end();
    for h in hs {
        h.join().unwrap();
    }
    let o = order.lock().unwrap();
    assert_eq!(o[0], "chat-reply");
    assert!(o.contains(&"ingest-1") && o.contains(&"ingest-2"));
}

#[test]
fn begin_after_end_blocks_again() {
    let g = Arc::new(ChatGate::new());
    g.begin();
    g.end();
    g.begin();
    let (tx, rx) = mpsc::channel();
    waiter(&g, &tx, "w");
    assert!(rx.recv_timeout(TICK).is_err());
    g.end();
    assert!(rx.recv_timeout(Duration::from_secs(30)).is_ok());
}
