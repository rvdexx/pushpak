use std::collections::HashMap;

use anyhow::Result;
use serde::Serialize;
use serde_json::Value;

use crate::accounts::{Usage, Window};
use crate::app::App;
use crate::board::Column;
use crate::boards::{Board, MAIN_BOARD};
use crate::model::{Approval, Card};
use crate::store::Store;

const DETAIL_EVENTS: usize = 30;
const SUMMARY_FIELDS: usize = 4;
const SUMMARY_VALUE_LIMIT: usize = 160;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Snapshot {
    pub version: u64,
    pub boards: Vec<BoardView>,
    pub cards: Vec<CardView>,
    pub approvals: Vec<ApprovalView>,
    pub autonomy: String,
    pub workers: Workers,
    pub refresh: RefreshView,
    pub banner: Option<String>,
    pub account: Option<AccountView>,
    pub accounts: Vec<AccountChoice>,
    pub auto_switch: AutoSwitchView,
    pub push: bool,
    pub interrupted: usize,
    #[serde(skip)]
    pub windows: HashMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CardView {
    pub id: String,
    pub title: String,
    pub column: &'static str,
    pub state: &'static str,
    pub state_label: &'static str,
    pub step: Option<String>,
    pub kind: &'static str,
    pub source: String,
    pub repo: Option<String>,
    pub url: String,
    pub rank: i64,
    pub autonomy: &'static str,
    pub own_autonomy: bool,
    pub unseen: bool,
    pub account: Option<String>,
    pub has_worker: bool,
    pub drafting: bool,
    pub board: String,
    pub board_name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BoardView {
    pub key: String,
    pub name: String,
    pub color: String,
    pub autonomy: &'static str,
    pub cards: usize,
    pub live: usize,
    pub cap: Option<usize>,
    pub needs_you: usize,
    pub approvals: usize,
    pub filter: String,
    pub refresh: RefreshView,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ApprovalView {
    pub id: String,
    pub card_id: String,
    pub card_title: String,
    pub board: String,
    pub board_name: Option<String>,
    pub tool: String,
    pub summary: String,
    pub input: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Workers {
    pub live: usize,
    pub max: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RefreshView {
    pub running: bool,
    pub last_at: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AccountView {
    pub email: String,
    pub label: String,
    pub five_hour: Option<f64>,
    pub seven_day: Option<f64>,
    pub live: bool,
    pub status: String,
    pub switch_at: u32,
    pub limits: Vec<LimitView>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LimitView {
    pub name: String,
    pub pct: f64,
    pub resets_at: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AccountChoice {
    pub email: String,
    pub label: String,
    pub number: u32,
    pub org: String,
    pub live: bool,
    pub status: String,
    pub age_secs: Option<f64>,
    pub limits: Vec<LimitView>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AutoSwitchView {
    pub on: bool,
    pub strategy: &'static str,
    pub switch_at: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CardDetail {
    pub id: String,
    pub title: String,
    pub url: String,
    pub reason: String,
    pub outside_status: String,
    pub brief: String,
    pub events: Vec<EventView>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct EventView {
    pub at: String,
    pub kind: String,
    pub text: String,
}

pub fn column_key(column: Column) -> &'static str {
    match column {
        Column::ToDo => "todo",
        Column::Running => "running",
        Column::NeedsYou => "needs_you",
        Column::Review => "review",
        Column::Done => "done",
    }
}

pub fn build(app: &App) -> Snapshot {
    let cards = app.cards.iter().map(|card| card_view(app, card)).collect();
    let boards = app
        .boards
        .iter()
        .map(|board| board_view(app, board))
        .collect();
    let windows = app
        .cards
        .iter()
        .filter_map(|card| card.window.clone().map(|w| (card.id.clone(), w)))
        .collect();
    let approvals = app
        .approvals
        .iter()
        .map(|approval| approval_view(app, approval))
        .collect();
    let ready = app.accounts_ready();
    let account = ready
        .then(|| app.active_account())
        .flatten()
        .map(|account| account_view(app, &account.email, &account.usage));
    let accounts = if ready {
        app.accounts
            .accounts
            .iter()
            .map(|a| AccountChoice {
                email: a.email.clone(),
                label: app.account_label(&a.email),
                number: a.number,
                org: a.org.clone(),
                live: a.usage.is_live(),
                status: a.usage.status_label(),
                age_secs: a.usage.age_secs,
                limits: limits(&a.usage),
            })
            .collect()
    } else {
        Vec::new()
    };
    Snapshot {
        version: 0,
        boards,
        cards,
        approvals,
        autonomy: app.global_autonomy.as_str().to_string(),
        workers: Workers {
            live: app.live_workers(),
            max: app.cfg.max_workers,
        },
        refresh: RefreshView {
            running: app.refresh.running,
            last_at: app.last_refresh(MAIN_BOARD).map(|at| at.to_rfc3339()),
            error: app.refresh.last_error.clone(),
        },
        banner: app.banner().map(str::to_string),
        account,
        accounts,
        auto_switch: AutoSwitchView {
            on: app.cfg.accounts.auto_switch,
            strategy: app.cfg.accounts.switch_strategy.as_str(),
            switch_at: app.cfg.accounts.switch_at,
        },
        push: app.cfg.web.push,
        interrupted: app.interrupted,
        windows,
    }
}

fn card_view(app: &App, card: &Card) -> CardView {
    let column = Column::of(card.state);
    CardView {
        id: card.id.clone(),
        title: card.title.clone(),
        column: column_key(column),
        state: card.state.as_str(),
        state_label: card.state.label(),
        step: card.step.clone(),
        kind: card.kind.as_str(),
        source: card.source.clone(),
        repo: card.repo.clone(),
        url: card.url.clone(),
        rank: card.rank,
        autonomy: app.card_autonomy(card).as_str(),
        own_autonomy: card.autonomy.is_some(),
        unseen: card.moved_at.is_some() && column.flags_moves(),
        account: card.account.clone(),
        has_worker: card.state.has_live_worker() && card.window.is_some(),
        drafting: app.is_drafting(&card.id),
        board: card.board_key().to_string(),
        board_name: app.board_label_of(&card.id),
    }
}

fn board_view(app: &App, board: &Board) -> BoardView {
    let counts = app.board_counts(&board.key);
    BoardView {
        key: board.key.clone(),
        name: board.name.clone(),
        color: board.color.hex(),
        autonomy: app.board_autonomy(&board.key).as_str(),
        cards: counts.cards,
        live: counts.live,
        cap: board.max_workers,
        needs_you: counts.needs_you,
        approvals: counts.approvals,
        filter: board.filter.clone(),
        refresh: RefreshView {
            running: app.refresh.running_board.as_deref() == Some(board.key.as_str()),
            last_at: app.last_refresh(&board.key).map(|at| at.to_rfc3339()),
            error: None,
        },
    }
}

fn approval_view(app: &App, approval: &Approval) -> ApprovalView {
    ApprovalView {
        id: approval.id.clone(),
        card_id: approval.card_id.clone(),
        card_title: app.approval_card_title(approval),
        board: app.approval_board(approval).key.clone(),
        board_name: app.board_label_of(&approval.card_id),
        tool: approval.tool.clone(),
        summary: summarize(&approval.tool, &approval.input),
        input: approval.input.clone(),
        created_at: approval.created_at.clone(),
    }
}

fn account_view(app: &App, email: &str, usage: &Usage) -> AccountView {
    AccountView {
        email: email.to_string(),
        label: app.account_label(email),
        five_hour: usage.five_hour.as_ref().map(|w| w.pct),
        seven_day: usage.seven_day.as_ref().map(|w| w.pct),
        live: usage.is_live(),
        status: usage.status_label(),
        switch_at: app.cfg.accounts.switch_at,
        limits: limits(usage),
    }
}

const FIVE_HOUR_NAME: &str = "5 hours";
const SEVEN_DAY_NAME: &str = "7 days";

fn limit(name: &str, window: &Window) -> LimitView {
    LimitView {
        name: name.to_string(),
        pct: window.pct,
        resets_at: window.resets_at.map(|at| at.to_rfc3339()),
    }
}

fn limits(usage: &Usage) -> Vec<LimitView> {
    let shared = [
        (FIVE_HOUR_NAME, &usage.five_hour),
        (SEVEN_DAY_NAME, &usage.seven_day),
    ]
    .into_iter()
    .filter_map(|(name, window)| window.as_ref().map(|w| limit(name, w)));
    let per_model = usage
        .models
        .iter()
        .map(|model| limit(&format!("{} · 7 days", model.name), &model.window));
    shared.chain(per_model).collect()
}

pub fn card_detail(store: &Store, id: &str) -> Result<Option<CardDetail>> {
    let Some(card) = store.card(id)? else {
        return Ok(None);
    };
    let events = store
        .events(id, DETAIL_EVENTS)?
        .into_iter()
        .map(|e| EventView {
            at: e.at,
            kind: e.kind,
            text: e.text,
        })
        .collect();
    Ok(Some(CardDetail {
        id: card.id,
        title: card.title,
        url: card.url,
        reason: card.reason,
        outside_status: card.outside_status,
        brief: card.brief,
        events,
    }))
}

pub fn summarize(tool: &str, input: &str) -> String {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(input) else {
        return clip(input.trim());
    };
    if let Some(command) = fields.get("command").and_then(Value::as_str) {
        return clip(command);
    }
    let short = tool.rsplit("__").next().unwrap_or(tool);
    let target = [
        "channel_id",
        "channel",
        "issueIdOrKey",
        "issue_key",
        "to",
        "pageId",
    ]
    .iter()
    .find_map(|key| fields.get(*key).and_then(Value::as_str));
    let body = [
        "text",
        "message",
        "body",
        "comment",
        "commentBody",
        "content",
    ]
    .iter()
    .find_map(|key| fields.get(*key).and_then(Value::as_str));
    match (target, body) {
        (Some(target), Some(body)) => format!("{short} to {target}: {}", clip(body)),
        (None, Some(body)) => format!("{short}: {}", clip(body)),
        _ => fields
            .iter()
            .take(SUMMARY_FIELDS)
            .map(|(key, value)| {
                let shown = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_string);
                format!("{key}: {}", clip(&shown))
            })
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn clip(text: &str) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.chars().count() <= SUMMARY_VALUE_LIMIT {
        return single;
    }
    let cut: String = single.chars().take(SUMMARY_VALUE_LIMIT).collect();
    format!("{cut}…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CardState;
    use serde_json::json;

    #[test]
    fn the_snapshot_has_columns_approvals_and_autonomy() {
        let mut app = crate::app::tests::app();
        app.store.set_state("c", CardState::NeedsYou).unwrap();
        app.store
            .insert_approval(&Approval {
                id: "a1".into(),
                card_id: "c".into(),
                tool: "Bash".into(),
                input: json!({"command": "gh pr merge 412"}).to_string(),
                created_at: "2026-11-06T10:00:00+05:45".into(),
            })
            .unwrap();
        app.reload().unwrap();
        let snapshot = build(&app);
        let card = &snapshot.cards[0];
        assert_eq!(card.column, "needs_you");
        assert_eq!(card.state_label, "Needs you");
        assert!(card.unseen);
        assert_eq!(snapshot.approvals[0].card_title, "Card");
        assert_eq!(snapshot.approvals[0].summary, "gh pr merge 412");
        assert_eq!(snapshot.autonomy, "ask");
        assert_eq!(snapshot.workers.max, app.cfg.max_workers);
        assert!(snapshot.account.is_none());
        let text = serde_json::to_value(&snapshot).unwrap();
        assert!(text.get("windows").is_none());
    }

    #[test]
    fn summaries_read_like_the_action() {
        let slack = json!({"channel_id": "C123", "text": "PR #412 is\nready"}).to_string();
        assert_eq!(
            summarize("mcp__claude_ai_Slack__slack_send_message", &slack),
            "slack_send_message to C123: PR #412 is ready"
        );
        let other = json!({"a": 1, "b": "two"}).to_string();
        assert_eq!(summarize("Tool", &other), "a: 1\nb: two");
        assert_eq!(summarize("Tool", "not json"), "not json");
        let long = "x".repeat(400);
        assert!(summarize("Bash", &json!({"command": long}).to_string()).ends_with('…'));
    }

    #[test]
    fn card_detail_has_the_brief_and_newest_events() {
        let app = crate::app::tests::app();
        app.store.add_event("c", "start", "started").unwrap();
        let detail = card_detail(&app.store, "c").unwrap().unwrap();
        assert_eq!(detail.brief, "do it");
        assert_eq!(detail.events[0].text, "started");
        assert!(card_detail(&app.store, "missing").unwrap().is_none());
    }

    #[test]
    fn the_snapshot_lists_boards_and_each_card_names_its_board() {
        let mut app = crate::app::tests::app();
        let mut cfg = app.cfg.clone();
        cfg.boards.insert(
            "work".into(),
            crate::boards::BoardConfig {
                name: Some("Work".into()),
                color: Some(crate::boards::BoardColor::Rose),
                max_workers: Some(2),
                ..Default::default()
            },
        );
        app.apply_config(cfg);
        app.store.move_to_board("c", "work").unwrap();
        app.reload().unwrap();
        let snap = build(&app);
        let keys: Vec<&str> = snap.boards.iter().map(|b| b.key.as_str()).collect();
        assert_eq!(keys, vec![MAIN_BOARD, "work"]);
        let work = &snap.boards[1];
        assert_eq!(work.color, "#e86a9e");
        assert_eq!(work.cap, Some(2));
        assert_eq!(work.cards, 1);
        assert_eq!(snap.cards[0].board, "work");
        assert_eq!(snap.cards[0].board_name.as_deref(), Some("Work"));
    }

    #[test]
    fn one_board_adds_no_board_names() {
        let app = crate::app::tests::app();
        let snap = build(&app);
        assert_eq!(snap.boards.len(), 1);
        assert_eq!(snap.cards[0].board, MAIN_BOARD);
        assert!(snap.cards[0].board_name.is_none());
    }
}
