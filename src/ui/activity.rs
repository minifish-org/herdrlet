use nsh_core::prelude::AdaptiveColor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Activity {
    Unreported,
    Idle,
    Working,
    Blocked,
    Done,
    Error,
}

impl Activity {
    pub(super) fn from_report(state: Option<&str>) -> Self {
        match state {
            Some("idle") => Self::Idle,
            Some("working") => Self::Working,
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
            Self::Blocked => Some("Needs attention"),
            Self::Done => Some("Done"),
            Self::Error => Some("Error"),
        }
    }

    pub(super) fn color(self) -> AdaptiveColor {
        let (light, dark) = match self {
            Self::Unreported => (0x596778, 0x666c76),
            Self::Idle => (0x415e4d, 0x89a491),
            Self::Working => (0x235d7b, 0x79b8dd),
            Self::Blocked => (0x794c11, 0xe0b575),
            Self::Done => (0x2e6244, 0x95c7a4),
            Self::Error => (0x9a394b, 0xe68c96),
        };
        AdaptiveColor::rgb(light, dark)
    }
}
