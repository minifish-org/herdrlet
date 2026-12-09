use nsh_base::{Terminal, TerminalEvent, terminal};
use nsh_core::prelude::*;

use super::{FONT_SIZE, LINE_HEIGHT};

pub(super) fn view(
    reference: &ComponentRef<Terminal>,
    generation: u64,
    width: impl Fn() -> Points + 'static,
    height: impl Fn() -> Points + 'static,
    on_data: impl Fn(&SharedString) + 'static,
    on_grid: impl Fn(u32, u32) + 'static,
) -> impl IntoElement {
    // NSH's terminal view handles text and keys on the outer cell grid.
    // The provider supplies libghostty-vt for the attached terminal.
    nsh_ghostty::provide_ghostty_emulator();
    terminal()
        .key(generation.to_string())
        .component_ref(reference)
        .font_family("monospace")
        .font_size(px(FONT_SIZE))
        .line_height(px(LINE_HEIGHT))
        .w(width)
        .h(height)
        .flex_shrink(0.0)
        .on_data(on_data)
        .on_resize(move |event: &TerminalEvent| {
            if let TerminalEvent::Resize(cols, rows) = *event {
                on_grid(cols, rows);
            }
        })
}
