use nsh_core::{keymap::Modifiers, platform::Lifecycle, prelude::*};
use nsh_ghostty::GhosttyTerminalApi;

use super::{Font, Typography, WindowState, colors, typography::MAX_CONTROL_SCALE};

#[derive(Clone, Copy)]
pub(super) struct Session {
    suspended: Signal<bool>,
}

impl Session {
    pub(super) fn new() -> Self {
        Self {
            suspended: signal(false),
        }
    }

    pub(super) fn observe_lifecycle(self, state: WindowState) {
        effect(move || match lifecycle() {
            Lifecycle::Background if !self.is_suspended() => {
                self.suspended.set(true);
                state.recover("App suspended");
                state.setup.suspend_remote();
            }
            Lifecycle::Active if self.is_suspended() => {
                state.setup.resume_remote();
                self.suspended.set(false);
            }
            _ => {}
        });
        let previous_route = stored(None);
        effect(move || {
            let route = network();
            if previous_route
                .replace(Some(route.kind))
                .is_some_and(|previous| previous != route.kind)
                && route.online()
                && !self.is_suspended()
            {
                state.setup.retry_remote();
            }
        });
    }

    pub(super) fn is_suspended(self) -> bool {
        self.suspended.get_untracked()
    }
}

pub(super) fn keyboard_keys(state: WindowState) -> View {
    let mut keys = view().flex_row().h(px(44.0)).flex_shrink_0().gap(px(3.0));
    for (label, description, dom_key, dom_code, ctrl) in [
        ("Esc", "Esc", "Escape", "Escape", false),
        ("Tab", "Tab", "Tab", "Tab", false),
        ("^C", "Ctrl+C", "c", "KeyC", true),
        ("⇧↵", "New Line (Ctrl+J)", "j", "KeyJ", true),
        ("←", "Left", "ArrowLeft", "ArrowLeft", false),
        ("↑", "Up", "ArrowUp", "ArrowUp", false),
        ("↓", "Down", "ArrowDown", "ArrowDown", false),
        ("→", "Right", "ArrowRight", "ArrowRight", false),
    ] {
        keys = keys.child(key(label, description, move || {
            if state.attached.get_untracked()
                && let Some(api) = state.terminal.api::<GhosttyTerminalApi>()
            {
                api.send_key(
                    dom_key,
                    dom_code,
                    Modifiers {
                        ctrl,
                        ..Default::default()
                    },
                );
            }
        }));
    }
    keys.child(key("Paste", "Paste", move || {
        super::paste::clipboard(state)
    }))
    .child(when(
        || keyboard_height().0 > 0.0,
        || key("⌄", "Hide Keyboard", dismiss_keyboard),
    ))
}

fn key(label: &'static str, description: &'static str, press: impl Fn() + 'static) -> View {
    view()
        .role(AccessibilityRole::Button)
        .label(description)
        .on_press(press)
        .h_full()
        .flex_1()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(colors::CONTROL)
        .child(
            text(label)
                .typography(Font::Label)
                // The 44 pt key row must fit up to ten labels, including Paste.
                .max_font_size_multiplier(MAX_CONTROL_SCALE)
                .w_full()
                .text_center()
                .number_of_lines(1)
                .shrink_to_fit(0.5)
                .text_color(colors::TEXT),
        )
}
