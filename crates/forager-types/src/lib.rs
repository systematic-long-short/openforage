use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The reason the judge records when a person stops an experiment, from the command line or the terminal UI.
pub const STOP_REASON: &str = "stopped by a person at the terminal";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Done,
    Failed,
    BadInput,
    NeedsAction,
    ServerUnavailable,
    BudgetUsedUp,
}

impl Exit {
    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            Self::Done => 0,
            Self::Failed => 1,
            Self::BadInput => 2,
            Self::NeedsAction => 3,
            Self::ServerUnavailable => 4,
            Self::BudgetUsedUp => 5,
        }
    }

    #[must_use]
    pub fn from_kind(kind: &str) -> Self {
        match kind {
            "bad_input" => Self::BadInput,
            "needs_action" => Self::NeedsAction,
            "server_unavailable" => Self::ServerUnavailable,
            "budget_used_up" => Self::BudgetUsedUp,
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Call<'a> {
    pub id: u64,
    pub call: &'a str,
    pub args: Value,
}

#[derive(Debug, Deserialize)]
pub struct Reply {
    pub id: u64,
    pub ok: bool,
    #[serde(default)]
    pub value: Value,
    #[serde(default)]
    pub error: Option<Failure>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Failure {
    pub kind: String,
    pub message: String,
}

impl Failure {
    #[must_use]
    pub fn new(kind: &str, message: &str) -> Self {
        Self {
            kind: kind.to_owned(),
            message: message.to_owned(),
        }
    }
}
