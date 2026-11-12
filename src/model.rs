use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CardState {
    #[default]
    Inbox,
    Queued,
    Running,
    NeedsYou,
    Review,
    Done,
    Failed,
    Stopped,
}

impl CardState {
    pub const BOARD_ORDER: [CardState; 8] = [
        CardState::NeedsYou,
        CardState::Running,
        CardState::Queued,
        CardState::Review,
        CardState::Inbox,
        CardState::Stopped,
        CardState::Failed,
        CardState::Done,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            CardState::Inbox => "inbox",
            CardState::Queued => "queued",
            CardState::Running => "running",
            CardState::NeedsYou => "needs_you",
            CardState::Review => "review",
            CardState::Done => "done",
            CardState::Failed => "failed",
            CardState::Stopped => "stopped",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            CardState::Inbox => "Inbox",
            CardState::Queued => "Queued",
            CardState::Running => "Running",
            CardState::NeedsYou => "Needs you",
            CardState::Review => "Review",
            CardState::Done => "Done",
            CardState::Failed => "Failed",
            CardState::Stopped => "Stopped",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        CardState::BOARD_ORDER
            .into_iter()
            .find(|s| s.as_str() == raw)
    }

    pub fn has_live_worker(self) -> bool {
        matches!(self, CardState::Running | CardState::NeedsYou)
    }

    pub fn can_start(self) -> bool {
        matches!(
            self,
            CardState::Inbox | CardState::Stopped | CardState::Failed
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Autonomy {
    #[default]
    Ask,
    Autopilot,
    Autonomous,
}

impl Autonomy {
    pub fn as_str(self) -> &'static str {
        match self {
            Autonomy::Ask => "ask",
            Autonomy::Autopilot => "autopilot",
            Autonomy::Autonomous => "autonomous",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "ask" => Some(Autonomy::Ask),
            "autopilot" => Some(Autonomy::Autopilot),
            "autonomous" => Some(Autonomy::Autonomous),
            _ => None,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Autonomy::Ask => Autonomy::Autopilot,
            Autonomy::Autopilot => Autonomy::Autonomous,
            Autonomy::Autonomous => Autonomy::Ask,
        }
    }
}

pub const OWN_SOURCE: &str = "own";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CardKind {
    Code,
    Review,
    Reply,
    #[default]
    Admin,
}

impl CardKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CardKind::Code => "code",
            CardKind::Review => "review",
            CardKind::Reply => "reply",
            CardKind::Admin => "admin",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "code" => CardKind::Code,
            "review" => CardKind::Review,
            "reply" => CardKind::Reply,
            _ => CardKind::Admin,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Card {
    pub id: String,
    pub source: String,
    pub title: String,
    pub url: String,
    pub rank: i64,
    pub reason: String,
    pub kind: CardKind,
    pub repo: Option<String>,
    pub brief: String,
    pub brief_edited: bool,
    pub state: CardState,
    pub autonomy: Option<Autonomy>,
    pub worktree: Option<String>,
    pub window: Option<String>,
    pub session_id: Option<String>,
    pub step: Option<String>,
    pub outside_status: String,
    pub updated_at: String,
    pub moved_at: Option<String>,
    pub account: Option<String>,
    pub board: String,
}

impl Card {
    pub fn effective_autonomy(&self, board: Autonomy) -> Autonomy {
        self.autonomy.unwrap_or(board)
    }

    pub fn board_key(&self) -> &str {
        if self.board.is_empty() {
            crate::boards::MAIN_BOARD
        } else {
            &self.board
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkItem {
    pub id: String,
    pub source: String,
    pub title: String,
    #[serde(default)]
    pub url: String,
    pub rank: i64,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub kind: CardKind,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub brief: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub at: String,
    pub kind: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    pub id: String,
    pub card_id: String,
    pub tool: String,
    pub input: String,
    pub created_at: String,
}
