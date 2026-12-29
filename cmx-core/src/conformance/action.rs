//! The planned action for one target, as version-guard and install-e2e record it.

use serde::Serialize;

use crate::skill_install::TargetAction;

fn action_kind(action: &TargetAction) -> &'static str {
    match action {
        TargetAction::Install => "install",
        TargetAction::Update { .. } => "update",
        TargetAction::Skip => "skip",
        TargetAction::DriftedSkip { .. } => "drifted-skip",
        TargetAction::RefuseNewer { .. } => "refuse-newer",
        TargetAction::Downgrade { .. } => "downgrade",
    }
}

#[derive(Serialize)]
pub(super) struct ActionSnapshot {
    pub(super) kind: String,
    pub(super) from: Option<String>,
    pub(super) installed: Option<String>,
    will_write: bool,
    blocked: bool,
}

pub(super) fn snapshot_action(action: &TargetAction) -> ActionSnapshot {
    match action {
        TargetAction::Install | TargetAction::Skip => ActionSnapshot {
            kind: action_kind(action).to_string(),
            from: None,
            installed: None,
            will_write: action.will_write(),
            blocked: action.is_blocked(),
        },
        TargetAction::Update { from } => ActionSnapshot {
            kind: action_kind(action).to_string(),
            from: from.clone(),
            installed: None,
            will_write: action.will_write(),
            blocked: action.is_blocked(),
        },
        TargetAction::DriftedSkip { installed } | TargetAction::RefuseNewer { installed } => {
            ActionSnapshot {
                kind: action_kind(action).to_string(),
                from: None,
                installed: Some(installed.clone()),
                will_write: action.will_write(),
                blocked: action.is_blocked(),
            }
        }
        TargetAction::Downgrade { from } => ActionSnapshot {
            kind: action_kind(action).to_string(),
            from: Some(from.clone()),
            installed: None,
            will_write: action.will_write(),
            blocked: action.is_blocked(),
        },
    }
}
