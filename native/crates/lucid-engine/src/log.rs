// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Writing to standard output and standard error without ever waiting for whoever reads them.
//!
//! Each stream has a thread that writes and a bounded queue in front of it. When nobody reads, the queue fills up and
//! lines are left out; how many is said as soon as there is room again.

use std::fmt;
use std::io::{self, Write};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::Duration;

const QUEUE: usize = 256;
/// How long the end of the program waits for the last lines of one stream.
const LAST_LINES: Duration = Duration::from_millis(500);

enum Item {
    Text(Vec<u8>),
    /// Everything before it has been written.
    Mark(SyncSender<()>),
}

struct Writer {
    queue: SyncSender<Item>,
    left_out: AtomicUsize,
}

static STDOUT: LazyLock<Writer> = LazyLock::new(|| Writer::start(io::stdout));
static STDERR: LazyLock<Writer> = LazyLock::new(|| Writer::start(io::stderr));

impl Writer {
    fn start<W: Write + 'static>(stream: fn() -> W) -> Self {
        let (queue, items) = sync_channel(QUEUE);
        std::thread::spawn(move || {
            for item in items {
                match item {
                    // A closed stream must not end the front door.
                    Item::Text(text) => {
                        let mut stream = stream();
                        let _ = stream.write_all(&text).and_then(|()| stream.flush());
                    }
                    Item::Mark(reached) => {
                        let _ = reached.send(());
                    }
                }
            }
        });
        Self {
            queue,
            left_out: AtomicUsize::new(0),
        }
    }

    fn write(&self, text: Vec<u8>) {
        let left_out = self.left_out.swap(0, Ordering::Relaxed);
        if left_out > 0 {
            let note =
                format!("[front-door] {left_out} lines were left out here: nobody read them\n");
            if self.queue.try_send(Item::Text(note.into())).is_err() {
                self.left_out.fetch_add(left_out + 1, Ordering::Relaxed);
                return;
            }
        }
        if self.queue.try_send(Item::Text(text)).is_err() {
            self.left_out.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn finish(&self) {
        let (reached, mark) = sync_channel(1);
        if self.queue.try_send(Item::Mark(reached)).is_ok() {
            let _ = mark.recv_timeout(LAST_LINES);
        }
    }
}

/// One line on stderr, which the program that started the front door collects. Whatever `line` holds, it stays one
/// line: a line break in it goes out as a space.
pub fn log(line: fmt::Arguments<'_>) {
    let line = line.to_string().replace(['\n', '\r'], " ");
    STDERR.write(format!("[front-door] {line}\n").into());
}

/// One line that the app shows to its user (`front_door::for_the_user` in `lucid-shell`).
pub(crate) fn tell(text: &str) {
    log(format_args!(
        "for the user: {}",
        text.replace(['\r', '\n'], " ")
    ));
}

/// Output of the engine, passed on as it is.
pub(crate) fn pass_on(text: Vec<u8>) {
    STDOUT.write(text);
}

/// Gives the last lines a moment to go out. Call it once, at the end of the program.
pub fn finish() {
    STDERR.finish();
    STDOUT.finish();
}
