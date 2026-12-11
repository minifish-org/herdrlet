use std::{cell::Cell, rc::Rc};

use nsh_core::{
    element::{
        desktop::{MenuItem, popup_menu},
        input,
    },
    prelude::*,
};
use nsh_ghostty::GhosttyTerminalApi;

use super::{WindowState, color, settings};

pub(super) fn enabled() -> bool {
    cfg!(target_os = "macos") && !settings().frontend.is_tui()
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
            drop(set_clipboard(selection));
        }
    }
}

pub(super) fn paste(state: WindowState) {
    if !state.attached.get_untracked() {
        return;
    }
    let generation = state.generation.get_untracked();
    let clip = clipboard_string();
    spawn(async move {
        let text = clip.await;
        if state.generation.get_untracked() == generation
            && let Some(api) = attached_terminal(state)
        {
            api.paste(text);
        }
    });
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
        api.clear_search();
    }
    state.find.reset();
    state.focus_terminal();
}

fn find_match(state: WindowState, earlier: bool) {
    if !state.find.query.with_untracked(String::is_empty)
        && let Some(api) = attached_terminal(state)
    {
        let found = if earlier {
            api.find_next()
        } else {
            api.find_prev()
        };
        state.find.no_matches.set(!found);
    }
}

pub(super) fn bind_keys(state: WindowState, blocked: Memo<bool>, shortcuts: KeyOptions) {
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
                        let matches = api.search(query.to_owned());
                        find.no_matches.set(!query.is_empty() && matches == 0);
                    }
                })
                .on_submit(move |_: &str| find_match(state, true))
                .on_key_press(move |key: &str| {
                    if key == "Escape" {
                        close_find(state);
                    }
                })
                .min_w(px(0.0))
                .flex_1()
                .h(px(23.0))
                .px(px(7.0))
                .text_size(px(12.0))
                .text_color(color(235, 240, 248))
                .bg(color(35, 42, 53))
                .rounded(px(5.0)),
        )
        .child(when(
            move || find.no_matches.get(),
            || {
                text("No matches")
                    .text_size(px(12.0))
                    .text_color(color(181, 192, 208))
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
        .hover(|style| style.bg(color(44, 54, 70)))
        .child(
            text(symbol)
                .text_size(px(14.0))
                .text_color(color(235, 240, 248)),
        )
}

#[derive(Clone, Copy)]
enum Action {
    Copy,
    Paste,
    SelectAll,
    Find,
    Top,
    Bottom,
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
            Some(Action::Paste) => paste(state),
            Some(Action::SelectAll) => api.select_all(),
            Some(Action::Find) => {
                open_find(state);
                return;
            }
            Some(Action::Top) => api.scroll_to_top(),
            Some(Action::Bottom) => api.scroll_to_bottom(),
            None => {}
        }
        state.focus_terminal();
    });
}
