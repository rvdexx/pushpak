use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crate::tmux;

pub struct Seen {
    pub live: Option<HashSet<String>>,
    pub preview: Option<(String, String)>,
}

pub struct Watcher {
    target: Sender<Option<String>>,
    seen: Receiver<Seen>,
}

impl Watcher {
    pub fn start(every: Duration, preview_lines: usize) -> Self {
        let (target_tx, target_rx) = mpsc::channel();
        let (seen_tx, seen_rx) = mpsc::channel();
        thread::spawn(move || watch(&target_rx, &seen_tx, every, preview_lines));
        Self {
            target: target_tx,
            seen: seen_rx,
        }
    }

    pub fn follow(&self, window: Option<String>) {
        let _ = self.target.send(window);
    }

    pub fn latest(&self) -> Vec<Seen> {
        self.seen.try_iter().collect()
    }
}

fn watch(
    target_rx: &Receiver<Option<String>>,
    seen_tx: &Sender<Seen>,
    every: Duration,
    preview_lines: usize,
) {
    let mut target: Option<String> = None;
    let mut next_full_check = Instant::now();
    loop {
        let wait = next_full_check.saturating_duration_since(Instant::now());
        let full_check = match target_rx.recv_timeout(wait) {
            Ok(window) => {
                target = target_rx.try_iter().last().unwrap_or(window);
                false
            }
            Err(RecvTimeoutError::Timeout) => true,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let live = if full_check {
            next_full_check = Instant::now() + every;
            tmux::live_sessions().ok()
        } else {
            None
        };
        let preview = target.as_ref().map(|window| {
            (
                window.clone(),
                tmux::capture(window, preview_lines).unwrap_or_default(),
            )
        });
        if live.is_none() && preview.is_none() {
            continue;
        }
        if seen_tx.send(Seen { live, preview }).is_err() {
            return;
        }
    }
}
