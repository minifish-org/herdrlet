use std::{cell::Cell, rc::Rc};

use nsh_core::{
    element::{
        desktop::{MenuItem, popup_menu},
        input,
    },
    keymap::{Keystroke, Modifiers, OverFocused, When},
    prelude::*,
};
use nsh_ghostty::{GhosttyTerminal, GhosttyTerminalApi};

use super::{TerminalTarget, WindowState, colors, settings, terminal_choices};

pub(super) fn enabled() -> bool {
    cfg!(target_os = "macos") && !settings().frontend.is_tui()
}

// Let Ghostty encode these keys in the program's negotiated keyboard mode.
// NSH also binds F2 and Alt+Up, and modified Return can blur its input.
pub(super) fn tui_keys(panel: View, terminal: ComponentRef<GhosttyTerminal>) -> View {
    let area = element_ref();
    let focused = signal(false);
    area.on_focus_in(move || focused.set(true));
    area.on_focus_out(move || focused.set(false));
    effect(move || {
        if !focused.get() {
            return;
        }
        let options = KeyOptions {
            when: When::Always,
            for_focus: true,
            over_focused: OverFocused::Always,
            repeat: true,
            ..Default::default()
        };
        for (stroke, key) in [
            // NSH 0.10 selects the hidden field on Enter, but its TUI
            // doesn't implement InsertText(""). The next typed character
            // would be mistaken for the missing clear notification.
            ("enter", "Enter"),
            ("shift+enter", "Enter"),
            ("alt+enter", "Enter"),
            ("alt+up", "ArrowUp"),
            ("F2", "F2"),
        ] {
            let mods = Keystroke::parse_with(stroke, apple_keys())
                .unwrap()
                .modifiers;
            on_key_with(stroke, options, move |_| {
                if let Some(api) = terminal.api::<GhosttyTerminalApi>() {
                    api.send_key(key, key, mods);
                }
            });
        }
    });
    panel.element_ref(&area)
}

#[derive(Clone, Copy)]
pub(super) struct Find {
    pub(super) open: Signal<bool>,
    pub(super) focused: Signal<bool>,
    pub(super) focus_pending: Signal<bool>,
    field: ElementRef,
    query: Signal<String>,
    no_matches: Signal<bool>,
}

impl Find {
    pub(super) fn new() -> Self {
        Self {
            open: signal(false),
            focused: signal(false),
            focus_pending: signal(false),
            field: element_ref(),
            query: signal(String::new()),
            no_matches: signal(false),
        }
    }

    pub(super) fn reset(self) {
        self.open.set(false);
        self.focused.set(false);
        self.focus_pending.set(false);
        self.query.set(String::new());
        self.no_matches.set(false);
    }
}

fn attached_terminal(state: WindowState) -> Option<Rc<GhosttyTerminalApi>> {
    state
        .attached
        .get_untracked()
        .then(|| state.terminal.api::<GhosttyTerminalApi>())
        .flatten()
}

pub(super) fn copy(state: WindowState) {
    if let Some(api) = attached_terminal(state) {
        let selection = api.selection_text();
        if !selection.is_empty() {
            drop(set_clipboard_text(selection));
        } else if enabled() && state.terminal_focused.get_untracked() {
            // An application can own the selection. Let Ghostty encode the
            // actual Command shortcut. Ctrl+C could interrupt the program.
            api.send_key(
                "c",
                "KeyC",
                Modifiers {
                    cmd: true,
                    ..Default::default()
                },
            );
        }
    }
}

fn open_find(state: WindowState) {
    if attached_terminal(state).is_some() {
        state
            .find
            .focus_pending
            .set(!state.find.focused.get_untracked());
        state.find.open.set(true);
        state.find.field.focus();
    }
}

fn close_find(state: WindowState) {
    if let Some(api) = attached_terminal(state) {
        api.search("");
    }
    let transfer = state.find.focused.get_untracked() && !state.terminal_focused.get_untracked();
    state.find.reset();
    // NSH posts the sink's focus event on the next turn. Treat the handoff
    // as continuous, including the interval after Escape closes the field.
    state.find.focus_pending.set(transfer);
    state.focus_terminal();
}

fn find_match(state: WindowState, earlier: bool) {
    if !state.find.query.with_untracked(String::is_empty)
        && let Some(api) = attached_terminal(state)
    {
        let found = api.find(earlier);
        state.find.no_matches.set(!found);
    }
}

// Follow the visible order, including pinned terminals within a host.
fn switch(state: WindowState, index: Option<usize>, backwards: bool) {
    let collapsed = state.collapsed_hosts.get_untracked();
    let mut targets = Vec::new();
    for machine in state.setup.machines.get_untracked() {
        if collapsed.contains(&machine.host) {
            continue;
        }
        machine.listing.with_untracked(|list| {
            if list.connected {
                targets.extend(terminal_choices(list).map(|(t, _)| TerminalTarget {
                    host: machine.host.clone(),
                    address: t.address.clone(),
                    identity: t.identity(&list.core_id),
                }));
            }
        });
    }
    if targets.is_empty() {
        return;
    }
    let current = state
        .selected
        .with_untracked(|s| targets.iter().position(|t| Some(t) == s.as_ref()));
    let n = targets.len();
    let next = index.unwrap_or_else(|| {
        if backwards {
            (current.unwrap_or(0) + n - 1) % n
        } else {
            current.map_or(0, |i| (i + 1) % n)
        }
    });
    if let Some(target) = targets.get(next) {
        state.attach(target.clone());
    }
}

pub(super) fn bind_keys(
    state: WindowState,
    blocked: Memo<bool>,
    shortcuts: KeyOptions,
    toggle_sidebar: impl Fn() + 'static,
) {
    on_key_with("mod+b", shortcuts, move |_| {
        if !state.menu_open.get_untracked() {
            toggle_sidebar();
        }
    });
    for (key, back) in [("mod+[", true), ("mod+]", false)] {
        on_key_with(key, shortcuts, move |_| {
            if !blocked.get_untracked() {
                switch(state, None, back);
            }
        });
    }
    for i in 1..=9 {
        on_key_with(&format!("mod+{i}"), shortcuts, move |_| {
            if !blocked.get_untracked() {
                switch(state, Some(i - 1), false);
            }
        });
    }
    for (key, delta) in [
        ("mod+=", 1.),
        ("mod+shift+=", 1.),
        ("mod+-", -1.),
        ("mod+0", 0.),
    ] {
        on_key_with(
            key,
            KeyOptions {
                repeat: true,
                ..shortcuts
            },
            move |_| {
                if !blocked.get_untracked() {
                    state.font_size.update(|n| {
                        *n = if delta == 0. {
                            f32::from(super::DesktopPreferences::DEFAULT_FONT_SIZE)
                        } else {
                            (*n + delta).clamp(8., 32.)
                        }
                    });
                }
            },
        );
    }
    effect(move || {
        if blocked.get() || !state.attached.get() {
            return;
        }
        on_key_with("mod+f", shortcuts, move |_| open_find(state));
        if !state.find.focused.get() {
            on_key_with("mod+a", shortcuts, move |_| {
                if let Some(api) = attached_terminal(state) {
                    api.select_all();
                }
            });
        }
        if state.find.open.get() {
            on_key_with("mod+g", shortcuts, move |_| find_match(state, true));
            on_key_with("mod+shift+g", shortcuts, move |_| find_match(state, false));
        }
        if state.find.focused.get() {
            on_key_with("shift+enter", shortcuts, move |_| find_match(state, false));
            on_key_with("escape", shortcuts, move |_| close_find(state));
        }
    });
}

pub(super) fn find_bar(state: WindowState) -> impl IntoElement {
    let find = state.find;
    view()
        .style_with(move |style| {
            if find.open.get() {
                style
            } else {
                style.hidden()
            }
        })
        .accessibility_elements_hidden(move || !find.open.get())
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .child(
            input()
                .element_ref(&find.field)
                .select_text_on_focus(true)
                .label("Find in Terminal")
                .placeholder("Find in Terminal")
                .value(move || find.query.get())
                .on_focus(move || {
                    find.focused.set(true);
                    find.focus_pending.set(false);
                })
                .on_blur(move || find.focused.set(false))
                .on_change(move |query: &str| {
                    find.query.set(query.to_owned());
                    if let Some(api) = attached_terminal(state) {
                        let matches = api.search(query);
                        find.no_matches.set(!query.is_empty() && matches == 0);
                    }
                })
                .on_submit(move |_: &str| find_match(state, true))
                .min_w(px(0.0))
                .flex_1()
                .h(px(23.0))
                .px(px(7.0))
                .text_size(px(13.0))
                .text_color(colors::TEXT)
                .placeholder_color(|| color(colors::MUTED))
                .caret_color(|| color(colors::ACCENT))
                .selection_color(|| color(colors::SELECTED))
                .bg(colors::FIELD)
                .rounded(px(5.0)),
        )
        .child(when(
            move || find.no_matches.get(),
            || {
                text("No matches")
                    .text_size(px(13.0))
                    .text_color(colors::SECONDARY)
            },
        ))
        .child(find_button("↑", "Previous Match", move || {
            find_match(state, false)
        }))
        .child(find_button("↓", "Next Match", move || {
            find_match(state, true)
        }))
        .child(find_button("×", "Close Find", move || close_find(state)))
}

fn find_button(symbol: &'static str, label: &'static str, action: impl Fn() + 'static) -> View {
    view()
        .role(AccessibilityRole::Button)
        .label(label)
        .focusable(false)
        .on_press(action)
        .w(px(23.0))
        .h(px(23.0))
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .hover(|style| style.bg(colors::HOVER))
        .child(text(symbol).text_size(px(15.0)).text_color(colors::TEXT))
}

#[derive(Clone, Copy)]
enum Action {
    Copy,
    Paste,
    SelectAll,
    Find,
    Top,
    Bottom,
    OptionAsAlt(usize),
}

pub(super) fn open_menu(state: WindowState, generation: u64, has_selection: bool) {
    if state.generation.get_untracked() != generation || attached_terminal(state).is_none() {
        return;
    }
    let selected = Rc::new(Cell::new(None));
    state.menu_open.set(true);
    state.setup.await_result(async move {
        let item = |label, action| {
            let selected = Rc::clone(&selected);
            MenuItem::new(label).on_select(move || selected.set(Some(action)))
        };
        popup_menu(vec![
            item("Copy", Action::Copy).disabled(!has_selection),
            item("Paste", Action::Paste),
            item("Select All", Action::SelectAll),
            MenuItem::separator(),
            item("Find…", Action::Find),
            item("Scroll to Top", Action::Top),
            item("Scroll to Bottom", Action::Bottom),
            MenuItem::separator(),
            item("Use Left Option as Alt", Action::OptionAsAlt(0))
                .checked(state.option_as_alt.get_untracked()[0]),
            item("Use Right Option as Alt", Action::OptionAsAlt(1))
                .checked(state.option_as_alt.get_untracked()[1]),
        ])
        .await;
        state.menu_open.set(false);
        if state.generation.get_untracked() != generation {
            return;
        }
        let Some(api) = attached_terminal(state) else {
            return;
        };
        match selected.get() {
            Some(Action::Copy) => copy(state),
            Some(Action::Paste) => super::paste::clipboard(state),
            Some(Action::SelectAll) => api.select_all(),
            Some(Action::Find) => {
                open_find(state);
                return;
            }
            Some(Action::Top) => api.scroll_to_top(),
            Some(Action::Bottom) => api.scroll_to_bottom(),
            Some(Action::OptionAsAlt(i)) => {
                state.option_as_alt.update(|value| value[i] = !value[i])
            }
            None => {}
        }
        state.focus_terminal();
    });
}

#[cfg(all(test, feature = "tui", not(target_os = "ios")))]
#[test]
fn tui_keeps_terminal_focus_across_window_switches_and_modified_keys() {
    use crossterm::event::Event;
    use nsh_ghostty::{GhosttyTerminalEvent, ghostty_terminal};
    use nsh_platform_tui::RunEvent;
    use nsh_platform_tui::{App, AppView, Input, Root};
    use ratatui_core::{backend::TestBackend, terminal::Terminal};
    use std::time::{Duration, Instant};

    #[component]
    fn KeyFixture() -> impl IntoElement {
        let terminal = component_ref::<GhosttyTerminal>();
        tui_keys(view().flex_1(), terminal).child(
            ghostty_terminal()
                .tui(true)
                .component_ref(&terminal)
                .w_full()
                .h_full()
                .on_resize(move |_: &GhosttyTerminalEvent| {
                    let api = terminal.api::<GhosttyTerminalApi>().unwrap();
                    api.write_bytes(b"\x1b[>1u");
                    api.focus();
                })
                .on_input(move |bytes: &Vec<u8>| {
                    let api = terminal.api::<GhosttyTerminalApi>().unwrap();
                    api.write_bytes(bytes.escape_ascii().to_string().as_bytes());
                }),
        )
    }

    let mut app = AppView::default();
    app.load(App::Rust(Root::of::<KeyFixture>())).unwrap();
    let mut screen = Terminal::new(TestBackend::new(60, 10)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut sent = false;
    let mut next_line = false;
    loop {
        app.draw_terminal(&mut screen).unwrap();
        if !sent && screen.backend().cursor_visible() {
            sent = true;
            for active in [false, true] {
                let event = if active {
                    Event::FocusGained
                } else {
                    Event::FocusLost
                };
                if let RunEvent::Input(input) = crate::tui::route(event) {
                    app.handle(input);
                }
                assert_eq!(crate::tui::focused(), active);
                if !active {
                    assert!(matches!(
                        crate::tui::route(Event::Paste("hidden".into())),
                        RunEvent::Idle
                    ));
                }
                app.draw_terminal(&mut screen).unwrap();
            }
            for stroke in [
                "shift+enter",
                "x",
                "alt+enter",
                "y",
                "alt+ArrowUp",
                "F2",
                "z",
                "Enter",
            ] {
                app.handle(Input::Key {
                    key: stroke.rsplit('+').next().unwrap().into(),
                    modifiers: Keystroke::parse_with(stroke, true).unwrap().modifiers,
                    release: false,
                });
            }
        }
        let output: String = screen
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        let first = r"\x1b[13;2ux\x1b[13;3uy\x1b[1;3A\x1b[Qz\r";
        if !next_line && output.trim() == first {
            // Let the backend apply Enter's edits before typing the next command.
            next_line = true;
            for key in ["!", "p", "i"] {
                app.handle(Input::Key {
                    key: key.into(),
                    modifiers: Default::default(),
                    release: false,
                });
            }
        }
        if output.trim() == format!("{first}!pi") {
            break;
        }
        assert!(Instant::now() < deadline, "received {output:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
