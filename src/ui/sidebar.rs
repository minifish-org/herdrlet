use nsh_base::{HandleEdge, ResizeHandleState, alert_dialog, resize_handle};
use nsh_core::{
    element::desktop::{MenuItem, popup_menu_at},
    platform::Appearance,
    prelude::*,
};

use crate::{
    core::{Identity, Label},
    hosts::Host,
};

use super::{
    Font, LINE_HEIGHT, MIN_SIDEBAR_WIDTH, SIDEBAR_BORDER_WIDTH, SIDEBAR_BUTTON_WIDTH,
    SIDEBAR_RIGHT_INSET, TerminalTarget, Typography, WindowState,
    activity::{self, Activity},
    alerts, colors,
    connection::Machine,
    settings, terminal_choices, title_bar_height,
    typography::{MAX_CONTROL_SCALE, MAX_ROW_SCALE},
};

pub(super) fn terminal_sidebar(
    state: WindowState,
    width: Memo<f32>,
    max_width: Memo<f32>,
    preferred_width: Signal<f32>,
) -> View {
    let mobile = settings().frontend.is_mobile();
    let tui = settings().frontend.is_tui();
    let desktop = !mobile && !tui;
    let drag_start = stored(0.0);
    let divider_active = signal(false);
    let sidebar = view()
        .relative()
        .w(move || px(width.get()))
        .flex_shrink_0()
        .flex_col()
        .pt(title_bar_height)
        .bg(colors::SIDEBAR)
        .border_r(px(SIDEBAR_BORDER_WIDTH))
        .border_color(move || {
            if divider_active.get() {
                colors::ACCENT
            } else {
                colors::BORDER
            }
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .pl(px(15.0))
                .pr(px(SIDEBAR_RIGHT_INSET))
                .py(px(9.0))
                .child(
                    text("Hosts")
                        .when(mobile, |heading| {
                            heading.on_long_press(move || appearance_menu(state))
                        })
                        .when(!mobile, |heading| {
                            heading
                                .on_context_menu(move |_: &ContextMenuEvent| appearance_menu(state))
                        })
                        .flex_1()
                        .typography(Font::Section)
                        .text_color(if desktop {
                            colors::MUTED
                        } else {
                            colors::SECONDARY
                        }),
                )
                .child(add_button("Connect over SSH", move || {
                    state.setup.edit_ssh(String::new());
                })),
        )
        .child(
            scroll().flex_1().min_h(px(0.0)).child(
                view()
                    .flex_col()
                    .gap(px(if tui { LINE_HEIGHT } else { 9.0 }))
                    .pl(px(8.0))
                    .pr(px(SIDEBAR_RIGHT_INSET))
                    .pb(px(8.0))
                    .child(each(
                        state.setup.machines,
                        |machine| machine.host.clone(),
                        move |machine, _| machine_section(state, machine),
                    )),
            ),
        )
        .when(mobile, |sidebar| {
            sidebar.child(
                sidebar_button(button_text("Privacy Policy"), "Privacy Policy", || {
                    drop(open_url(
                        "https://github.com/minifish-org/herdrlet/blob/main/docs/privacy.md",
                    ));
                })
                .role(AccessibilityRole::Link)
                .self_start()
                .flex_shrink_0()
                .ml(px(9.0)),
            )
        })
        .child(when(
            move || !mobile,
            move || {
                resize_handle()
                    .edge(HandleEdge::Trailing)
                    .accessibility_label("Resize Sidebar")
                    .on_state_change(move |status: &ResizeHandleState| {
                        divider_active.set(*status != ResizeHandleState::Idle);
                    })
                    .on_drag_start(move || {
                        drag_start.replace(width.get_untracked());
                    })
                    .on_drag_move(move |offset: &Points| {
                        let max = max_width.get_untracked();
                        preferred_width
                            .set((drag_start.get() + offset.0).clamp(MIN_SIDEBAR_WIDTH, max));
                    })
                    .on_drag_end(move |_: &Points| state.focus_terminal())
            },
        ));
    #[cfg(feature = "tui")]
    let sidebar = sidebar.when(tui, |sidebar| sidebar.child(colors::tui::layer("sidebar")));
    sidebar
}

fn appearance_menu(state: WindowState) {
    if state.menu_open.get_untracked() || state.setup.editing_ssh.get_untracked() {
        return;
    }
    state.menu_open.set(true);
    state.setup.await_result(async move {
        let menu = alert_dialog()
            .action_sheet()
            .title("Appearance")
            .action("system", "System")
            .action("light", "Light")
            .action("dark", "Dark");
        // Only NSH's Apple alerts support a native text field.
        let menu = if cfg!(target_vendor = "apple") && !settings().frontend.is_tui() {
            menu.action("font", "Terminal Font…")
        } else {
            menu
        };
        let answer = menu.cancel("cancel", "Cancel").show().await;
        let mode = match answer.ok().and_then(|a| a.action).as_deref() {
            Some("system") => Some(Appearance::System),
            Some("light") => Some(Appearance::Light),
            Some("dark") => Some(Appearance::Dark),
            Some("font") => {
                super::typography::edit_terminal_font(state.font).await;
                None
            }
            _ => None,
        };
        if let Some(mode) = mode {
            state.setup.set_appearance(mode);
        }
        state.menu_open.set(false);
        state.focus_terminal();
    });
}

fn machine_section(state: WindowState, machine: ReadSignal<Machine>) -> View {
    let mobile = settings().frontend.is_mobile();
    let tui = settings().frontend.is_tui();
    let desktop = !mobile && !tui;
    let is_ssh = machine.with_untracked(|machine| matches!(&machine.host, Host::Ssh(_)));
    let expanded = computed(move || {
        machine.with(|machine| {
            state
                .collapsed_hosts
                .with(|collapsed| !collapsed.contains(&machine.host))
        })
    });
    let name = computed(move || machine.with(Machine::label));
    let connected = computed(move || machine.with(|machine| machine.listing.with(|l| l.connected)));
    let error =
        computed(move || machine.with(|machine| machine.listing.with(|l| l.notice.clone())));
    let status = computed(move || machine.with(|machine| state.setup.status_for(machine)));
    let rows = computed(move || {
        machine.with(|machine| {
            machine.listing.with(|list| {
                if !list.connected {
                    return Vec::new();
                }
                terminal_choices(list)
                    .map(|(terminal, name)| {
                        let activity = Activity::for_terminal(terminal);
                        SidebarTerminal {
                            address: terminal.address.clone(),
                            identity: terminal.identity(&list.core_id),
                            name,
                            activity,
                            status: activity.description(terminal),
                            status_ms: terminal.status_ms,
                            pinned: terminal.pinned(),
                        }
                    })
                    .collect::<Vec<_>>()
            })
        })
    });

    view()
        .role(AccessibilityRole::Group)
        .label(move || format!("{} terminals", name.get()))
        .flex_col()
        .gap(px(3.0))
        .child(
            view()
                .flex_row()
                .gap(px(4.0))
                .items_center()
                .child(
                    view()
                        .role(AccessibilityRole::Button)
                        .label(move || name.get())
                        .hint(move || status.get())
                        .accessibility_state(move || AccessibilityState {
                            expanded: Some(expanded.get()),
                            ..Default::default()
                        })
                        .focusable(true)
                        .on_press(move || {
                            let host = machine.with_untracked(|machine| machine.host.clone());
                            state.collapsed_hosts.update(|collapsed| {
                                if !collapsed.remove(&host) {
                                    collapsed.insert(host);
                                }
                            });
                            state.focus_terminal();
                        })
                        .when(is_ssh && !mobile, |heading| {
                            heading.on_context_menu(move |event: &ContextMenuEvent| {
                                let host = machine.with_untracked(|machine| machine.host.clone());
                                open_machine_menu(state, host, event.page_position);
                            })
                        })
                        .when(is_ssh && mobile, |heading| {
                            heading.on_long_press(move || {
                                let host = machine.with_untracked(|machine| machine.host.clone());
                                confirm_forget(state, host);
                            })
                        })
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(if mobile { 44.0 } else { 28.0 }))
                        .flex_row()
                        .items_center()
                        .gap(px(if tui { 0.0 } else { 7.0 }))
                        .pl(px(if tui { 0.0 } else { 7.0 }))
                        .pr(px(7.0))
                        .rounded(px(6.0))
                        .hover(|style| style.bg(colors::HOVER))
                        .focus_visible(|style| style.bg(colors::FOCUS))
                        .when(tui, |heading| {
                            heading
                                .relative()
                                // Reserve the disclosure gutter explicitly so
                                // NSH leaves room for only one arrow.
                                .child(
                                    view()
                                        .w(px(16.0))
                                        .h(px(LINE_HEIGHT))
                                        .flex_shrink_0()
                                        .pointer_events(PointerEvents::None),
                                )
                                .child(
                                    disclosure_glyph(expanded, true)
                                        .absolute()
                                        .left(px(0.0))
                                        .top(px(0.0)),
                                )
                        })
                        .when(!tui, |heading| {
                            heading.child(
                                view()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .pointer_events(PointerEvents::None)
                                    .when(desktop, |slot| {
                                        slot.size(px(16.0)).rounded(px(4.0)).bg(colors::CONTROL)
                                    })
                                    .child(disclosure_glyph(expanded, false)),
                            )
                        })
                        .child(
                            text("●")
                                .flex_shrink_0()
                                .typography(Font::Indicator)
                                .max_font_size_multiplier(MAX_CONTROL_SCALE)
                                .accessibility_elements_hidden(true)
                                .text_color(move || {
                                    if connected.get() {
                                        colors::RUNNING
                                    } else if error.with(Option::is_some) {
                                        colors::FAILED
                                    } else {
                                        colors::MUTED
                                    }
                                }),
                        )
                        .child(
                            text(move || name.get())
                                .flex_1()
                                .min_w(px(0.0))
                                .when(tui, |name| name.ml(px(8.0)))
                                .truncate()
                                .typography(Font::Section)
                                .max_font_size_multiplier(MAX_ROW_SCALE)
                                .text_color(if desktop {
                                    colors::TEXT
                                } else {
                                    colors::SECONDARY
                                }),
                        )
                        .child(count_badge(move || {
                            if expanded.get() {
                                0
                            } else {
                                machine.with(|m| alerts::host_count(state.alerts, &m.host))
                            }
                        })),
                )
                .child(
                    add_button(
                        move || format!("New Terminal on {}", name.get()),
                        move || {
                            let host = machine.with_untracked(|machine| machine.host.clone());
                            state.collapsed_hosts.update(|collapsed| {
                                collapsed.remove(&host);
                            });
                            state.launch(host, false);
                        },
                    )
                    .disabled(move || state.launching.get() || !connected.get()),
                ),
        )
        .child(when(
            move || {
                is_ssh
                    && machine.with(|m| m.listing.with(|l| l.connected && l.logout_stops_programs))
            },
            || {
                text("Programs stop after the last login session closes.")
                    .px(px(7.))
                    .typography(Font::Caption)
                    .text_color(Activity::Blocked.color())
            },
        ))
        .child(when(expanded, move || {
            view()
                .flex_col()
                .gap(px(3.0))
                // Terminal padding tops out at two columns. The margin
                // keeps one more column before the session rows.
                .when(tui, |sessions| sessions.ml(px(8.0)).pl(px(24.0)))
                .when(desktop, |sessions| sessions.ml(px(12.0)))
                .child(each(
                    rows,
                    |row| (row.address.clone(), row.identity.clone()),
                    move |row, _| {
                        let target = TerminalTarget {
                            host: machine.with_untracked(|machine| machine.host.clone()),
                            address: row.with_untracked(|row| row.address.clone()),
                            identity: row.with_untracked(|r| r.identity.clone()),
                        };
                        terminal_row(state, target, row)
                    },
                ))
                .child(when(
                    move || !connected.get(),
                    move || {
                        view()
                            .flex_col()
                            .gap(px(3.0))
                            .px(px(7.0))
                            .child(
                                text(move || {
                                    error.get().unwrap_or_else(|| status.get().to_owned())
                                })
                                .number_of_lines(2)
                                .typography(Font::Caption)
                                .text_color(colors::MUTED),
                            )
                            .child(dynamic(move || {
                                machine.with(|machine| {
                                    state.setup.action_for(machine).map(|(label, action)| {
                                        sidebar_button(button_text(label), label, action)
                                            .self_start()
                                    })
                                })
                            }))
                    },
                ))
        }))
}

pub(super) fn count_badge(count: impl Fn() -> usize + Copy + 'static) -> impl IntoElement {
    when(
        move || count() > 0,
        move || {
            view()
                .flex_shrink_0()
                .pointer_events(PointerEvents::None)
                .rounded(px(9.0))
                .bg(colors::SELECTED)
                .px(px(6.0))
                .label(move || format!("{} pending", count()))
                .child(
                    text(move || count().to_string())
                        .typography(Font::Counter)
                        .max_font_size_multiplier(MAX_ROW_SCALE)
                        .text_color(colors::TEXT),
                )
        },
    )
}

fn open_machine_menu(state: WindowState, host: Host, position: Point<Points>) {
    if state.menu_open.get_untracked() || state.setup.editing_ssh.get_untracked() {
        return;
    }
    state.menu_open.set(true);
    let generation = state.generation.get_untracked();
    state.setup.await_result(async move {
        let forget = MenuItem::new("Forget Machine").on_select(move || {
            state.setup.forget(state, &host);
        });
        popup_menu_at(vec![forget], position).await;
        state.menu_open.set(false);
        if state.generation.get_untracked() == generation {
            state.focus_terminal();
        }
    });
}

fn confirm_forget(state: WindowState, host: Host) {
    if state.menu_open.get_untracked() || state.setup.editing_ssh.get_untracked() {
        return;
    }
    state.menu_open.set(true);
    state.setup.await_result(async move {
        let answer = alert_dialog()
            .title("Forget Machine?")
            .cancel("cancel", "Cancel")
            .destructive("forget", "Forget")
            .show()
            .await;
        if answer.is_ok_and(|answer| answer.action.as_deref() == Some("forget")) {
            state.setup.forget(state, &host);
        }
        state.menu_open.set(false);
    });
}

#[derive(Clone, PartialEq)]
struct SidebarTerminal {
    address: String,
    name: String,
    identity: Identity,
    activity: Activity,
    status: String,
    status_ms: Option<u64>,
    pinned: bool,
}

fn terminal_row(
    state: WindowState,
    target: TerminalTarget,
    row: ReadSignal<SidebarTerminal>,
) -> View {
    let activity = computed(move || row.with(|row| row.activity));
    let status = computed(move || {
        row.with(|r| {
            if r.status.is_empty() {
                return String::new();
            }
            format!(
                "{}{}",
                r.status,
                activity::elapsed(state.now_ms.get(), r.status_ms)
            )
        })
    });
    let menu_target = target.clone();
    let touch_target = target.clone();
    let selected = {
        let target = target.clone();
        computed(move || {
            state
                .selected
                .with(|selected| selected.as_ref() == Some(&target))
        })
    };
    let row_view = view()
        .role(AccessibilityRole::Button)
        .label(move || row.with(|row| row.name.clone()))
        .optional_hint(move || {
            let mut hint = status.get();
            if row.with(|r| r.pinned) {
                hint = format!("Pinned {hint}");
            }
            (!hint.is_empty()).then(|| SharedString::from(hint))
        })
        .accessibility_state(move || AccessibilityState {
            selected: selected.get(),
            ..Default::default()
        })
        .focusable(true)
        .on_press(move || {
            if !state.menu_open.get_untracked() {
                state.attach(target.clone());
            }
        })
        .when(!settings().frontend.is_mobile(), |v| {
            v.on_context_menu(move |e: &ContextMenuEvent| {
                terminal_menu(
                    state,
                    menu_target.clone(),
                    row.get_untracked(),
                    Some(e.page_position),
                );
            })
        })
        .when(settings().frontend.is_mobile(), |v| {
            v.on_long_press(move || {
                terminal_menu(state, touch_target.clone(), row.get_untracked(), None);
            })
        })
        .bg(move || {
            if selected.get() {
                colors::SELECTED
            } else {
                colors::SIDEBAR
            }
        })
        .hover(|style| style.bg(colors::HOVER))
        .focus_visible(|style| style.bg(colors::FOCUS))
        .rounded(px(7.0))
        .flex_row()
        .items_center()
        .h(px(if settings().frontend.is_mobile() {
            44.0
        } else {
            34.0
        }))
        .min_w(px(0.0))
        .px(px(8.0))
        .when(!settings().frontend.is_tui(), |v| {
            v.child(
                text(move || {
                    row.with(|r| {
                        if r.pinned {
                            "★"
                        } else if r.activity == Activity::Done {
                            "●"
                        } else {
                            ""
                        }
                    })
                })
                .w(px(16.))
                .typography(Font::Caption)
                .max_font_size_multiplier(MAX_CONTROL_SCALE)
                .text_color(move || {
                    if row.with(|r| r.pinned) {
                        Activity::Blocked.color()
                    } else {
                        Activity::Done.color()
                    }
                })
                .accessibility_elements_hidden(true),
            )
        })
        .gap(px(6.0))
        .child(
            text(move || row.with(|row| row.name.clone()))
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .max_font_size_multiplier(MAX_ROW_SCALE)
                .style_with(move |s| {
                    // NSH maps semibold to ANSI bold on the TUI.
                    s.typography(if settings().frontend.is_tui() || selected.get() {
                        Font::Selected
                    } else {
                        Font::Session
                    })
                })
                .text_color(colors::DIRECTORY),
        )
        .child(
            text(move || status.get())
                .flex_shrink_0()
                .typography(Font::Status)
                .max_font_size_multiplier(MAX_CONTROL_SCALE)
                .text_color(move || activity.get().color()),
        );
    #[cfg(feature = "tui")]
    let row_view = row_view.when(settings().frontend.is_tui(), |row| {
        row.child(when(selected, || colors::tui::layer("selected")))
    });
    row_view
}

fn terminal_menu(
    state: WindowState,
    target: TerminalTarget,
    row: SidebarTerminal,
    at: Option<Point<Points>>,
) {
    if state.menu_open.get_untracked() || state.setup.editing_ssh.get_untracked() {
        return;
    }
    state.menu_open.set(true);
    let generation = state.generation.get_untracked();
    let pin = if row.pinned { "Unpin" } else { "Pin" };
    state.setup.await_result(async move {
        let toggle = if let Some(at) = at {
            let chosen = std::rc::Rc::new(std::cell::Cell::new(false));
            let selection = chosen.clone();
            popup_menu_at(
                vec![MenuItem::new(pin).on_select(move || selection.set(true))],
                at,
            )
            .await;
            chosen.get()
        } else {
            let answer = alert_dialog()
                .action_sheet()
                .title(row.name)
                .action("pin", pin)
                .cancel("cancel", "Cancel")
                .show()
                .await;
            answer.ok().and_then(|a| a.action).as_deref() == Some("pin")
        };
        state.menu_open.set(false);
        if generation != state.generation.get_untracked() || !state.available(&target) {
            return;
        }
        if toggle {
            state.set_label(&target, Label::Pinned(!row.pinned));
        } else {
            state.focus_terminal();
        }
    });
}

pub(super) fn sidebar_button(
    face: impl IntoElement,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> View {
    view()
        .role(AccessibilityRole::Button)
        .label(label)
        .focusable(true)
        .on_press(on_press)
        .h(px(if settings().frontend.is_mobile() {
            44.0
        } else {
            26.0
        }))
        .px(px(6.0))
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .hover(|style| style.bg(colors::HOVER))
        .focus_visible(|style| style.bg(colors::FOCUS))
        .child(face.into_element())
}

pub(super) fn button_width() -> f32 {
    if settings().frontend.is_mobile() {
        44.0
    } else {
        SIDEBAR_BUTTON_WIDTH
    }
}

fn add_button(label: impl IntoReactive<SharedString>, on_press: impl Fn() + 'static) -> View {
    icon_button(plus_icon(), label, on_press)
}

pub(super) fn icon_button(
    face: impl IntoElement,
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> View {
    let frontend = settings().frontend;
    sidebar_button(face, label, on_press)
        .size(px(button_width()))
        .when(!frontend.is_mobile(), |button| button.bg(colors::CONTROL))
        .when(frontend.is_tui(), |button| button.px(px(0.0)))
}

fn button_text(label: &'static str) -> Text {
    text(label)
        .typography(Font::Label)
        .max_font_size_multiplier(MAX_CONTROL_SCALE)
        .number_of_lines(1)
        .text_color(colors::SECONDARY)
}

fn disclosure_glyph(expanded: Memo<bool>, tui: bool) -> Text {
    text(move || match (tui, expanded.get()) {
        (true, true) => "▼",
        (true, false) => "▶",
        (false, true) => "▾",
        (false, false) => "▸",
    })
    .flex_shrink_0()
    .typography(Font::Disclosure)
    .max_font_size_multiplier(MAX_CONTROL_SCALE)
    .text_color(if tui { colors::TEXT } else { colors::SECONDARY })
    .pointer_events(PointerEvents::None)
    .accessibility_elements_hidden(true)
}

fn plus_icon() -> impl IntoElement {
    if settings().frontend.is_tui() {
        return tui_button_face("✚").into_element();
    }
    let stroke = colors::ACCENT;
    view()
        .relative()
        .size(px(10.0))
        .pointer_events(PointerEvents::None)
        .child(
            view()
                .absolute()
                .left(px(0.0))
                .top(px(4.0))
                .w(px(10.0))
                .h(px(2.0))
                .bg(stroke),
        )
        .child(
            view()
                .absolute()
                .left(px(4.0))
                .top(px(0.0))
                .w(px(2.0))
                .h(px(10.0))
                .bg(stroke),
        )
        .into_element()
}

pub(super) fn tui_button_face(label: &'static str) -> Text {
    text(label)
        .text_color(colors::ACCENT)
        .typography(Font::Action)
        .accessibility_elements_hidden(true)
}
