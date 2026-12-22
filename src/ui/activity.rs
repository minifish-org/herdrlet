use super::colors;
use crate::core::Terminal;
use nsh_core::prelude::AdaptiveColor;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(super) fn elapsed(now: u64, since: Option<u64>) -> String {
    let Some(ms) = since.and_then(|t| now.checked_sub(t)) else {
        return String::new();
    };
    let minutes = ms / 60_000;
    match minutes {
        0 => " <1m".into(),
        1..60 => format!(" {minutes}m"),
        60..1440 => format!(" {}h", minutes / 60),
        _ => format!(" {}d", minutes / 1440),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Activity {
    Unreported,
    Idle,
    Working,
    Queued,
    Blocked,
    Done,
    Error,
}

impl Activity {
    pub(super) fn for_terminal(t: &Terminal) -> Self {
        let reported = Self::from_report(t.status.as_ref().map(|s| s.state.as_str()));
        match (reported, t.seen()) {
            (Self::Idle | Self::Done, Some(seen)) if t.turn > seen => Self::Done,
            (Self::Idle | Self::Done, Some(_)) => Self::Idle,
            _ => reported,
        }
    }

    pub(super) fn description(self, t: &Terminal) -> String {
        let Some(status) = &t.status else {
            return String::new();
        };
        let label = match (self, status.kind.as_deref()) {
            (Self::Blocked, Some("permission")) => "Approve",
            (Self::Blocked, Some("question")) => "Question",
            (Self::Blocked, Some("auth")) => "Sign in",
            _ => self.label().unwrap_or_default(),
        };
        match (self, status.progress) {
            (Self::Working | Self::Blocked, Some(n @ 0..=100)) => format!("{label} {n}%"),
            _ => label.to_string(),
        }
    }

    fn from_report(state: Option<&str>) -> Self {
        match state {
            Some("idle") => Self::Idle,
            Some("working") => Self::Working,
            Some("queued") => Self::Queued,
            Some("blocked") => Self::Blocked,
            Some("done") => Self::Done,
            Some("error") => Self::Error,
            _ => Self::Unreported,
        }
    }

    pub(super) fn label(self) -> Option<&'static str> {
        match self {
            Self::Unreported => None,
            Self::Idle => Some("Idle"),
            Self::Working => Some("Working"),
            Self::Queued => Some("Queued"),
            Self::Blocked => Some("Needs attention"),
            Self::Done => Some("Done"),
            Self::Error => Some("Error"),
        }
    }

    pub(super) fn color(self) -> AdaptiveColor {
        match self {
            Self::Unreported => colors::MUTED,
            Self::Idle => colors::IDLE,
            Self::Working => colors::RUNNING,
            Self::Queued => colors::QUEUED,
            Self::Blocked => colors::BLOCKED,
            Self::Done => colors::COMPLETED,
            Self::Error => colors::FAILED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_seen_is_not_zero_and_attention_takes_precedence() {
        let mut t: Terminal = serde_json::from_value(serde_json::json!({
            "address":"t1", "state":"live", "turn":1, "status":{"state":"idle"}
        }))
        .unwrap();
        assert_eq!(Activity::for_terminal(&t), Activity::Idle);
        t = serde_json::from_value(serde_json::json!({
            "address":"t1", "state":"live", "turn":1, "status":{"state":"idle"},
            "labels":{"herdr.seen":"0"}
        }))
        .unwrap();
        assert_eq!(Activity::for_terminal(&t), Activity::Done);
        for (state, expected) in [
            ("working", Activity::Working),
            ("queued", Activity::Queued),
            ("blocked", Activity::Blocked),
            ("error", Activity::Error),
        ] {
            t.status.as_mut().unwrap().state = state.into();
            assert_eq!(Activity::for_terminal(&t), expected);
        }
        assert_eq!(elapsed(179999, Some(60000)), " 1m");
        assert!(elapsed(100, Some(101)).is_empty());
        assert!(elapsed(100, None).is_empty());
    }
}
