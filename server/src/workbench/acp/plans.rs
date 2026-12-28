//! A plan the user is asked to approve: what they can answer.

use serde_json::{json, Value};

use crate::workbench::protocol::Command;

pub const APPROVE: &str = "approve";
pub const REQUEST_CHANGES: &str = "request_changes";

/// The answers a proposed plan offers.
pub fn actions() -> Value {
    json!([
        {"id":APPROVE,"kind":"approve","label":"Approve plan","description":"Approve the plan and continue."},
        {"id":REQUEST_CHANGES,"kind":"request_changes","label":"Request changes","acceptsFeedback":true,"description":"Keep planning and revise it."}
    ])
}

/// What the user answered to a plan.
#[derive(Debug, PartialEq)]
pub enum PlanAnswer {
    Approved,
    /// The changes they asked for.
    Changes(String),
}

impl PlanAnswer {
    /// The answer `command` carries.
    pub fn of(command: &Command) -> Result<Self, String> {
        let response = command.at("response");
        match response["actionId"].as_str().ok_or("plan action is required")? {
            APPROVE => Ok(Self::Approved),
            REQUEST_CHANGES => response["feedback"]
                .as_str()
                .filter(|text| !text.trim().is_empty())
                .map(|text| Self::Changes(text.to_string()))
                .ok_or_else(|| "plan feedback is required".to_string()),
            action => Err(format!("unknown plan action {action}")),
        }
    }

    pub fn action(&self) -> &'static str {
        match self {
            Self::Approved => APPROVE,
            Self::Changes(_) => REQUEST_CHANGES,
        }
    }

    pub fn feedback(&self) -> Option<&str> {
        match self {
            Self::Approved => None,
            Self::Changes(feedback) => Some(feedback),
        }
    }

    /// How the plan's card is closed.
    pub fn status(&self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Changes(_) => "changes_requested",
        }
    }
}
