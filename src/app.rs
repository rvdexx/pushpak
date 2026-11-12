use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::AddAssign;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Datelike, Local, Timelike, Utc, Weekday};
use serde_json::Value;

use crate::apps::{self, AppState, ExternalApp};
use crate::boards::{self, Board, MAIN_BOARD};
use crate::collector::{self, CardUpdate, Collected, OwnDraft, UNREADABLE_NOTE};
use crate::config::{Config, OpenIn, WorkHours};
use crate::filter::{self, CardFilter};
use crate::gate::{self, GateDecision};
use crate::launcher;
use crate::model::{Approval, Autonomy, Card, CardKind, CardState, Event, OWN_SOURCE, WorkItem};
use crate::outbox;
use crate::paths::Paths;
use crate::protocol::{GateVerdict, Request, Response, WorkerState};
use crate::server::Incoming;
use crate::sources::{self, GmailReader, Health, SOURCES, Source};
use crate::store::{MergeReport, Store};
use crate::tmux;
use crate::watch::Watcher;
use std::cell::{Cell, RefCell};

mod account_switch;
mod restart;
mod web_actions;

use account_switch::{ACTIVE_ACCOUNT_SETTING, cswap_binary};
pub use account_switch::{AccountState, saved_run_as};
pub use restart::interrupted_hint;

const AUTONOMY_SETTING: &str = "global_autonomy";
const LAST_REFRESH_SETTING: &str = "last_refresh";
const ACTIVE_BOARD_SETTING: &str = "board:active";
const WINDOW_START_GRACE: Duration = Duration::from_secs(15);
const BOARD_SETTING_PREFIX: &str = "board:";
const WINDOW_CHECK_EVERY: Duration = Duration::from_secs(2);
const BANNER_FOR: Duration = Duration::from_secs(8);
const PREVIEW_LINES: usize = 20;
const OWN_TITLE_LIMIT: usize = 60;
const DRAFTING_STEP: &str = "drafting the prompt";
const EVENT_TEXT_LIMIT: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Board,
    Approvals,
    Help,
    Settings,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoardCounts {
    pub cards: usize,
    pub live: usize,
    pub needs_you: usize,
    pub approvals: usize,
}

#[derive(Default)]
pub struct RefreshStatus {
    pub running: bool,
    pub running_board: Option<String>,
    pub queue: VecDeque<String>,
    pub last_at: HashMap<String, DateTime<Local>>,
    pub last_cost_usd: Option<f64>,
    pub last_seconds: Option<u64>,
    pub last_error: Option<String>,
}

pub struct App {
    pub cfg: Config,
    pub paths: Paths,
    pub store: Store,
    pub exe: PathBuf,
    pub cards: Vec<Card>,
    pub selected: usize,
    pub visible: Vec<usize>,
    pub quick_filter: String,
    selection_by_board: HashMap<String, String>,
    pub view: View,
    pub approvals: Vec<Approval>,
    pub approval_selected: usize,
    pub global_autonomy: Autonomy,
    pub boards: Vec<Board>,
    pub active_board: String,
    board_autonomy: HashMap<String, Autonomy>,
    pub refresh: RefreshStatus,
    pub preview: String,
    pub selected_events: Vec<Event>,
    banner: Option<(String, Instant)>,
    gate_replies: HashMap<String, Sender<Response>>,
    collect_rx: Option<Receiver<Result<Collected>>>,
    watcher: Option<Watcher>,
    followed: Option<String>,
    previews: HashMap<String, String>,
    missing_once: HashSet<String>,
    started_windows: HashMap<String, Instant>,
    tmux_enabled: bool,
    attach_request: Option<String>,
    drafts_tx: Sender<DraftDone>,
    drafts_rx: Receiver<DraftDone>,
    drafting: HashSet<String>,
    pub source_health: HashMap<Source, Health>,
    pub checking: HashSet<Source>,
    checks_tx: Sender<(Source, Health)>,
    checks_rx: Receiver<(Source, Health)>,
    gmail_reader: Cell<Option<GmailReader>>,
    slack_token: Cell<Option<bool>>,
    pub accounts: AccountState,
    app_states: RefCell<HashMap<&'static str, AppState>>,
    pub web: Option<std::sync::Arc<crate::web::Hub>>,
    pub pusher: Option<crate::web::push::Pusher>,
    pub interrupted: usize,
    boot_time: Option<DateTime<Utc>>,
}

struct DraftDone {
    card_id: String,
    start: bool,
    result: Result<OwnDraft>,
}

impl App {
    pub fn new(
        cfg: Config,
        paths: Paths,
        store: Store,
        exe: PathBuf,
        tmux_enabled: bool,
    ) -> Result<Self> {
        let expired = store.expire_pending_approvals()?;
        let global_autonomy = store
            .setting(AUTONOMY_SETTING)?
            .as_deref()
            .and_then(Autonomy::parse)
            .unwrap_or(cfg.autonomy);
        let boards = boards::resolve(&cfg);
        let mut last_at = HashMap::new();
        let mut board_autonomy = HashMap::new();
        for board in &boards {
            let stamp = store
                .setting(&last_refresh_setting(&board.key))?
                .and_then(|raw| DateTime::parse_from_rfc3339(&raw).ok())
                .map(|t| t.with_timezone(&Local));
            if let Some(stamp) = stamp {
                last_at.insert(board.key.clone(), stamp);
            }
            if let Some(mode) = store
                .setting(&board_setting(&board.key, "autonomy"))?
                .as_deref()
                .and_then(Autonomy::parse)
            {
                board_autonomy.insert(board.key.clone(), mode);
            }
        }
        let active_board = store
            .setting(ACTIVE_BOARD_SETTING)?
            .filter(|key| boards::exists(&boards, key))
            .unwrap_or_else(|| MAIN_BOARD.to_string());
        let (drafts_tx, drafts_rx) = mpsc::channel();
        let (checks_tx, checks_rx) = mpsc::channel();
        let source_health = SOURCES
            .into_iter()
            .filter_map(|source| sources::load_health(&store, source).map(|h| (source, h)))
            .collect();
        let saved_account = store
            .setting(ACTIVE_ACCOUNT_SETTING)?
            .filter(|email| !email.is_empty());
        let runner = cfg
            .accounts
            .enabled
            .then(|| crate::apps::locate(&cswap_binary(&cfg)))
            .flatten();
        let accounts = AccountState::new(saved_account, runner);
        let mut app = Self {
            cfg,
            paths,
            store,
            exe,
            cards: Vec::new(),
            selected: 0,
            view: View::Board,
            approvals: Vec::new(),
            approval_selected: 0,
            global_autonomy,
            boards,
            active_board,
            board_autonomy,
            visible: Vec::new(),
            quick_filter: String::new(),
            selection_by_board: HashMap::new(),
            refresh: RefreshStatus {
                last_at,
                ..Default::default()
            },
            preview: String::new(),
            selected_events: Vec::new(),
            banner: None,
            gate_replies: HashMap::new(),
            collect_rx: None,
            watcher: tmux_enabled.then(|| Watcher::start(WINDOW_CHECK_EVERY, PREVIEW_LINES)),
            followed: None,
            previews: HashMap::new(),
            missing_once: HashSet::new(),
            started_windows: HashMap::new(),
            tmux_enabled,
            attach_request: None,
            drafts_tx,
            drafts_rx,
            drafting: HashSet::new(),
            source_health,
            checking: HashSet::new(),
            checks_tx,
            checks_rx,
            gmail_reader: Cell::new(None),
            slack_token: Cell::new(None),
            accounts,
            app_states: RefCell::new(HashMap::new()),
            web: None,
            pusher: None,
            interrupted: 0,
            boot_time: crate::boot::boot_time(),
        };
        app.sync_run_as();
        if expired > 0 {
            app.say(format!("{expired} approvals from the last run expired; those workers fell back to their own prompt"));
        }
        app.replay_outbox()?;
        app.reload()?;
        app.follow_selected();
        Ok(app)
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.banner = Some((text.into(), Instant::now()));
    }

    pub fn banner(&self) -> Option<&str> {
        self.banner
            .as_ref()
            .filter(|(_, at)| at.elapsed() < BANNER_FOR)
            .map(|(text, _)| text.as_str())
    }

    pub fn reload(&mut self) -> Result<()> {
        let selected_id = self.selected_card().map(|c| c.id.clone());
        let mut cards = self.store.cards()?;
        cards.sort_by_key(|c| (board_position(c.state), c.rank));
        self.cards = cards;
        self.visible = self.visible_indexes();
        self.selected = selected_id
            .and_then(|id| self.position_of(&id))
            .or_else(|| self.remembered_selection())
            .or_else(|| self.visible.first().copied())
            .unwrap_or(0);
        self.approvals = self.store.pending_approvals()?;
        self.interrupted = self.waiting_after_restart()?;
        self.approval_selected = self
            .approval_selected
            .min(self.approvals.len().saturating_sub(1));
        self.selected_events = match self.selected_card() {
            Some(card) => self.store.events(&card.id, 12)?,
            None => Vec::new(),
        };
        Ok(())
    }

    pub fn selected_card(&self) -> Option<&Card> {
        if !self.visible.contains(&self.selected) {
            return None;
        }
        self.cards.get(self.selected)
    }

    pub fn select_card_by_id(&mut self, id: &str) {
        let Some(board) = self
            .cards
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.board_key().to_string())
        else {
            return;
        };
        if board != self.active_board {
            self.remember_selection();
            self.active_board = board;
            let _ = self
                .store
                .set_setting(ACTIVE_BOARD_SETTING, &self.active_board);
            self.visible = self.visible_indexes();
        }
        if let Some(index) = self.position_of(id) {
            self.selected = index;
        }
    }

    fn visible_indexes(&self) -> Vec<usize> {
        let saved = CardFilter::parse(&self.active().filter);
        let quick = CardFilter::parse(&self.quick_filter);
        self.cards
            .iter()
            .enumerate()
            .filter(|(_, card)| card.board_key() == self.active_board)
            .filter(|(_, card)| filter::matches_both(&saved, &quick, card))
            .map(|(index, _)| index)
            .collect()
    }

    pub fn is_filtered(&self) -> bool {
        !CardFilter::parse(&self.quick_filter).is_empty()
            || !CardFilter::parse(&self.active().filter).is_empty()
    }

    pub fn set_quick_filter(&mut self, text: &str) -> Result<()> {
        if self.quick_filter == text {
            return Ok(());
        }
        self.quick_filter = text.to_string();
        self.visible = self.visible_indexes();
        if !self.visible.contains(&self.selected)
            && let Some(first) = self.visible.first()
        {
            self.selected = *first;
        }
        self.reload()?;
        self.follow_selected();
        Ok(())
    }

    pub fn hidden_in(&self, column: crate::board::Column) -> usize {
        let on_board = self
            .cards
            .iter()
            .filter(|c| c.board_key() == self.active_board)
            .filter(|c| crate::board::Column::of(c.state) == column)
            .count();
        let shown = self
            .visible
            .iter()
            .filter(|index| crate::board::Column::of(self.cards[**index].state) == column)
            .count();
        on_board - shown
    }

    fn position_of(&self, id: &str) -> Option<usize> {
        self.visible
            .iter()
            .copied()
            .find(|index| self.cards[*index].id == id)
    }

    fn remembered_selection(&self) -> Option<usize> {
        let id = self.selection_by_board.get(&self.active_board)?;
        self.position_of(id)
    }

    fn remember_selection(&mut self) {
        if let Some(id) = self.selected_card().map(|c| c.id.clone()) {
            self.selection_by_board
                .insert(self.active_board.clone(), id);
        }
    }

    pub fn switch_board(&mut self, key: &str) -> Result<()> {
        if !boards::exists(&self.boards, key) || key == self.active_board {
            return Ok(());
        }
        self.remember_selection();
        self.active_board = key.to_string();
        self.quick_filter.clear();
        self.store.set_setting(ACTIVE_BOARD_SETTING, key)?;
        self.visible = self.visible_indexes();
        self.selected = self
            .remembered_selection()
            .or_else(|| self.visible.first().copied())
            .unwrap_or(0);
        self.reload()?;
        self.follow_selected();
        Ok(())
    }

    pub fn step_board(&mut self, delta: isize) -> Result<()> {
        let count = self.boards.len() as isize;
        if count < 2 {
            return Ok(());
        }
        let current = self
            .boards
            .iter()
            .position(|b| b.key == self.active_board)
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(count) as usize;
        let key = self.boards[next].key.clone();
        self.switch_board(&key)
    }

    pub fn switch_board_at(&mut self, position: usize) -> Result<()> {
        match self.boards.get(position).map(|b| b.key.clone()) {
            Some(key) => self.switch_board(&key),
            None => Ok(()),
        }
    }

    pub fn move_selection(&mut self, delta: isize) -> Result<()> {
        if self.view == View::Approvals {
            self.approval_selected =
                step_index(self.approval_selected, delta, self.approvals.len());
        } else {
            let at = self
                .visible
                .iter()
                .position(|index| *index == self.selected)
                .unwrap_or(0);
            if let Some(index) = self.visible.get(step_index(at, delta, self.visible.len())) {
                self.selected = *index;
            }
            self.see_selected()?;
        }
        self.reload()?;
        self.follow_selected();
        Ok(())
    }

    pub fn select_index(&mut self, index: usize) -> Result<()> {
        if self.visible.contains(&index) {
            self.selected = index;
        }
        self.see_selected()?;
        self.reload()?;
        self.follow_selected();
        Ok(())
    }

    fn see_selected(&mut self) -> Result<()> {
        if let Some(card) = self.selected_card()
            && card.moved_at.is_some()
        {
            self.store.mark_seen(&card.id)?;
        }
        Ok(())
    }

    pub fn live_workers(&self) -> usize {
        self.cards
            .iter()
            .filter(|c| c.state.has_live_worker())
            .count()
    }

    pub fn handle(&mut self, incoming: Incoming) -> Result<()> {
        match incoming {
            Incoming::Notice(request) => self.apply_notice(request)?,
            Incoming::Gate { request, reply } => self.apply_gate(request, reply)?,
            Incoming::Web { command, reply } => {
                let answer = self.run_web(command);
                let _ = reply.send(answer);
            }
        }
        self.reload()?;
        self.publish_web();
        Ok(())
    }

    pub fn replay_outbox(&mut self) -> Result<usize> {
        let saved = outbox::drain(&self.paths.outbox)?;
        if saved.is_empty() {
            return Ok(0);
        }
        let mut first_at: BTreeMap<String, (DateTime<Local>, usize)> = BTreeMap::new();
        for item in &saved {
            first_at
                .entry(item.request.card_id().to_string())
                .and_modify(|(_, count)| count.add_assign(1))
                .or_insert((item.at, 1));
        }
        for item in saved.iter().cloned() {
            self.apply_notice(item.request)?;
        }
        for (card_id, (at, count)) in &first_at {
            if self.store.card(card_id)?.is_some() {
                self.store.add_event(
                    card_id,
                    "outbox",
                    &format!(
                        "{count} reports above were sent while the board was closed, from {}",
                        at.format("%H:%M")
                    ),
                )?;
            }
        }
        self.say(format!(
            "Caught up on {} worker reports sent while the board was closed",
            saved.len()
        ));
        Ok(saved.len())
    }

    pub fn apply_notice(&mut self, request: Request) -> Result<()> {
        let Some(card) = self.store.card(request.card_id())? else {
            return Ok(());
        };
        let id = card.id.clone();
        match request {
            Request::Status {
                state, step, note, ..
            } => {
                let detail = [step.as_deref(), note.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" — ");
                match state {
                    WorkerState::Working => {
                        self.store.set_state(&id, CardState::Running)?;
                        if step.is_some() {
                            self.store.set_step(&id, step.as_deref())?;
                        }
                    }
                    WorkerState::Blocked => {
                        self.store.set_state(&id, CardState::NeedsYou)?;
                        self.store
                            .set_step(&id, Some(step.as_deref().unwrap_or("blocked")))?;
                        self.say(format!(
                            "{} needs you: {}",
                            card.title,
                            note.as_deref().unwrap_or("")
                        ));
                    }
                    WorkerState::Done => {
                        self.store.set_state(&id, CardState::Review)?;
                        self.store.set_step(&id, Some("done, check the result"))?;
                        self.say(format!("{} reports done", card.title));
                    }
                }
                self.store
                    .add_event(&id, &format!("{state:?}").to_lowercase(), &clip(&detail))?;
            }
            Request::Link { kind, url, .. } => {
                self.store
                    .add_event(&id, "link", &format!("{kind}: {url}"))?
            }
            Request::Hook { event, payload, .. } => self.apply_hook(&card, &event, &payload)?,
            Request::Gate { .. } => {}
        }
        Ok(())
    }

    fn apply_hook(&mut self, card: &Card, event: &str, payload: &Value) -> Result<()> {
        let id = card.id.as_str();
        let text = |key: &str| payload.get(key).and_then(Value::as_str).map(str::to_string);
        match event {
            "SessionStart" => {
                if !matches!(card.state, CardState::Review | CardState::Done) {
                    self.store.set_state(id, CardState::Running)?;
                }
                self.store.add_event(id, "hook", "session started")?;
            }
            "UserPromptSubmit" => {
                if self.store.pending_approval_count(id)? == 0 && card.state != CardState::Done {
                    self.store.set_state(id, CardState::Running)?;
                    self.store.set_step(id, Some("following your message"))?;
                }
                self.store
                    .add_event(id, "you", &clip(&text("prompt").unwrap_or_default()))?;
            }
            "Notification" => {
                let message = text("message").unwrap_or_else(|| "waiting for you".into());
                if card.state.has_live_worker() {
                    self.store.set_state(id, CardState::NeedsYou)?;
                    self.store.set_step(id, Some(&clip(&message)))?;
                }
                self.store.add_event(id, "notice", &clip(&message))?;
            }
            "Stop" => {
                if card.state == CardState::Running {
                    self.store.set_state(id, CardState::NeedsYou)?;
                    self.store
                        .set_step(id, Some("turn finished, waiting for you"))?;
                }
                let last = text("last_assistant_message").unwrap_or_else(|| "turn finished".into());
                self.store.add_event(id, "stop", &clip(&last))?;
            }
            "SessionEnd" => {
                let reason = text("reason").unwrap_or_default();
                if card.state.has_live_worker()
                    && restart::ended_by_shutdown(&reason)
                    && self.cut_off_by_restart(card)?
                {
                    self.record_restart_stop(card)?;
                    self.after_restart_stops(1)?;
                    return self.after_worker_left();
                }
                if card.state.has_live_worker() || card.state == CardState::Queued {
                    self.store.set_state(id, CardState::Stopped)?;
                }
                self.store.add_event(id, "hook", "session ended")?;
                self.after_worker_left()?;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn apply_gate(&mut self, request: Request, reply: Sender<Response>) -> Result<()> {
        let Request::Gate {
            card_id,
            tool_name,
            tool_input,
        } = request
        else {
            let _ = reply.send(Response::Error {
                message: "not a gate request".into(),
            });
            return Ok(());
        };
        let Some(card) = self.store.card(&card_id)? else {
            let _ = reply.send(pass());
            return Ok(());
        };
        let autonomy = self.card_autonomy(&card);
        match gate::decide(&self.cfg.outward, autonomy, &tool_name, &tool_input) {
            GateDecision::Allow => {
                if card.state == CardState::NeedsYou
                    && self.store.pending_approval_count(&card_id)? == 0
                {
                    self.store.set_state(&card_id, CardState::Running)?;
                }
                let _ = reply.send(pass());
            }
            GateDecision::AskUser => {
                let approval = Approval {
                    id: uuid::Uuid::new_v4().to_string(),
                    card_id: card_id.clone(),
                    tool: tool_name.clone(),
                    input: serde_json::to_string_pretty(&tool_input)?,
                    created_at: Local::now().to_rfc3339(),
                };
                self.store.insert_approval(&approval)?;
                self.store.set_state(&card_id, CardState::NeedsYou)?;
                self.store.set_step(
                    &card_id,
                    Some(&format!("approve {}", short_tool(&tool_name))),
                )?;
                self.store.add_event(
                    &card_id,
                    "approval",
                    &format!("waiting for approval: {tool_name}"),
                )?;
                self.gate_replies.insert(approval.id.clone(), reply);
                self.say(format!(
                    "{} wants to run {} — press a",
                    card.title,
                    short_tool(&tool_name)
                ));
            }
        }
        Ok(())
    }

    pub fn decide(
        &mut self,
        approval_id: &str,
        allowed: bool,
        note: &str,
        updated_input: Option<Value>,
    ) -> Result<()> {
        let Some(approval) = self.approvals.iter().find(|a| a.id == approval_id).cloned() else {
            return Ok(());
        };
        self.store.decide_approval(approval_id, allowed, note)?;
        let verdict = if allowed {
            GateVerdict::Allow
        } else {
            GateVerdict::Deny
        };
        let reason = match (allowed, note.is_empty()) {
            (true, true) => "Approved by the user in pushpak.".to_string(),
            (true, false) => format!("Approved by the user in pushpak: {note}"),
            (false, true) => {
                "Denied by the user in pushpak. Ask what to change, or draft it differently."
                    .to_string()
            }
            (false, false) => format!("Denied by the user in pushpak: {note}"),
        };
        let delivered = self
            .gate_replies
            .remove(approval_id)
            .map(|reply| {
                reply
                    .send(Response::Gate {
                        verdict,
                        reason,
                        updated_input,
                    })
                    .is_ok()
            })
            .unwrap_or(false);
        let outcome = if allowed { "approved" } else { "denied" };
        self.store.add_event(
            &approval.card_id,
            "approval",
            &format!("{outcome} {}", approval.tool),
        )?;
        if self.store.pending_approval_count(&approval.card_id)? == 0 {
            self.store
                .set_state(&approval.card_id, CardState::Running)?;
            self.store.mark_seen(&approval.card_id)?;
            self.store.set_step(
                &approval.card_id,
                Some(if allowed {
                    "continuing after approval"
                } else {
                    "revising after denial"
                }),
            )?;
        }
        if !delivered {
            self.say("That worker stopped waiting; answer it in its window");
        }
        self.reload()
    }

    pub fn set_global_autonomy(&mut self, autonomy: Autonomy) -> Result<()> {
        self.global_autonomy = autonomy;
        self.store.set_setting(AUTONOMY_SETTING, autonomy.as_str())
    }

    pub fn app_state(&self, external: &dyn ExternalApp) -> AppState {
        if let Some(state) = self.app_states.borrow().get(external.key()) {
            return state.clone();
        }
        let binary = (external.key() == apps::CLAUDE_SWAP.key()).then(|| cswap_binary(&self.cfg));
        let state = apps::detect(external, binary.as_deref());
        self.app_states
            .borrow_mut()
            .insert(external.key(), state.clone());
        state
    }

    pub fn forget_app_state(&mut self, key: &str) {
        self.app_states.borrow_mut().remove(key);
        if key == apps::CLAUDE_SWAP.key() {
            self.forget_cswap();
            self.poll_accounts();
        }
    }

    pub(crate) fn remember_app_state(&self, key: &'static str, state: AppState) {
        self.app_states.borrow_mut().insert(key, state);
    }

    pub fn apply_config(&mut self, cfg: Config) {
        self.cfg = cfg;
        self.boards = boards::resolve(&self.cfg);
        if !boards::exists(&self.boards, &self.active_board) {
            self.active_board = MAIN_BOARD.to_string();
        }
        self.visible = self.visible_indexes();
        self.sync_run_as();
    }

    pub fn active(&self) -> &Board {
        boards::find(&self.boards, &self.active_board)
    }

    pub fn board(&self, key: &str) -> &Board {
        boards::find(&self.boards, key)
    }

    pub fn board_autonomy(&self, key: &str) -> Autonomy {
        if key == MAIN_BOARD {
            return self.global_autonomy;
        }
        self.board_autonomy
            .get(key)
            .copied()
            .or(self.board(key).autonomy)
            .unwrap_or(self.global_autonomy)
    }

    pub fn card_autonomy(&self, card: &Card) -> Autonomy {
        card.effective_autonomy(self.board_autonomy(card.board_key()))
    }

    pub fn set_board_autonomy(&mut self, key: &str, autonomy: Autonomy) -> Result<()> {
        if key == MAIN_BOARD {
            return self.set_global_autonomy(autonomy);
        }
        self.board_autonomy.insert(key.to_string(), autonomy);
        self.store
            .set_setting(&board_setting(key, "autonomy"), autonomy.as_str())
    }

    pub fn toggle_board_autonomy(&mut self) -> Result<()> {
        let key = self.active_board.clone();
        let next = self.board_autonomy(&key).next();
        self.set_board_autonomy(&key, next)?;
        let name = self.board(&key).name.clone();
        self.say(if self.boards.len() > 1 {
            format!("{name} autonomy: {}", next.as_str())
        } else {
            format!("Global autonomy: {}", next.as_str())
        });
        Ok(())
    }

    pub fn toggle_card_autonomy(&mut self) -> Result<()> {
        let Some(card) = self.selected_card().cloned() else {
            return Ok(());
        };
        let inherited = self.board_autonomy(card.board_key());
        let next = match card.autonomy {
            None => Some(inherited.next()),
            Some(current) if current.next() != inherited => Some(current.next()),
            Some(_) => None,
        };
        self.store.set_autonomy(&card.id, next)?;
        self.say(match next {
            Some(a) => format!("{}: autonomy {} for this card", card.title, a.as_str()),
            None => format!("{}: follows its board's autonomy", card.title),
        });
        self.reload()
    }

    pub fn start_selected(&mut self) -> Result<()> {
        let Some(card) = self.selected_card().cloned() else {
            return Ok(());
        };
        if self.drafting.contains(&card.id) {
            self.say("Still drafting the prompt for this card. It starts by itself when the draft is ready.");
            return Ok(());
        }
        let id = card.id.clone();
        self.start_card(card)?;
        self.store.mark_seen(&id)?;
        self.reload()
    }

    fn start_card(&mut self, card: Card) -> Result<()> {
        if card.state.has_live_worker()
            || (card.state == CardState::Review && card.window.is_some())
        {
            return self.jump_to(&card);
        }
        if !card.state.can_start() {
            return Ok(());
        }
        if let Some(reason) = self.worker_limit_reached(card.board_key())? {
            self.store.set_state(&card.id, CardState::Queued)?;
            self.store
                .add_event(&card.id, "queue", &format!("queued: {reason}"))?;
            self.say(format!("Queued: {reason}"));
            return self.reload();
        }
        self.launch(&card)
    }

    fn launch(&mut self, card: &Card) -> Result<()> {
        let result = self.try_launch(card);
        if let Err(err) = &result {
            self.store.set_state(&card.id, CardState::Failed)?;
            self.store
                .add_event(&card.id, "error", &clip(&format!("{err:#}")))?;
            self.say(format!("Could not start {}: {err:#}", card.title));
        }
        self.reload()
    }

    fn try_launch(&mut self, card: &Card) -> Result<()> {
        if !self.tmux_enabled {
            anyhow::bail!("worker sessions are turned off in this run");
        }
        self.switch_if_near_limit();
        let plan = launcher::plan(card, &self.cfg, &self.paths);
        if tmux::live_sessions()?.contains(&plan.session_name) {
            return self.adopt_live_session(card, &plan.session_name);
        }
        launcher::write_files(
            &plan,
            card,
            &self.exe,
            &self.paths.socket,
            &self.paths.outbox,
        )?;
        launcher::prepare_cwd(&plan)?;
        let env = [
            ("PUSHPAK_CARD_ID", card.id.clone()),
            (
                "PUSHPAK_SOCKET",
                self.paths.socket.to_string_lossy().to_string(),
            ),
            (
                "PUSHPAK_OUTBOX",
                self.paths.outbox.to_string_lossy().to_string(),
            ),
        ];
        let window = tmux::new_session(&plan.session_name, &plan.cwd, &env, &plan.command)
            .context("start worker tmux session")?;
        self.started_windows.insert(window.clone(), Instant::now());
        self.store.set_runtime(
            &card.id,
            &plan.cwd.to_string_lossy(),
            &window,
            &plan.session_id,
        )?;
        self.store.set_account(&card.id, plan.account.as_deref())?;
        self.store.set_state(&card.id, CardState::Running)?;
        self.store.set_step(
            &card.id,
            Some(if plan.resume { "resuming" } else { "starting" }),
        )?;
        self.store.add_event(
            &card.id,
            "start",
            &format!(
                "{} in {}",
                if plan.resume { "resumed" } else { "started" },
                plan.cwd.display()
            ),
        )?;
        Ok(())
    }

    fn adopt_live_session(&mut self, card: &Card, session: &str) -> Result<()> {
        self.store.set_window(&card.id, Some(session))?;
        self.store.set_state(&card.id, CardState::Running)?;
        self.store.set_step(&card.id, Some("running"))?;
        self.store.add_event(
            &card.id,
            "start",
            "its worker session was still running, so the card follows it again",
        )?;
        self.started_windows
            .insert(session.to_string(), Instant::now());
        Ok(())
    }

    pub fn take_attach_request(&mut self) -> Option<String> {
        self.attach_request.take()
    }

    pub fn open_selected_in_new_window(&mut self) {
        let Some(card) = self.selected_card().cloned() else {
            return;
        };
        match &card.window {
            Some(session) if self.tmux_enabled => self.open_session(session, OpenIn::NewWindow),
            _ => self.say("No worker session for this card"),
        }
    }

    fn jump_to(&mut self, card: &Card) -> Result<()> {
        match &card.window {
            Some(session) if self.tmux_enabled => self.open_session(session, self.cfg.open_in),
            _ => self.say("No worker session for this card"),
        }
        Ok(())
    }

    fn open_session(&mut self, session: &str, open_in: OpenIn) {
        let alive = tmux::live_sessions()
            .map(|live| live.contains(session))
            .unwrap_or(false);
        if !alive {
            self.say("That worker session is gone; press s to restart the worker");
            return;
        }
        if tmux::inside_tmux() {
            if let Err(err) = tmux::switch_to(session) {
                self.say(format!("Could not switch to {session}: {err:#}"));
            }
            return;
        }
        let session = match tmux::attachable_session(session) {
            Ok(name) => name,
            Err(err) => {
                self.say(format!(
                    "Could not find the tmux session for {session}: {err:#}"
                ));
                return;
            }
        };
        if open_in == OpenIn::Board {
            self.attach_request = Some(session);
            return;
        }
        let session = session.as_str();
        let Some(mut command) = tmux::open_command(&self.cfg.open_command, session) else {
            self.say(format!(
                "open_command is empty; attach by hand: tmux attach -t {session}"
            ));
            return;
        };
        let opened = command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match opened {
            Ok(_) => self.say(format!("Opened {session} in a new window")),
            Err(err) => self.say(format!(
                "Could not open a window ({err}); attach by hand: tmux attach -t {session}"
            )),
        }
    }

    pub fn stop_selected(&mut self) -> Result<()> {
        let Some(card) = self.selected_card().cloned() else {
            return Ok(());
        };
        self.stop_card(&card)
    }

    fn stop_card(&mut self, card: &Card) -> Result<()> {
        if let Some(window) = &card.window
            && self.tmux_enabled
        {
            let _ = tmux::kill_session(window);
        }
        self.deny_all_for(&card.id, "The user stopped this worker.")?;
        if card.state.has_live_worker() || card.state == CardState::Queued {
            self.store.set_state(&card.id, CardState::Stopped)?;
            self.store
                .add_event(&card.id, "stop", "stopped by the user")?;
        }
        self.after_worker_left()?;
        self.reload()
    }

    pub fn close_selected(&mut self) -> Result<()> {
        let Some(card) = self.selected_card().cloned() else {
            return Ok(());
        };
        if card.state.has_live_worker() {
            self.say("Stop the worker first (x), or let it finish");
            return Ok(());
        }
        self.close_card(&card)
    }

    fn close_card(&mut self, card: &Card) -> Result<()> {
        self.store.set_state(&card.id, CardState::Done)?;
        self.store
            .add_event(&card.id, "done", "closed by the user")?;
        self.reload()
    }

    pub fn save_brief(&mut self, id: &str, brief: &str) -> Result<()> {
        self.store.set_brief(id, brief)?;
        self.reload()
    }

    fn deny_all_for(&mut self, card_id: &str, reason: &str) -> Result<()> {
        let pending: Vec<String> = self
            .store
            .pending_approvals()?
            .into_iter()
            .filter(|a| a.card_id == card_id)
            .map(|a| a.id)
            .collect();
        for id in pending {
            self.store.decide_approval(&id, false, reason)?;
            if let Some(reply) = self.gate_replies.remove(&id) {
                let _ = reply.send(Response::Gate {
                    verdict: GateVerdict::Deny,
                    reason: reason.into(),
                    updated_input: None,
                });
            }
        }
        Ok(())
    }

    fn worker_limit_reached(&self, board_key: &str) -> Result<Option<String>> {
        let live = self.store.live_worker_count()?;
        if live >= self.cfg.max_workers {
            return Ok(Some(format!(
                "{} of {} workers already running",
                live, self.cfg.max_workers
            )));
        }
        let board = self.board(board_key);
        if let Some(cap) = board.max_workers {
            let on_board = self.store.live_workers_on(&board.key)?;
            if on_board >= cap {
                return Ok(Some(format!(
                    "{} of {} workers already running on {}",
                    on_board, cap, board.name
                )));
            }
        }
        Ok(None)
    }

    fn next_startable_queued(&self) -> Result<Option<String>> {
        for (id, board) in self.store.queued_ids()? {
            if self.worker_limit_reached(&board)?.is_none() {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    fn after_worker_left(&mut self) -> Result<()> {
        while self.store.live_worker_count()? < self.cfg.max_workers {
            let Some(next) = self.next_startable_queued()? else {
                break;
            };
            let Some(card) = self.store.card(&next)? else {
                break;
            };
            self.store
                .add_event(&card.id, "queue", "starting from the queue")?;
            self.launch(&card)?;
        }
        Ok(())
    }

    pub fn is_drafting(&self, id: &str) -> bool {
        self.drafting.contains(id)
    }

    pub fn add_own_card(&mut self, idea: &str, start: bool) -> Result<()> {
        let board = self.active_board.clone();
        self.add_own_card_on(&board, idea, start)
    }

    pub fn add_own_card_on(&mut self, board: &str, idea: &str, start: bool) -> Result<()> {
        let Some(id) = self.insert_own_card(board, idea)? else {
            self.say("Nothing written, so no card was added");
            return Ok(());
        };
        let cfg = self.board(board).effective_config(&self.cfg);
        let idea = idea.trim().to_string();
        let cwd = self.paths.state_dir.join("collector");
        let tx = self.drafts_tx.clone();
        let card_id = id.clone();
        std::thread::spawn(move || {
            let result = collector::draft_own_card(&cfg, &idea, &cwd);
            let _ = tx.send(DraftDone {
                card_id,
                start,
                result,
            });
        });
        self.say(if start {
            "Drafting a prompt from your idea. The worker starts when it is ready."
        } else {
            "Drafting a prompt from your idea. The card waits in Inbox for you to read it."
        });
        Ok(())
    }

    fn insert_own_card(&mut self, board: &str, idea: &str) -> Result<Option<String>> {
        let idea = idea.trim();
        let Some(first_line) = idea.lines().map(str::trim).find(|l| !l.is_empty()) else {
            return Ok(None);
        };
        let id = format!(
            "{OWN_SOURCE}:{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        self.store.insert_card(&Card {
            id: id.clone(),
            source: OWN_SOURCE.into(),
            title: first_line.chars().take(OWN_TITLE_LIMIT).collect(),
            url: String::new(),
            rank: 0,
            reason: "Your own idea".into(),
            kind: CardKind::Admin,
            repo: None,
            brief: idea.to_string(),
            brief_edited: true,
            state: CardState::Inbox,
            autonomy: None,
            worktree: None,
            window: None,
            session_id: None,
            step: None,
            outside_status: String::new(),
            moved_at: None,
            account: None,
            updated_at: String::new(),
            board: self.board(board).key.clone(),
        })?;
        self.store.set_step(&id, Some(DRAFTING_STEP))?;
        self.store.add_event(&id, "own", "added from your idea")?;
        self.drafting.insert(id.clone());
        self.reload()?;
        self.select_card_by_id(&id);
        self.reload()?;
        self.follow_selected();
        Ok(Some(id))
    }

    fn apply_own_draft(&mut self, done: DraftDone) -> Result<()> {
        self.drafting.remove(&done.card_id);
        let Some(card) = self.store.card(&done.card_id)? else {
            return Ok(());
        };
        if card.state != CardState::Inbox {
            return Ok(());
        }
        self.store.set_step(&card.id, None)?;
        let draft = match done.result {
            Ok(draft) => draft,
            Err(err) => {
                self.store.add_event(
                    &card.id,
                    "draft",
                    &format!("could not draft a prompt: {err:#}"),
                )?;
                self.say(format!("Could not draft a prompt ({err:#}). The card keeps your idea as its brief: Enter starts it as written, e edits it."));
                return self.reload();
            }
        };
        let title = if draft.title.is_empty() {
            card.title.clone()
        } else {
            draft.title.clone()
        };
        self.store.set_draft(
            &card.id,
            &title,
            draft.kind,
            draft.repo.as_deref(),
            draft.brief.trim(),
        )?;
        self.store.add_event(
            &card.id,
            "draft",
            &format!("prompt drafted from your idea (${:.2})", draft.cost_usd),
        )?;
        self.reload()?;
        if !done.start {
            self.say(format!(
                "Prompt ready for \"{title}\". Read it, e to edit, Enter to start."
            ));
            return Ok(());
        }
        let Some(card) = self.store.card(&card.id)? else {
            return Ok(());
        };
        self.say(format!(
            "Prompt ready for \"{title}\". Starting its worker."
        ));
        self.start_card(card)
    }

    pub fn start_refresh(&mut self) {
        let key = self.active_board.clone();
        self.request_refresh(&key);
    }

    pub fn refresh_all(&mut self) {
        let keys: Vec<String> = self.boards.iter().map(|b| b.key.clone()).collect();
        for key in keys {
            self.request_refresh(&key);
        }
    }

    pub fn refresh_pending(&self, key: &str) -> bool {
        self.refresh.running_board.as_deref() == Some(key)
            || self.refresh.queue.iter().any(|queued| queued == key)
    }

    pub fn last_refresh(&self, key: &str) -> Option<DateTime<Local>> {
        self.refresh.last_at.get(key).copied()
    }

    pub fn request_refresh(&mut self, key: &str) {
        if self.refresh_pending(key) {
            return;
        }
        if self.refresh.running {
            self.refresh.queue.push_back(key.to_string());
            let name = self.board(key).name.clone();
            self.say(format!("{name} refresh waits for the one running now"));
            return;
        }
        self.launch_refresh(key.to_string());
    }

    fn launch_refresh(&mut self, key: String) {
        self.switch_if_near_limit();
        let board = self.board(&key).clone();
        let cfg = board.effective_config(&self.cfg);
        let tracked: Vec<Card> = self
            .cards
            .iter()
            .filter(|card| card.board_key() == board.key)
            .cloned()
            .collect();
        let cwd = self.collector_dir(&board.key);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(collector::run(&cfg, &tracked, &cwd));
        });
        self.collect_rx = Some(rx);
        self.refresh.running = true;
        self.refresh.running_board = Some(board.key.clone());
        self.refresh.last_error = None;
        let reading: Vec<&str> = SOURCES
            .into_iter()
            .filter(|s| board.reads(s.key()))
            .map(Source::title)
            .collect();
        self.say(format!(
            "Refreshing{}: reading {}",
            self.board_label(&board.key),
            reading.join(", ")
        ));
    }

    fn collector_dir(&self, key: &str) -> PathBuf {
        let base = self.paths.state_dir.join("collector");
        if key == MAIN_BOARD {
            base
        } else {
            base.join(key)
        }
    }

    fn board_label(&self, key: &str) -> String {
        if self.boards.len() > 1 {
            format!(" {}", self.board(key).name)
        } else {
            String::new()
        }
    }

    pub fn apply_collected(&mut self, board_key: &str, collected: Collected) -> Result<()> {
        let outcome = apply_refresh(
            &mut self.store,
            &self.paths,
            &self.boards,
            board_key,
            &collected,
        )?;
        let (report, changed, confirmed, finished_while_running) = (
            outcome.report,
            outcome.changed,
            outcome.confirmed,
            outcome.finished_while_running,
        );
        let now = Local::now();
        self.store
            .set_setting(&last_refresh_setting(board_key), &now.to_rfc3339())?;
        self.refresh.last_at.insert(board_key.to_string(), now);
        self.refresh.last_cost_usd = Some(collected.cost_usd);
        self.refresh.last_seconds = Some(collected.duration_ms / 1000);
        let mut summary = format!(
            "Refreshed{}: {} new, {} changed outside, {} gone, {} confirmed done (${:.2}, {} s)",
            self.board_label(board_key),
            report.added,
            changed,
            report.dropped,
            confirmed,
            collected.cost_usd,
            collected.duration_ms / 1000
        );
        if !finished_while_running.is_empty() {
            summary.push_str(&format!(
                ". Finished outside while a worker still runs: {}",
                finished_while_running.join(", ")
            ));
        }
        for note in &collected.notes {
            summary.push_str(&format!(". {note}"));
        }
        self.say(summary);
        let board = self.board(board_key).clone();
        self.record_refresh_health(&board, &collected.notes);
        self.reload()
    }

    fn record_refresh_health(&mut self, board: &Board, notes: &[String]) {
        let read: Vec<Source> = SOURCES
            .into_iter()
            .filter(|s| board.reads(s.key()))
            .collect();
        for source in read {
            let health = match notes.iter().find(|n| Source::named_in(n) == Some(source)) {
                Some(note) => {
                    Health::new(false, note.trim_start_matches(UNREADABLE_NOTE).to_string())
                }
                None => Health::new(true, "read by the last refresh"),
            };
            self.set_health(source, health);
        }
    }

    pub fn set_health(&mut self, source: Source, health: Health) {
        if let Err(err) = sources::save_health(&self.store, source, &health) {
            self.say(format!(
                "Could not save the {} status: {err:#}",
                source.title()
            ));
        }
        self.source_health.insert(source, health);
    }

    pub fn gmail_reader(&self) -> GmailReader {
        if let Some(known) = self.gmail_reader.get() {
            return known;
        }
        let found = GmailReader::current(&self.cfg);
        self.gmail_reader.set(Some(found));
        found
    }

    pub fn slack_token_saved(&self) -> bool {
        if let Some(known) = self.slack_token.get() {
            return known;
        }
        let found = crate::slack::has_token();
        self.slack_token.set(Some(found));
        found
    }

    pub fn forget_slack_token(&self) {
        self.slack_token.set(None);
    }

    #[cfg(test)]
    pub fn assume_slack_token(&self, saved: bool) {
        self.slack_token.set(Some(saved));
    }

    pub fn forget_gmail_reader(&self) {
        self.gmail_reader.set(None);
    }

    pub fn clear_health(&mut self, source: Source) {
        if let Err(err) = sources::clear_health(&self.store, source) {
            self.say(format!(
                "Could not clear the {} status: {err:#}",
                source.title()
            ));
        }
        self.source_health.remove(&source);
    }

    pub fn check_source(&mut self, source: Source) {
        if !self.checking.insert(source) {
            return;
        }
        let cfg = self.cfg.clone();
        let cwd = self.paths.state_dir.join("collector");
        let tx = self.checks_tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send((source, sources::check(&cfg, source, &cwd)));
        });
    }

    fn take_collected(&self) -> Option<Result<Collected>> {
        match self.collect_rx.as_ref()?.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err(anyhow!("the refresh stopped without an answer")))
            }
        }
    }

    pub fn tick(&mut self) -> Result<()> {
        if let Some(result) = self.take_collected() {
            self.collect_rx = None;
            self.refresh.running = false;
            let key = self
                .refresh
                .running_board
                .take()
                .unwrap_or_else(|| MAIN_BOARD.to_string());
            let applied = match result {
                Ok(collected) => self.apply_collected(&key, collected),
                Err(err) => {
                    self.refresh.last_error = Some(format!("{err:#}"));
                    self.say(format!(
                        "Refresh{} failed, kept the old cards: {err:#}",
                        self.board_label(&key)
                    ));
                    Ok(())
                }
            };
            if let Some(next) = self.refresh.queue.pop_front() {
                self.launch_refresh(next);
            }
            applied?;
        }
        if let Some(key) = self.refresh_due(Local::now()) {
            self.request_refresh(&key);
        }
        while let Ok((source, health)) = self.checks_rx.try_recv() {
            self.checking.remove(&source);
            if source == Source::Gmail {
                self.forget_gmail_reader();
            }
            self.set_health(source, health);
        }
        self.tick_accounts();
        while let Ok(done) = self.drafts_rx.try_recv() {
            self.apply_own_draft(done)?;
        }
        let seen = self
            .watcher
            .as_ref()
            .map(Watcher::latest)
            .unwrap_or_default();
        let mut newest_live = None;
        for update in seen {
            if let Some((window, text)) = update.preview {
                self.previews.insert(window, text);
            }
            if let Some(live) = update.live {
                newest_live = Some(live);
            }
        }
        if let Some(live) = newest_live {
            self.replay_outbox()?;
            self.mark_vanished_windows(&live)?;
            self.resume_if_auto()?;
            self.after_worker_left()?;
            self.reload()?;
        }
        self.follow_selected();
        self.publish_web();
        Ok(())
    }

    fn follow_selected(&mut self) {
        let window = self.selected_card().and_then(|c| c.window.clone());
        self.preview = window
            .as_ref()
            .and_then(|w| self.previews.get(w))
            .cloned()
            .unwrap_or_default();
        if window != self.followed {
            if let Some(watcher) = &self.watcher {
                watcher.follow(window.clone());
            }
            self.followed = window;
        }
    }

    fn mark_vanished_windows(&mut self, live: &HashSet<String>) -> Result<()> {
        let mut missing_now = HashSet::new();
        let mut cut_off = 0;
        self.started_windows
            .retain(|_, at| at.elapsed() < WINDOW_START_GRACE);
        for card in self.cards.clone() {
            let Some(window) = card.window.as_ref() else {
                continue;
            };
            if !card.state.has_live_worker()
                || live.contains(window)
                || self.started_windows.contains_key(window)
            {
                continue;
            }
            if !self.missing_once.contains(window) {
                missing_now.insert(window.clone());
                continue;
            }
            if self.cut_off_by_restart(&card)? {
                self.record_restart_stop(&card)?;
                cut_off += 1;
                continue;
            }
            self.deny_all_for(&card.id, "The worker window closed.")?;
            self.store.set_state(&card.id, CardState::Stopped)?;
            self.store.add_event(&card.id, "stop", "window closed")?;
        }
        self.missing_once = missing_now;
        self.after_restart_stops(cut_off)
    }

    pub fn refresh_due(&self, now: DateTime<Local>) -> Option<String> {
        if self.refresh.running {
            return None;
        }
        self.boards
            .iter()
            .filter(|board| board.refresh_minutes > 0 && within_hours(&board.work_hours, now))
            .filter(|board| !self.refresh_pending(&board.key))
            .filter_map(|board| {
                let overdue = match self.last_refresh(&board.key) {
                    None => i64::MAX,
                    Some(last) => {
                        now.signed_duration_since(last).num_minutes() - board.refresh_minutes as i64
                    }
                };
                (overdue >= 0).then_some((overdue, board.key.clone()))
            })
            .max_by_key(|(overdue, _)| *overdue)
            .map(|(_, key)| key)
    }

    pub fn approval_card_title(&self, approval: &Approval) -> String {
        self.cards
            .iter()
            .find(|c| c.id == approval.card_id)
            .map(|c| c.title.clone())
            .unwrap_or_else(|| approval.card_id.clone())
    }

    pub fn approval_heading(&self, approval: &Approval) -> String {
        let title = self.approval_card_title(approval);
        match self.board_label_of(&approval.card_id) {
            Some(board) => format!("[{board}] {title}"),
            None => title,
        }
    }

    pub fn board_label_of(&self, card_id: &str) -> Option<String> {
        if self.boards.len() < 2 {
            return None;
        }
        let card = self.cards.iter().find(|c| c.id == card_id)?;
        Some(self.board(card.board_key()).name.clone())
    }

    pub fn approval_board(&self, approval: &Approval) -> &Board {
        let key = self
            .cards
            .iter()
            .find(|c| c.id == approval.card_id)
            .map(|c| c.board_key())
            .unwrap_or(MAIN_BOARD);
        self.board(key)
    }

    pub fn board_delete_blocker(&self, key: &str) -> Option<String> {
        if key == MAIN_BOARD {
            return Some("The main board cannot be deleted.".to_string());
        }
        let counts = self.board_counts(key);
        if counts.live > 0 {
            return Some(format!(
                "{} worker(s) still run on this board. Stop them first.",
                counts.live
            ));
        }
        if counts.approvals > 0 {
            return Some(format!(
                "{} approval(s) still wait on this board. Answer them first.",
                counts.approvals
            ));
        }
        None
    }

    pub fn retire_board(&mut self, key: &str) -> Result<(usize, usize)> {
        let name = self.board(key).name.clone();
        let (mut deleted, mut moved) = (0, 0);
        for card in self
            .store
            .cards()?
            .into_iter()
            .filter(|c| c.board_key() == key)
        {
            if card.state == CardState::Inbox && !card.brief_edited {
                self.store.delete_card(&card.id)?;
                deleted += 1;
            } else {
                self.store.move_to_board(&card.id, MAIN_BOARD)?;
                self.store.add_event(
                    &card.id,
                    "board",
                    &format!("moved from board {name}, which was deleted"),
                )?;
                moved += 1;
            }
        }
        self.store
            .delete_settings_with_prefix(&format!("{BOARD_SETTING_PREFIX}{key}:"))?;
        self.board_autonomy.remove(key);
        self.refresh.queue.retain(|queued| queued != key);
        self.refresh.last_at.remove(key);
        self.selection_by_board.remove(key);
        if self.active_board == key {
            self.active_board = MAIN_BOARD.to_string();
            self.store.set_setting(ACTIVE_BOARD_SETTING, MAIN_BOARD)?;
        }
        self.reload()?;
        Ok((deleted, moved))
    }

    pub fn board_counts(&self, key: &str) -> BoardCounts {
        let mut counts = BoardCounts::default();
        for card in self.cards.iter().filter(|c| c.board_key() == key) {
            counts.cards += 1;
            if card.state == CardState::NeedsYou {
                counts.needs_you += 1;
            }
            if card.state.has_live_worker() {
                counts.live += 1;
            }
        }
        counts.approvals = self
            .approvals
            .iter()
            .filter(|a| self.approval_board(a).key == key)
            .count();
        counts
    }
}

fn within_hours(hours: &WorkHours, now: DateTime<Local>) -> bool {
    let weekend = matches!(now.weekday(), Weekday::Sat | Weekday::Sun);
    if hours.weekdays_only && weekend {
        return false;
    }
    (hours.start_hour..hours.end_hour).contains(&now.hour())
}

fn board_setting(key: &str, name: &str) -> String {
    format!("{BOARD_SETTING_PREFIX}{key}:{name}")
}

fn last_refresh_setting(key: &str) -> String {
    if key == MAIN_BOARD {
        LAST_REFRESH_SETTING.to_string()
    } else {
        board_setting(key, "last_refresh")
    }
}

fn board_position(state: CardState) -> usize {
    CardState::BOARD_ORDER
        .iter()
        .position(|s| *s == state)
        .unwrap_or(usize::MAX)
}

fn step_index(current: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    (current as isize + delta).clamp(0, len as isize - 1) as usize
}

fn pass() -> Response {
    Response::Gate {
        verdict: GateVerdict::Pass,
        reason: String::new(),
        updated_input: None,
    }
}

fn short_tool(name: &str) -> String {
    name.rsplit("__").next().unwrap_or(name).to_string()
}

#[derive(Debug, Default)]
pub struct RefreshOutcome {
    pub report: MergeReport,
    pub changed: usize,
    pub confirmed: usize,
    pub finished_while_running: Vec<String>,
}

pub fn apply_refresh(
    store: &mut Store,
    paths: &Paths,
    all_boards: &[Board],
    board_key: &str,
    collected: &Collected,
) -> Result<RefreshOutcome> {
    let board = boards::find(all_boards, board_key);
    let items: Vec<WorkItem> = collected
        .items
        .iter()
        .filter(|item| board.accepts(all_boards, item))
        .cloned()
        .collect();
    claim_repo_cards(store, all_boards, &board.key, &items)?;
    let before: HashMap<String, Card> = store
        .cards()?
        .into_iter()
        .filter(|c| c.board_key() == board.key)
        .map(|c| (c.id.clone(), c))
        .collect();
    let still_open: HashSet<String> = collected
        .updates
        .iter()
        .filter(|u| !u.finished)
        .map(|u| u.id.clone())
        .collect();
    let report = store.merge_collected_keeping(&board.key, &items, &still_open)?;
    let mut latest: BTreeMap<String, CardUpdate> = items
        .iter()
        .map(|item| {
            (
                item.id.clone(),
                CardUpdate {
                    id: item.id.clone(),
                    finished: false,
                    status: item.status.clone(),
                },
            )
        })
        .collect();
    for update in &collected.updates {
        let merged = latest
            .entry(update.id.clone())
            .or_insert_with(|| update.clone());
        merged.finished = update.finished;
        if !update.status.trim().is_empty() {
            merged.status = update.status.clone();
        }
    }
    let mut changed = 0;
    let mut confirmed = 0;
    let mut finished_while_running = Vec::new();
    for update in latest.values() {
        let Some(card) = store.card(&update.id)? else {
            continue;
        };
        if card.board_key() != board.key {
            continue;
        }
        let status = update.status.trim();
        let previous = before
            .get(&card.id)
            .map(|c| c.outside_status.as_str())
            .unwrap_or_default();
        if !status.is_empty() && status != previous {
            store.set_outside_status(&card.id, status)?;
            if before.contains_key(&card.id) {
                store.add_event(&card.id, "update", &clip(status))?;
                record_update_in_brief(store, paths, &card, status)?;
                changed += 1;
            }
        }
        if !update.finished {
            continue;
        }
        match card.state {
            CardState::Done => {}
            CardState::Running | CardState::NeedsYou => {
                store.add_event(
                    &card.id,
                    "finished",
                    "finished outside while the worker still runs; x stops it",
                )?;
                finished_while_running.push(card.title.clone());
            }
            _ => {
                store.set_state(&card.id, CardState::Done)?;
                store.add_event(&card.id, "done", "confirmed finished by refresh")?;
                confirmed += 1;
            }
        }
    }
    Ok(RefreshOutcome {
        report,
        changed,
        confirmed,
        finished_while_running,
    })
}

fn claim_repo_cards(
    store: &Store,
    all_boards: &[Board],
    board_key: &str,
    items: &[WorkItem],
) -> Result<()> {
    for item in items {
        let owned_here = item
            .repo
            .as_deref()
            .and_then(|repo| boards::repo_owner(all_boards, repo))
            == Some(board_key);
        if !owned_here {
            continue;
        }
        let Some(card) = store.card(&item.id)? else {
            continue;
        };
        if card.board_key() == board_key || card.state != CardState::Inbox || card.brief_edited {
            continue;
        }
        let from = boards::find(all_boards, card.board_key()).name.clone();
        store.move_to_board(&card.id, board_key)?;
        store.add_event(
            &card.id,
            "board",
            &format!("moved here from {from}: its repo belongs to this board"),
        )?;
    }
    Ok(())
}

fn record_update_in_brief(store: &Store, paths: &Paths, card: &Card, status: &str) -> Result<()> {
    let started = card.window.is_some();
    if !(card.brief_edited || started) {
        return Ok(());
    }
    let note = format!(
        "\n\n## Update from pushpak refresh, {}\n{status}\n",
        Local::now().format("%Y-%m-%d %H:%M")
    );
    store.append_to_brief(&card.id, &note)?;
    let brief_file = paths.card_dir(&card.id).join("brief.md");
    if brief_file.exists() {
        let mut file = std::fs::OpenOptions::new().append(true).open(&brief_file)?;
        std::io::Write::write_all(&mut file, note.as_bytes())?;
    }
    Ok(())
}

fn clip(text: &str) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.chars().count() <= EVENT_TEXT_LIMIT {
        return single;
    }
    let cut: String = single.chars().take(EVENT_TEXT_LIMIT).collect();
    format!("{cut}…")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::{CardKind, WorkItem};
    use chrono::TimeZone;
    use serde_json::json;

    const NO_KEYCHAIN_CONFIG: &str = "[gmail]\naccount = \"\"\n\n[accounts]\nenabled = false\n";

    pub(crate) fn app() -> App {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.keep());
        let mut store = Store::open_in_memory().unwrap();
        store
            .merge_collected(&[WorkItem {
                id: "c".into(),
                source: "github".into(),
                title: "Card".into(),
                url: String::new(),
                rank: 1,
                reason: String::new(),
                kind: CardKind::Reply,
                repo: None,
                brief: "do it".into(),
                status: String::new(),
            }])
            .unwrap();
        std::fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
        std::fs::write(&paths.config_file, NO_KEYCHAIN_CONFIG).unwrap();
        let app = App::new(
            Config::load(&paths.config_file).unwrap(),
            paths,
            store,
            PathBuf::from("/bin/pushpak"),
            false,
        )
        .unwrap();
        app.assume_slack_token(false);
        app.remember_app_state(apps::CLAUDE_SWAP.key(), AppState::Missing);
        app
    }

    fn state(app: &App) -> CardState {
        app.store.card("c").unwrap().unwrap().state
    }

    #[test]
    fn reports_saved_while_closed_are_applied_and_marked() {
        let mut app = app();
        app.store.set_state("c", CardState::Running).unwrap();
        let done = Request::Status {
            card_id: "c".into(),
            state: WorkerState::Done,
            step: Some("pushed".into()),
            note: None,
        };
        outbox::append(&app.paths.outbox, &done).unwrap();
        outbox::append(
            &app.paths.outbox,
            &Request::Status {
                card_id: "gone".into(),
                state: WorkerState::Done,
                step: None,
                note: None,
            },
        )
        .unwrap();

        assert_eq!(app.replay_outbox().unwrap(), 2);
        assert_eq!(state(&app), CardState::Review);
        let events = app.store.events("c", 10).unwrap();
        assert!(events.iter().any(|e| {
            e.kind == "outbox"
                && e.text
                    .starts_with("1 reports above were sent while the board was closed")
        }));
        assert_eq!(app.replay_outbox().unwrap(), 0);
    }

    #[test]
    fn a_worker_is_stopped_only_when_two_checks_in_a_row_miss_it() {
        let mut app = app();
        app.store
            .set_runtime("c", "/tmp", "pushpak-card-0000", "s")
            .unwrap();
        app.store.set_state("c", CardState::Running).unwrap();
        app.reload().unwrap();
        let none = HashSet::new();
        let present = HashSet::from(["pushpak-card-0000".to_string()]);

        app.mark_vanished_windows(&none).unwrap();
        assert_eq!(state(&app), CardState::Running);
        app.mark_vanished_windows(&present).unwrap();
        app.mark_vanished_windows(&none).unwrap();
        assert_eq!(state(&app), CardState::Running);
        app.mark_vanished_windows(&none).unwrap();
        assert_eq!(state(&app), CardState::Stopped);
    }

    fn own_card(app: &mut App) -> String {
        let id = app
            .insert_own_card(
                MAIN_BOARD,
                "\n  fix the footer link\nit points to the old domain\n",
            )
            .unwrap()
            .unwrap();
        assert!(app.is_drafting(&id));
        id
    }

    fn drafted(card_id: &str, start: bool) -> DraftDone {
        let draft = OwnDraft {
            title: "Fix the footer link".into(),
            kind: CardKind::Code,
            repo: Some("acme/webapp".into()),
            brief: "Fix it.".into(),
            cost_usd: 0.1,
        };
        DraftDone {
            card_id: card_id.into(),
            start,
            result: Ok(draft),
        }
    }

    #[test]
    fn an_idea_waits_as_a_drafting_card_that_cannot_start_yet() {
        let mut app = app();
        assert_eq!(app.insert_own_card(MAIN_BOARD, "  \n ").unwrap(), None);
        let id = own_card(&mut app);
        let card = app.selected_card().unwrap().clone();
        assert_eq!(card.id, id);
        assert_eq!(card.title, "fix the footer link");
        assert_eq!(card.step.as_deref(), Some(DRAFTING_STEP));
        app.start_selected().unwrap();
        assert_eq!(
            app.store.card(&id).unwrap().unwrap().state,
            CardState::Inbox
        );
    }

    #[test]
    fn a_finished_draft_fills_the_card_and_starts_it_only_when_asked() {
        let mut app = app();
        let id = own_card(&mut app);
        app.apply_own_draft(drafted(&id, false)).unwrap();
        let card = app.store.card(&id).unwrap().unwrap();
        assert_eq!(
            (
                card.title.as_str(),
                card.kind,
                card.repo.as_deref(),
                card.brief.as_str()
            ),
            (
                "Fix the footer link",
                CardKind::Code,
                Some("acme/webapp"),
                "Fix it."
            )
        );
        assert!(card.brief_edited);
        assert_eq!(card.step, None);
        assert_eq!(card.state, CardState::Inbox);
        assert!(!app.is_drafting(&id));

        let id = own_card(&mut app);
        app.apply_own_draft(drafted(&id, true)).unwrap();
        assert_eq!(
            app.store.card(&id).unwrap().unwrap().state,
            CardState::Failed
        );
    }

    #[test]
    fn a_failed_draft_keeps_the_idea_as_the_brief() {
        let mut app = app();
        let id = own_card(&mut app);
        app.apply_own_draft(DraftDone {
            card_id: id.clone(),
            start: true,
            result: Err(anyhow::anyhow!("timed out")),
        })
        .unwrap();
        let card = app.store.card(&id).unwrap().unwrap();
        assert_eq!(card.state, CardState::Inbox);
        assert_eq!(
            card.brief,
            "fix the footer link\nit points to the old domain"
        );
        assert!(
            app.store
                .events(&id, 5)
                .unwrap()
                .iter()
                .any(|e| e.text.contains("timed out"))
        );
    }

    fn gate(app: &mut App, tool: &str, input: Value) -> Receiver<Response> {
        let (tx, rx) = mpsc::channel();
        app.apply_gate(
            Request::Gate {
                card_id: "c".into(),
                tool_name: tool.into(),
                tool_input: input,
            },
            tx,
        )
        .unwrap();
        app.reload().unwrap();
        rx
    }

    #[test]
    fn status_reports_drive_the_card_through_its_lanes() {
        let mut app = app();
        let status = |state, step: &str| Request::Status {
            card_id: "c".into(),
            state,
            step: Some(step.into()),
            note: None,
        };
        app.apply_notice(status(WorkerState::Working, "tests"))
            .unwrap();
        assert_eq!(state(&app), CardState::Running);
        assert_eq!(
            app.store.card("c").unwrap().unwrap().step.as_deref(),
            Some("tests")
        );
        app.apply_notice(status(WorkerState::Blocked, "question"))
            .unwrap();
        assert_eq!(state(&app), CardState::NeedsYou);
        app.apply_notice(status(WorkerState::Done, "end")).unwrap();
        assert_eq!(state(&app), CardState::Review);
    }

    fn is_new(app: &App) -> bool {
        app.store.card("c").unwrap().unwrap().moved_at.is_some()
    }

    #[test]
    fn a_worker_move_stays_new_until_the_cursor_lands_on_the_card() {
        let mut app = app();
        app.store.set_state("c", CardState::Running).unwrap();
        app.store.mark_seen("c").unwrap();
        app.apply_notice(Request::Status {
            card_id: "c".into(),
            state: WorkerState::Done,
            step: Some("end".into()),
            note: None,
        })
        .unwrap();
        assert_eq!(state(&app), CardState::Review);
        assert!(is_new(&app));
        app.reload().unwrap();
        assert!(is_new(&app));
        app.select_index(0).unwrap();
        assert!(!is_new(&app));
    }

    #[test]
    fn answering_the_cards_approval_counts_as_seeing_it() {
        let mut app = app();
        app.store.set_state("c", CardState::NeedsYou).unwrap();
        app.store
            .insert_approval(&Approval {
                id: "a1".into(),
                card_id: "c".into(),
                tool: "Bash".into(),
                input: "{}".into(),
                created_at: "2026-11-06T10:00:00+00:00".into(),
            })
            .unwrap();
        app.reload().unwrap();
        assert!(is_new(&app));
        app.decide("a1", true, "", None).unwrap();
        assert_eq!(state(&app), CardState::Running);
        assert!(!is_new(&app));
    }

    #[test]
    fn stop_hook_means_waiting_but_never_undoes_review() {
        let mut app = app();
        app.store.set_state("c", CardState::Running).unwrap();
        let hook = |event: &str| Request::Hook {
            card_id: "c".into(),
            event: event.into(),
            payload: json!({}),
        };
        app.apply_notice(hook("Stop")).unwrap();
        assert_eq!(state(&app), CardState::NeedsYou);
        app.store.set_state("c", CardState::Review).unwrap();
        app.apply_notice(hook("Stop")).unwrap();
        assert_eq!(state(&app), CardState::Review);
        app.apply_notice(hook("SessionEnd")).unwrap();
        assert_eq!(state(&app), CardState::Review);
    }

    #[test]
    fn ask_mode_holds_outward_tools_until_the_user_decides() {
        let mut app = app();
        app.store.set_state("c", CardState::Running).unwrap();
        let rx = gate(&mut app, "Bash", json!({"command": "git push"}));
        assert!(rx.try_recv().is_err());
        assert_eq!(state(&app), CardState::NeedsYou);
        assert_eq!(app.approvals.len(), 1);
        let id = app.approvals[0].id.clone();
        app.decide(&id, false, "not yet", None).unwrap();
        match rx.try_recv().unwrap() {
            Response::Gate {
                verdict, reason, ..
            } => {
                assert_eq!(verdict, GateVerdict::Deny);
                assert!(reason.contains("not yet"));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(state(&app), CardState::Running);
        assert!(app.approvals.is_empty());
    }

    #[test]
    fn autonomous_mode_and_harmless_tools_pass_straight_through() {
        let mut app = app();
        let harmless = gate(&mut app, "Read", json!({}));
        assert!(matches!(
            harmless.try_recv().unwrap(),
            Response::Gate {
                verdict: GateVerdict::Pass,
                ..
            }
        ));
        app.toggle_board_autonomy().unwrap();
        let push = gate(&mut app, "Bash", json!({"command": "git push"}));
        assert!(matches!(
            push.try_recv().unwrap(),
            Response::Gate {
                verdict: GateVerdict::Pass,
                ..
            }
        ));
        assert!(app.approvals.is_empty());
    }

    #[test]
    fn card_override_beats_global_autonomy() {
        let mut app = app();
        app.toggle_board_autonomy().unwrap();
        app.toggle_board_autonomy().unwrap();
        assert_eq!(app.global_autonomy, Autonomy::Autonomous);
        app.toggle_card_autonomy().unwrap();
        assert_eq!(
            app.store.card("c").unwrap().unwrap().autonomy,
            Some(Autonomy::Ask)
        );
        let push = gate(&mut app, "Bash", json!({"command": "git push"}));
        assert!(push.try_recv().is_err());
        assert_eq!(app.approvals.len(), 1);
    }

    #[test]
    fn approval_can_carry_edited_input() {
        let mut app = app();
        let rx = gate(
            &mut app,
            "mcp__claude_ai_Slack__slack_send_message",
            json!({"text": "draft"}),
        );
        let id = app.approvals[0].id.clone();
        app.decide(&id, true, "", Some(json!({"text": "better"})))
            .unwrap();
        match rx.try_recv().unwrap() {
            Response::Gate {
                verdict,
                updated_input,
                ..
            } => {
                assert_eq!(verdict, GateVerdict::Allow);
                assert_eq!(updated_input, Some(json!({"text": "better"})));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn start_queues_when_the_worker_cap_is_reached() {
        let mut app = app();
        app.cfg.max_workers = 0;
        app.reload().unwrap();
        app.start_selected().unwrap();
        assert_eq!(state(&app), CardState::Queued);
    }

    #[test]
    fn launch_with_worker_sessions_off_marks_the_card_failed_with_a_reason() {
        let mut app = app();
        app.start_selected().unwrap();
        assert_eq!(state(&app), CardState::Failed);
        assert!(
            app.selected_events
                .iter()
                .any(|e| e.text.contains("worker sessions are turned off"))
        );
    }

    #[test]
    fn refresh_confirms_review_cards_done_and_ignores_unknown_ids() {
        let mut app = app();
        app.store.set_state("c", CardState::Review).unwrap();
        app.apply_collected(
            MAIN_BOARD,
            collected(
                vec![],
                vec![finished("c", "Merged by sam"), finished("nope", "")],
            ),
        )
        .unwrap();
        assert_eq!(state(&app), CardState::Done);
        assert_eq!(app.refresh.last_cost_usd, Some(1.0));
    }

    fn collected(items: Vec<WorkItem>, updates: Vec<CardUpdate>) -> Collected {
        Collected {
            notes: vec![],
            items,
            updates,
            cost_usd: 1.0,
            duration_ms: 5000,
        }
    }

    fn finished(id: &str, status: &str) -> CardUpdate {
        CardUpdate {
            id: id.into(),
            finished: true,
            status: status.into(),
        }
    }

    fn open_update(id: &str, status: &str) -> CardUpdate {
        CardUpdate {
            id: id.into(),
            finished: false,
            status: status.into(),
        }
    }

    fn start_card(app: &mut App) -> PathBuf {
        let brief_file = app.paths.card_dir("c").join("brief.md");
        std::fs::create_dir_all(brief_file.parent().unwrap()).unwrap();
        std::fs::write(&brief_file, "do it").unwrap();
        app.store
            .set_runtime("c", "/tmp", "pushpak-card-abcd", "session")
            .unwrap();
        brief_file
    }

    #[test]
    fn work_finished_by_someone_else_closes_queued_cards_but_not_running_workers() {
        let mut app = app();
        app.store.set_state("c", CardState::Queued).unwrap();
        app.apply_collected(
            MAIN_BOARD,
            collected(vec![], vec![finished("c", "Merged by sam")]),
        )
        .unwrap();
        assert_eq!(state(&app), CardState::Done);

        let mut app = self::app();
        start_card(&mut app);
        app.store.set_state("c", CardState::Running).unwrap();
        app.apply_collected(
            MAIN_BOARD,
            collected(vec![], vec![finished("c", "Merged by sam")]),
        )
        .unwrap();
        assert_eq!(state(&app), CardState::Running);
        let events = app.store.events("c", 10).unwrap();
        assert!(events.iter().any(|e| e.kind == "finished"));
        assert!(
            app.banner()
                .unwrap_or_default()
                .contains("Finished outside while a worker still runs: Card")
        );
    }

    #[test]
    fn an_outside_change_reaches_the_brief_file_of_a_started_card_once() {
        let mut app = app();
        let brief_file = start_card(&mut app);
        app.store.set_state("c", CardState::Running).unwrap();
        app.apply_collected(
            MAIN_BOARD,
            collected(vec![], vec![open_update("c", "PR open, CI green")]),
        )
        .unwrap();
        app.apply_collected(
            MAIN_BOARD,
            collected(
                vec![],
                vec![open_update("c", "2 new review comments from Sam")],
            ),
        )
        .unwrap();
        app.apply_collected(
            MAIN_BOARD,
            collected(
                vec![],
                vec![open_update("c", "2 new review comments from Sam")],
            ),
        )
        .unwrap();

        let file = std::fs::read_to_string(&brief_file).unwrap();
        assert_eq!(file.matches("## Update from pushpak refresh").count(), 2);
        assert!(file.ends_with("2 new review comments from Sam\n"));
        let card = app.store.card("c").unwrap().unwrap();
        assert_eq!(card.outside_status, "2 new review comments from Sam");
        assert!(
            card.brief.starts_with("do it")
                && card.brief.contains("2 new review comments from Sam")
        );
        let updates = app
            .store
            .events("c", 20)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "update")
            .count();
        assert_eq!(updates, 2);
    }

    #[test]
    fn an_open_inbox_card_missing_from_items_stays_and_gets_its_new_state() {
        let mut app = app();
        app.apply_collected(
            MAIN_BOARD,
            collected(vec![], vec![open_update("c", "Still waiting on my reply")]),
        )
        .unwrap();
        let card = app.store.card("c").unwrap().unwrap();
        assert_eq!(card.state, CardState::Inbox);
        assert_eq!(card.outside_status, "Still waiting on my reply");
        assert_eq!(card.brief, "do it");
    }

    #[test]
    fn refresh_runs_only_in_work_hours_and_after_the_interval() {
        let mut app = app();
        let tuesday_ten = Local.with_ymd_and_hms(2026, 11, 3, 10, 0, 0).unwrap();
        let tuesday_night = Local.with_ymd_and_hms(2026, 11, 3, 22, 0, 0).unwrap();
        let saturday_ten = Local.with_ymd_and_hms(2026, 11, 7, 10, 0, 0).unwrap();
        app.refresh.last_at.clear();
        assert_eq!(app.refresh_due(tuesday_ten).as_deref(), Some(MAIN_BOARD));
        assert_eq!(app.refresh_due(tuesday_night), None);
        assert_eq!(app.refresh_due(saturday_ten), None);
        app.refresh.last_at.insert(
            MAIN_BOARD.into(),
            tuesday_ten - chrono::Duration::minutes(10),
        );
        assert_eq!(app.refresh_due(tuesday_ten), None);
        app.refresh.last_at.insert(
            MAIN_BOARD.into(),
            tuesday_ten - chrono::Duration::minutes(31),
        );
        assert_eq!(app.refresh_due(tuesday_ten).as_deref(), Some(MAIN_BOARD));
    }

    fn with_work_board(app: &mut App, work: crate::boards::BoardConfig) {
        let mut cfg = app.cfg.clone();
        cfg.repos.insert(
            "web".into(),
            crate::config::RepoConfig {
                path: "/tmp/web".into(),
                base: "main".into(),
                worktrees: "/tmp/web-wt".into(),
            },
        );
        cfg.boards.insert("work".into(), work);
        app.apply_config(cfg);
    }

    fn work_board() -> crate::boards::BoardConfig {
        crate::boards::BoardConfig {
            name: Some("Work".into()),
            repos: Some(vec!["web".into()]),
            ..Default::default()
        }
    }

    fn work_item(id: &str, repo: Option<&str>) -> WorkItem {
        WorkItem {
            id: id.into(),
            source: "github".into(),
            title: format!("Item {id}"),
            url: String::new(),
            rank: 1,
            reason: String::new(),
            kind: CardKind::Review,
            repo: repo.map(str::to_string),
            brief: "look".into(),
            status: String::new(),
        }
    }

    fn board_of_card(app: &App, id: &str) -> String {
        app.store.card(id).unwrap().unwrap().board_key().to_string()
    }

    #[test]
    fn a_config_without_boards_has_only_main() {
        let app = app();
        let keys: Vec<&str> = app.boards.iter().map(|b| b.key.as_str()).collect();
        assert_eq!(keys, vec![MAIN_BOARD]);
        assert_eq!(app.active_board, MAIN_BOARD);
    }

    #[test]
    fn adding_a_board_keeps_old_cards_on_main() {
        let mut app = app();
        with_work_board(&mut app, work_board());
        assert_eq!(app.boards.len(), 2);
        assert_eq!(board_of_card(&app, "c"), MAIN_BOARD);
    }

    #[test]
    fn a_refresh_on_one_board_keeps_the_other_boards_inbox() {
        let mut app = app();
        with_work_board(&mut app, work_board());
        app.apply_collected(
            "work",
            collected(vec![work_item("w1", Some("web"))], vec![]),
        )
        .unwrap();
        assert_eq!(state(&app), CardState::Inbox);
        assert_eq!(board_of_card(&app, "c"), MAIN_BOARD);
        assert_eq!(board_of_card(&app, "w1"), "work");
    }

    #[test]
    fn a_board_ignores_items_from_a_repo_another_board_owns() {
        let mut app = app();
        with_work_board(&mut app, work_board());
        app.apply_collected(
            MAIN_BOARD,
            collected(vec![work_item("w1", Some("web"))], vec![]),
        )
        .unwrap();
        assert!(app.store.card("w1").unwrap().is_none());
    }

    #[test]
    fn a_board_takes_an_untouched_inbox_card_from_its_own_repo() {
        let mut app = app();
        app.apply_collected(
            MAIN_BOARD,
            collected(vec![work_item("w1", Some("web"))], vec![]),
        )
        .unwrap();
        assert_eq!(board_of_card(&app, "w1"), MAIN_BOARD);
        with_work_board(&mut app, work_board());
        app.apply_collected(
            "work",
            collected(vec![work_item("w1", Some("web"))], vec![]),
        )
        .unwrap();
        assert_eq!(board_of_card(&app, "w1"), "work");
    }

    #[test]
    fn a_board_ignores_finished_updates_for_another_boards_cards() {
        let mut app = app();
        with_work_board(&mut app, work_board());
        app.store.set_state("c", CardState::Review).unwrap();
        app.apply_collected("work", collected(vec![], vec![finished("c", "Merged")]))
            .unwrap();
        assert_eq!(state(&app), CardState::Review);
    }

    #[test]
    fn a_refresh_whose_thread_died_ends_with_an_error_instead_of_running_forever() {
        let mut app = app();
        let (tx, rx) = mpsc::channel::<Result<Collected>>();
        app.collect_rx = Some(rx);
        assert!(app.take_collected().is_none());
        drop(tx);
        assert!(app.take_collected().unwrap().is_err());
    }

    #[test]
    fn refreshes_run_one_at_a_time_and_queue_the_rest() {
        let mut app = app();
        with_work_board(&mut app, work_board());
        app.refresh.running = true;
        app.refresh.running_board = Some(MAIN_BOARD.into());
        app.request_refresh("work");
        app.request_refresh("work");
        app.request_refresh(MAIN_BOARD);
        assert_eq!(app.refresh.queue, VecDeque::from(vec!["work".to_string()]));
    }

    #[test]
    fn the_most_overdue_board_refreshes_first() {
        let mut app = app();
        with_work_board(&mut app, work_board());
        let tuesday_ten = Local.with_ymd_and_hms(2026, 11, 3, 10, 0, 0).unwrap();
        app.refresh.last_at.insert(
            MAIN_BOARD.into(),
            tuesday_ten - chrono::Duration::minutes(40),
        );
        app.refresh
            .last_at
            .insert("work".into(), tuesday_ten - chrono::Duration::minutes(90));
        assert_eq!(app.refresh_due(tuesday_ten).as_deref(), Some("work"));
        app.refresh.queue.push_back("work".into());
        assert_eq!(app.refresh_due(tuesday_ten).as_deref(), Some(MAIN_BOARD));
    }

    #[test]
    fn main_keeps_the_old_last_refresh_setting() {
        assert_eq!(last_refresh_setting(MAIN_BOARD), LAST_REFRESH_SETTING);
        assert_eq!(last_refresh_setting("work"), "board:work:last_refresh");
    }

    #[test]
    fn autonomy_follows_card_then_board_runtime_then_board_config_then_global() {
        let mut app = app();
        app.set_global_autonomy(Autonomy::Ask).unwrap();
        with_work_board(
            &mut app,
            crate::boards::BoardConfig {
                autonomy: Some(Autonomy::Autopilot),
                ..work_board()
            },
        );
        app.store.move_to_board("c", "work").unwrap();
        app.reload().unwrap();
        let card = app.store.card("c").unwrap().unwrap();
        assert_eq!(app.card_autonomy(&card), Autonomy::Autopilot);
        app.set_board_autonomy("work", Autonomy::Autonomous)
            .unwrap();
        assert_eq!(app.card_autonomy(&card), Autonomy::Autonomous);
        app.store.set_autonomy("c", Some(Autonomy::Ask)).unwrap();
        let card = app.store.card("c").unwrap().unwrap();
        assert_eq!(app.card_autonomy(&card), Autonomy::Ask);
        let plain = Card {
            board: MAIN_BOARD.into(),
            ..card.clone()
        };
        assert_eq!(app.board_autonomy(plain.board_key()), Autonomy::Ask);
    }

    #[test]
    fn toggling_autonomy_changes_only_the_active_board() {
        let mut app = app();
        app.set_global_autonomy(Autonomy::Ask).unwrap();
        with_work_board(&mut app, work_board());
        app.active_board = "work".into();
        app.toggle_board_autonomy().unwrap();
        assert_eq!(app.board_autonomy("work"), Autonomy::Ask.next());
        assert_eq!(app.global_autonomy, Autonomy::Ask);
    }

    #[test]
    fn a_board_limit_queues_a_card_while_the_mac_has_room() {
        let mut app = app();
        with_work_board(
            &mut app,
            crate::boards::BoardConfig {
                max_workers: Some(1),
                ..work_board()
            },
        );
        app.cfg.max_workers = 4;
        app.apply_collected(
            "work",
            collected(vec![work_item("w1", Some("web"))], vec![]),
        )
        .unwrap();
        app.store.set_state("w1", CardState::Running).unwrap();
        app.store.move_to_board("c", "work").unwrap();
        app.reload().unwrap();
        let card = app.store.card("c").unwrap().unwrap();
        app.start_card(card).unwrap();
        assert_eq!(state(&app), CardState::Queued);
        let events = app.store.events("c", 50).unwrap();
        assert!(events.iter().any(|e| e.text.contains("on Work")));
    }

    #[test]
    fn the_queue_skips_a_board_at_its_limit() {
        let mut app = app();
        with_work_board(
            &mut app,
            crate::boards::BoardConfig {
                max_workers: Some(1),
                ..work_board()
            },
        );
        app.cfg.max_workers = 4;
        app.apply_collected(
            "work",
            collected(
                vec![work_item("w1", Some("web")), work_item("w2", Some("web"))],
                vec![],
            ),
        )
        .unwrap();
        app.store.set_state("w1", CardState::Running).unwrap();
        app.store.set_state("w2", CardState::Queued).unwrap();
        app.store.set_state("c", CardState::Queued).unwrap();
        assert_eq!(app.next_startable_queued().unwrap().as_deref(), Some("c"));
    }

    #[test]
    fn an_own_card_lands_on_the_active_board() {
        let mut app = app();
        with_work_board(&mut app, work_board());
        app.active_board = "work".into();
        let id = app
            .insert_own_card("work", "Write the release notes")
            .unwrap()
            .unwrap();
        assert_eq!(board_of_card(&app, &id), "work");
    }

    #[test]
    fn removing_the_active_board_falls_back_to_main() {
        let mut app = app();
        with_work_board(&mut app, work_board());
        app.active_board = "work".into();
        let mut cfg = app.cfg.clone();
        cfg.boards.clear();
        app.apply_config(cfg);
        assert_eq!(app.active_board, MAIN_BOARD);
    }

    #[test]
    fn a_just_started_worker_is_not_stopped_by_window_lists_taken_before_it_existed() {
        let mut app = app();
        app.store
            .set_runtime("c", "/tmp", "pushpak-new-0001", "s")
            .unwrap();
        app.store.set_state("c", CardState::Running).unwrap();
        app.started_windows
            .insert("pushpak-new-0001".into(), Instant::now());
        app.reload().unwrap();
        let stale = HashSet::new();
        for _ in 0..3 {
            app.mark_vanished_windows(&stale).unwrap();
        }
        assert_eq!(state(&app), CardState::Running);
        app.started_windows.clear();
        app.mark_vanished_windows(&stale).unwrap();
        app.mark_vanished_windows(&stale).unwrap();
        assert_eq!(state(&app), CardState::Stopped);
    }
}
