use nsh_core::prelude::*;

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

pub(super) fn indicator(status: Memo<Activity>) -> impl IntoElement {
    let halo = animated_value(1.0);
    effect(move || {
        let (duration, repeating) = match status.get() {
            Activity::Working => (1_400.0, true),
            Activity::Blocked => (2_200.0, true),
            Activity::Done | Activity::Error => (560.0, false),
            Activity::Idle | Activity::Unreported => {
                halo.set(1.0);
                return;
            }
        };
        if reduce_motion() {
            halo.set(1.0);
            return;
        }

        halo.set(0.0);
        let animation = Animation::timing(&halo, 1.0, Timing::new(duration, Easing::EaseOut));
        let animation = if repeating {
            animation.looped(None)
        } else {
            animation
        };
        let _ = animation.start();
        cleanup(move || animation.stop());
    });

    view()
        .relative()
        .size(px(16.0))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .pointer_events(PointerEvents::None)
        .child(
            view()
                .absolute()
                .size(px(7.0))
                .rounded_full()
                .bg(move || status.get().color())
                .bind_opacity(&halo.interpolate(&[0.0, 1.0], &[0.40, 0.0]))
                .bind_scale(&halo.interpolate(&[0.0, 1.0], &[1.0, 2.2])),
        )
        .child(
            view()
                .size(px(7.0))
                .rounded_full()
                .bg(move || status.get().color()),
        )
}
