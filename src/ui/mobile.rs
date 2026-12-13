use std::time::{Duration, Instant};

use nsh_core::{keymap::Modifiers, platform::Lifecycle, prelude::*};
use nsh_ghostty::GhosttyTerminalApi;

use crate::hosts::Host;

use super::{TerminalTarget, WindowState, colors};

#[derive(Clone, Copy)]
pub(super) struct Session {
    suspended: Signal<bool>,
    pending: Stored<Option<(TerminalTarget, Instant)>>,
}

impl Session {
    pub(super) fn new() -> Self {
        Self {
            suspended: signal(false),
            pending: stored(None),
        }
    }

    pub(super) fn observe_lifecycle(self, state: WindowState) {
        effect(move || match lifecycle() {
            Lifecycle::Background if !self.is_suspended() => {
                self.suspended.set(true);
                self.restore_current(state);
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

    pub(super) fn restore_current(self, state: WindowState) {
        let Some(target) = state.selected.get_untracked() else {
            return;
        };
        self.pending
            .replace(Some((target, Instant::now() + Duration::from_millis(200))));
        state.viewer.replace(None);
        state.attached.set(false);
        state.screen_grid.set(None);
        state.notice.set("Reconnecting…".into());
    }

    pub(super) fn restore(self, state: WindowState) -> bool {
        if state.setup.editing_ssh.get_untracked() || state.viewport.get_untracked().is_none() {
            return false;
        }
        let Some((target, retry_at)) = self.pending.get() else {
            return false;
        };
        if Instant::now() < retry_at {
            return false;
        }
        let Some(machine) = state.setup.machine(&target.host) else {
            self.clear_restore();
            return false;
        };
        let (connected, available, notice) = machine.listing.with_untracked(|listing| {
            (
                listing.connected,
                listing
                    .terminals
                    .get(&target.address)
                    .is_some_and(|terminal| terminal.available()),
                listing.notice.clone(),
            )
        });
        if connected && available {
            let show_hosts = state.narrow_sidebar_open.get_untracked();
            state.start_attachment(target, false);
            state.narrow_sidebar_open.set(show_hosts);
            true
        } else if connected {
            self.clear_restore();
            state.detach("Terminal has ended");
            true
        } else {
            if let Some(notice) = notice
                && state.notice.get_untracked() != notice
            {
                state.notice.set(notice);
            }
            false
        }
    }

    pub(super) fn clear_restore(self) {
        self.pending.replace(None);
    }

    pub(super) fn forget(self, host: &Host) {
        self.pending.with(|target| {
            if target
                .as_ref()
                .is_some_and(|(target, _)| &target.host == host)
            {
                *target = None;
            }
        });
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
        .child(text(label).text_size(px(12.0)).text_color(colors::TEXT))
}
