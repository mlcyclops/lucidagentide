// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! An in-process relay behind the [`WebSocket`] trait: the room rules of an anonymous
//! `desktop/collab/relay_server.ts`, without a network. It lets both ends of a share run in one test.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use lucid_relay_client::crypto::{pack_envelope, unpack_envelope};
use lucid_relay_client::relay_client::{Role, SendError, SocketEvent, WebSocket, WebSocketFactory};

/// Guests one room takes, the relay's default.
pub(crate) const MAX_ROOM_GUESTS: usize = 16;

#[derive(Default)]
struct Pipe {
    open: Cell<bool>,
    events: RefCell<VecDeque<SocketEvent>>,
}

impl Pipe {
    fn push(&self, event: SocketEvent) {
        self.events.borrow_mut().push_back(event);
    }
    fn cut(&self) {
        self.open.set(false);
        self.close(1006);
    }
    fn close(&self, code: u16) {
        self.push(SocketEvent::Close {
            code,
            reason: String::new(),
        });
    }
    /// As the relay turns a socket away: it accepts it, then closes it with the code.
    fn refuse(&self, code: u16) {
        self.open.set(true);
        self.push(SocketEvent::Open);
        self.close(code);
    }
}

#[derive(Default)]
struct Room {
    name: String,
    host: Option<Rc<Pipe>>,
    guests: Vec<(u32, Rc<Pipe>)>,
    last_peer: u32,
}

impl Room {
    fn tell_host(&self, control: &str, peer: u32) {
        if let Some(host) = &self.host {
            host.push(SocketEvent::Text(format!(
                r#"{{"t":"{control}","peer":{peer}}}"#
            )));
        }
    }
}

/// The relay. A handle: clones share the rooms.
#[derive(Clone, Default)]
pub(crate) struct MemoryRelay {
    rooms: Rc<RefCell<Vec<Room>>>,
}

impl std::fmt::Debug for MemoryRelay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryRelay")
            .field("rooms", &self.rooms.borrow().len())
            .finish()
    }
}

/// Who a socket is in its room.
#[derive(Clone, Copy)]
enum Seat {
    Refused,
    Host,
    Guest(u32),
}

struct Socket {
    relay: MemoryRelay,
    room: String,
    seat: Seat,
    pipe: Rc<Pipe>,
}

impl MemoryRelay {
    /// A relay with no rooms.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Dials sockets into this relay. The URL ends in `?role=host` or `?role=guest`.
    #[must_use]
    pub(crate) fn factory(&self) -> WebSocketFactory {
        let relay = self.clone();
        Rc::new(move |url| {
            let socket: Rc<dyn WebSocket> = Rc::new(relay.admit(url));
            socket
        })
    }

    /// The network drops the host. The relay keeps the room for it.
    pub(crate) fn cut_host(&self) {
        for room in self.rooms.borrow_mut().iter_mut() {
            if let Some(host) = room.host.take() {
                host.cut();
            }
        }
    }

    /// The network drops every guest.
    pub(crate) fn cut_guests(&self) {
        for room in self.rooms.borrow_mut().iter_mut() {
            for (peer, guest) in std::mem::take(&mut room.guests) {
                guest.cut();
                room.tell_host("peer-left", peer);
            }
        }
    }

    fn admit(&self, url: &str) -> Socket {
        let (room, role) = url.rsplit_once("?role=").unwrap_or((url, ""));
        let role = if role == "host" {
            Role::Host
        } else {
            Role::Guest
        };
        let pipe = Rc::new(Pipe::default());
        let seat = self.seat(room, role, &pipe);
        Socket {
            relay: self.clone(),
            room: room.to_owned(),
            seat,
            pipe,
        }
    }

    fn seat(&self, name: &str, role: Role, pipe: &Rc<Pipe>) -> Seat {
        let mut rooms = self.rooms.borrow_mut();
        let room = rooms.iter_mut().find(|r| r.name == name);
        match (role, room) {
            (Role::Host, Some(room)) if room.host.is_some() => {
                pipe.refuse(4009);
                Seat::Refused
            }
            // The room was kept for its host, which is told who is there.
            (Role::Host, Some(room)) => {
                pipe.open.set(true);
                pipe.push(SocketEvent::Open);
                room.host = Some(Rc::clone(pipe));
                for (peer, _) in &room.guests {
                    room.tell_host("peer-joined", *peer);
                }
                Seat::Host
            }
            (Role::Host, None) => {
                pipe.open.set(true);
                pipe.push(SocketEvent::Open);
                rooms.push(Room {
                    name: name.to_owned(),
                    host: Some(Rc::clone(pipe)),
                    ..Room::default()
                });
                Seat::Host
            }
            (Role::Guest, None) => {
                pipe.refuse(4004);
                Seat::Refused
            }
            (Role::Guest, Some(room)) if room.guests.len() >= MAX_ROOM_GUESTS => {
                pipe.refuse(4029);
                Seat::Refused
            }
            (Role::Guest, Some(room)) => {
                room.last_peer += 1;
                let peer = room.last_peer;
                pipe.open.set(true);
                pipe.push(SocketEvent::Open);
                room.guests.push((peer, Rc::clone(pipe)));
                room.tell_host("peer-joined", peer);
                Seat::Guest(peer)
            }
        }
    }
}

impl WebSocket for Socket {
    fn is_open(&self) -> bool {
        self.pipe.open.get()
    }

    fn send_text(&self, data: &str) -> Result<(), SendError> {
        if !self.is_open() {
            return Err(SendError);
        }
        if data == r#"{"t":"ping"}"# {
            self.pipe
                .push(SocketEvent::Text(r#"{"t":"pong"}"#.to_owned()));
        }
        Ok(())
    }

    fn send_binary(&self, data: &[u8]) -> Result<(), SendError> {
        if !self.is_open() {
            return Err(SendError);
        }
        let Some((target, sealed)) = unpack_envelope(data) else {
            return Ok(());
        };
        let rooms = self.relay.rooms.borrow();
        let Some(room) = rooms.iter().find(|r| r.name == self.room) else {
            return Ok(());
        };
        match self.seat {
            Seat::Host => {
                for (peer, guest) in &room.guests {
                    if target == 0 || target == *peer {
                        guest.push(SocketEvent::Binary(pack_envelope(0, sealed)));
                    }
                }
            }
            // The sender's id replaces whatever target a guest wrote.
            Seat::Guest(peer) => {
                if let Some(host) = &room.host {
                    host.push(SocketEvent::Binary(pack_envelope(peer, sealed)));
                }
            }
            Seat::Refused => {}
        }
        Ok(())
    }

    fn close(&self, _code: u16) {
        if !self.pipe.open.replace(false) {
            return;
        }
        let mut rooms = self.relay.rooms.borrow_mut();
        let Some(index) = rooms.iter().position(|r| r.name == self.room) else {
            return;
        };
        match self.seat {
            Seat::Host => {
                for (_, guest) in rooms.remove(index).guests {
                    guest.push(SocketEvent::Text(r#"{"t":"room-closed"}"#.to_owned()));
                    guest.open.set(false);
                    guest.close(4001);
                }
            }
            Seat::Guest(peer) => {
                let room = &mut rooms[index];
                room.guests.retain(|(p, _)| *p != peer);
                room.tell_host("peer-left", peer);
            }
            Seat::Refused => {}
        }
    }

    fn poll(&self) -> Option<SocketEvent> {
        let event = self.pipe.events.borrow_mut().pop_front();
        if matches!(event, Some(SocketEvent::Close { .. })) {
            self.pipe.open.set(false);
        }
        event
    }
}
