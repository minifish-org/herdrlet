use nsh_base::{TerminalEvent, terminal};
use nsh_core::{
    element::{ResponderEvent, TouchClaim},
    prelude::*,
};
use nsh_ghostty::{
    GhosttyCellMouse, GhosttyMouseAction, ghostty_emulator_with_mouse, input::TermMouseButton,
};

use super::{FONT_SIZE, LINE_HEIGHT, WindowState};
use crate::{core::ViewerCommand, tui::CELL_WIDTH};

pub(super) fn terminal_view(
    state: WindowState,
    generation: u64,
    width: impl Fn() -> Points + 'static,
    height: impl Fn() -> Points + 'static,
    input_blocked: Memo<bool>,
    on_data: impl Fn(&SharedString) + 'static,
    on_grid: impl Fn(u32, u32) + 'static,
) -> impl IntoElement {
    let (factory, mouse) = ghostty_emulator_with_mouse();
    provide_context(factory);
    state.tui_mouse.replace(Some(mouse.clone()));
    view()
        .key(generation.to_string())
        .relative()
        .w(width)
        .h(height)
        .flex_shrink(0.0)
        .child(
            terminal()
                .component_ref(&state.tui_terminal)
                .font_family("monospace")
                .font_size(px(FONT_SIZE))
                .line_height(px(LINE_HEIGHT))
                .w_full()
                .h_full()
                .on_data(on_data)
                .on_resize(move |event: &TerminalEvent| {
                    if let TerminalEvent::Resize(cols, rows) = *event {
                        on_grid(cols, rows);
                    }
                }),
        )
        // Let NSH select ordinary shell output. Only a program that
        // requested mouse reports owns the drag over the terminal pane.
        .child(when(
            move || state.attached.get() && state.tui_mouse_tracking.get() && !input_blocked.get(),
            move || mouse_layer(state, generation, input_blocked, mouse.clone()),
        ))
}

fn mouse_layer(
    state: WindowState,
    generation: u64,
    input_blocked: Memo<bool>,
    mouse: GhosttyCellMouse,
) -> impl IntoElement {
    let send = move |event: &ResponderEvent, action| {
        if input_blocked.get_untracked()
            || state.generation.get_untracked() != generation
            || !mouse.is_tracking()
        {
            return;
        }
        let Some((_, grid)) = state.terminal_grid.get() else {
            return;
        };
        let col = ((event.location.x.0 / CELL_WIDTH) as u16).min(grid.cols.saturating_sub(1));
        let row = ((event.location.y.0 / LINE_HEIGHT) as u16).min(grid.rows.saturating_sub(1));
        let bytes = mouse.encode(col, row, action, event.modifiers);
        if !bytes.is_empty() {
            state.command(ViewerCommand::Input(bytes));
        }
    };
    let start = send.clone();
    let drag = send.clone();
    let release = move |event: &ResponderEvent| {
        send(event, GhosttyMouseAction::Release(TermMouseButton::Left));
    };
    view()
        .absolute()
        .inset_0()
        .claim_touches(TouchClaim::on_start())
        .on_responder_grant(move |event: &ResponderEvent| {
            state.focus_terminal();
            start(event, GhosttyMouseAction::Press(TermMouseButton::Left));
        })
        .on_responder_move(move |event: &ResponderEvent| {
            drag(
                event,
                GhosttyMouseAction::Motion(Some(TermMouseButton::Left)),
            );
        })
        .on_responder_release(release.clone())
        .on_responder_terminate(release)
}
