// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Input in its order, where the page is asked before some of it. An answer may never come: a page that is being replaced
//! gives none. So a question has a time limit and ends with its page, and the input behind it then ends too.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long the page may take. Well below what a command has (`limit` in `lucid-app/src/agent_browser.rs`).
const LIMIT: Duration = Duration::from_secs(2);
const LATE: &str = "the page did not answer in time";

/// Input that waits: it is done, or it is told why not.
type Job = Box<dyn FnOnce(Result<(), String>)>;
/// What follows on the page's answer.
type Then = Box<dyn FnOnce(Result<Value, String>)>;

struct Question {
    n: u64,
    until: Instant,
    /// None while it runs.
    then: Option<Then>,
}

/// The question that is open, and the input behind it.
#[derive(Default)]
pub(super) struct Turns {
    asked: Cell<u64>,
    question: RefCell<Option<Question>>,
    waiting: RefCell<VecDeque<Job>>,
}

impl Turns {
    /// Does `job` after all input before it.
    pub(super) fn in_turn(&self, job: impl FnOnce(Result<(), String>) + 'static) {
        if self.question.borrow().is_some() {
            self.waiting.borrow_mut().push_back(Box::new(job));
        } else {
            job(Ok(()));
        }
    }

    /// Opens a question. The page's answer goes to what this gives back, and from there to `then`, unless the question
    /// has ended by then. Input that comes meanwhile waits.
    pub(super) fn ask(self: &Rc<Self>, then: impl FnOnce(Result<Value, String>) + 'static) -> Then {
        let n = self.asked.get() + 1;
        self.asked.set(n);
        self.question.replace(Some(Question {
            n,
            until: Instant::now() + LIMIT,
            then: Some(Box::new(then)),
        }));
        // Weak, because the page may keep it for good.
        let turns = Rc::downgrade(self);
        Box::new(move |found| {
            if let Some(turns) = turns.upgrade() {
                turns.answered(n, found);
            }
        })
    }

    fn answered(&self, n: u64, found: Result<Value, String>) {
        let is_open = |q: &&mut Question| q.n == n;
        let mut question = self.question.borrow_mut();
        let then = question
            .as_mut()
            .filter(is_open)
            .and_then(|q| q.then.take());
        drop(question);
        let Some(then) = then else { return };
        then(found);
        self.question.borrow_mut().take_if(|q| q.n == n);
        while self.question.borrow().is_none() {
            // Not borrowed while the job runs: it may ask a question itself.
            let job = self.waiting.borrow_mut().pop_front();
            let Some(job) = job else { break };
            job(Ok(()));
        }
    }

    /// Ends a question whose time is over at `now`. To be called again and again.
    pub(super) fn look(&self, now: Instant) {
        let late = |q: &Question| q.then.is_some() && now >= q.until;
        if self.question.borrow().as_ref().is_some_and(late) {
            self.end(LATE);
        }
    }

    /// Ends the question and all input behind it: nothing of it is done.
    pub(super) fn end(&self, why: &str) {
        let (question, waiting) = self.take();
        if let Some(then) = question.and_then(|q| q.then) {
            then(Err(why.to_owned()));
        }
        for job in waiting {
            job(Err(why.to_owned()));
        }
    }

    /// Lets go of everything unanswered, for a window that is gone: what waits holds the page.
    pub(super) fn forget(&self) {
        drop(self.take());
    }

    fn take(&self) -> (Option<Question>, VecDeque<Job>) {
        (self.question.take(), self.waiting.take())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    type Log = Rc<RefCell<Vec<String>>>;

    fn job(log: &Log, name: &'static str) -> impl FnOnce(Result<(), String>) + 'static {
        let log = Rc::clone(log);
        move |go| {
            log.borrow_mut().push(match go {
                Ok(()) => name.to_owned(),
                Err(why) => format!("{name}: {why}"),
            });
        }
    }

    fn then(log: &Log, name: &'static str) -> impl FnOnce(Result<Value, String>) + 'static {
        let job = job(log, name);
        move |found| job(found.map(|_| ()))
    }

    #[test]
    fn input_waits_for_the_answer_and_keeps_its_order() {
        let (turns, log) = (Rc::<Turns>::default(), Log::default());
        turns.in_turn(job(&log, "move"));
        let answer = turns.ask(then(&log, "press"));
        // One of those that wait asks a question itself: what is behind it waits on.
        let (inner, asks, noted) = (
            Rc::<RefCell<Option<Then>>>::default(),
            Rc::clone(&turns),
            Rc::clone(&log),
        );
        let kept = Rc::clone(&inner);
        turns.in_turn(move |_| {
            kept.replace(Some(asks.ask(then(&noted, "second press"))));
        });
        turns.in_turn(job(&log, "key"));
        assert_eq!(*log.borrow(), ["move"]);
        answer(Ok(Value::Null));
        assert_eq!(*log.borrow(), ["move", "press"]);
        let answer = inner.take().expect("asked");
        answer(Ok(json!("drag")));
        assert_eq!(*log.borrow(), ["move", "press", "second press", "key"]);
    }

    #[test]
    fn without_an_answer_the_input_ends_and_later_input_goes_on() {
        let (turns, log) = (Rc::<Turns>::default(), Log::default());
        let late = turns.ask(then(&log, "press"));
        turns.in_turn(job(&log, "key"));
        turns.look(Instant::now());
        assert!(log.borrow().is_empty(), "its time is not over");
        turns.look(Instant::now() + LIMIT);
        let ended = [format!("press: {LATE}"), format!("key: {LATE}")];
        assert_eq!(*log.borrow(), ended);

        turns.in_turn(job(&log, "next"));
        assert_eq!(log.borrow().last().map(String::as_str), Some("next"));
        // The late answer is not taken for that of the next question.
        let answer = turns.ask(then(&log, "press again"));
        turns.in_turn(job(&log, "key again"));
        late(Ok(Value::Null));
        assert_eq!(log.borrow().len(), 3);
        answer(Ok(Value::Null));
        assert_eq!(log.borrow()[3..], ["press again", "key again"]);
    }

    #[test]
    fn a_new_page_gets_nothing_that_was_meant_for_the_old_one() {
        let (turns, log) = (Rc::<Turns>::default(), Log::default());
        let answer = turns.ask(then(&log, "press"));
        turns.in_turn(job(&log, "key"));
        turns.end("new page");
        answer(Ok(Value::Null));
        assert_eq!(*log.borrow(), ["press: new page", "key: new page"]);
        // While the answered press runs, the page can change too.
        let (during, noted) = (Rc::clone(&turns), Rc::clone(&log));
        let answer = turns.ask(move |_| {
            during.end("gone on");
            noted.borrow_mut().push("pressed".to_owned());
        });
        turns.in_turn(job(&log, "key"));
        answer(Ok(Value::Null));
        turns.in_turn(job(&log, "next"));
        assert_eq!(log.borrow()[2..], ["key: gone on", "pressed", "next"]);
    }

    #[test]
    fn a_window_that_is_gone_is_held_by_nothing_that_waits() {
        let (turns, page) = (Rc::<Turns>::default(), Rc::new(()));
        // As the macOS window does: what waits holds the view and the queue itself.
        let held = (Rc::clone(&turns), Rc::clone(&page));
        let answer = turns.ask(move |_| drop(held));
        let held = (Rc::clone(&turns), Rc::clone(&page));
        turns.in_turn(move |_| drop(held));
        turns.forget();
        assert_eq!((Rc::strong_count(&page), Rc::strong_count(&turns)), (1, 1));
        answer(Ok(Value::Null));
    }
}
