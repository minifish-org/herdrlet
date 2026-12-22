//! NSH 0.10 reduces text to six named hues. Restore the app's palette and
//! Ghostty color pairs on the existing cells before ratatui diffs the frame.
//! NSH owns all glyphs, layout, scrolling, selections and hit testing.
use std::{cell::Cell, io, rc::Rc, sync::Arc};

use nsh_core::{Command, JsonValue, prelude::*};
use nsh_ghostty::TuiPalette;
use nsh_platform_tui::{AppOptions, AppView, ColorDepth, NativeComponent};
use ratatui_core::{
    backend::{Backend, ClearType, WindowSize},
    buffer::{Buffer, Cell as Glyph},
    layout::{Position, Rect, Size},
    style::{Color, Modifier},
};

use super as palette;

const NAME: &str = "herdrlet/colors";

pub(crate) fn app_view<B>(
    mut options: AppOptions,
    backend: B,
) -> io::Result<(AppView, Selection<B>)> {
    let palette = (options.capabilities.colors == ColorDepth::TrueColor).then(TuiPalette::default);
    if let Some(table) = &palette {
        // Supplying a ramp lets NSH keep literal swatches even on hover.
        // Use neutral steps to distinguish unthemed UI shading.
        options.capabilities.background_color = Some([0; 3]);
        options.capabilities.foreground_color = Some([255; 3]);
        let mut registry = nsh_core::element::Registry::new();
        table.install(&mut registry);
        options.ui_sets.push(registry);
    }
    let mut view = AppView::new(options);
    let regions = Rc::new(Cell::new(Regions::default()));
    let selection = Selection {
        inner: backend,
        style: Rc::default(),
    };
    let style = selection.style.clone();
    view.register_component(
        NAME,
        Box::new(move || {
            Box::new(Inks {
                palette: palette.clone(),
                regions: regions.clone(),
                style: style.clone(),
                role: String::new(),
                dark: false,
            })
        }),
    )
    .map_err(io::Error::other)?;
    Ok((view, selection))
}

pub(in crate::ui) fn layer(role: &'static str) -> impl IntoElement {
    native(NAME)
        .prop("dark", || JsonValue::Bool(dark()))
        .prop("role", JsonValue::from(role))
        .absolute()
        .inset_0()
        .z_index(3)
        .pointer_events(PointerEvents::None)
}

// Use the actual visible bounds, including narrow windows and hidden sidebars.
#[derive(Clone, Copy, Default)]
struct Regions {
    sidebar: Rect,
    selected: Rect,
    terminal: Rect,
}

struct Inks {
    palette: Option<TuiPalette>,
    regions: Rc<Cell<Regions>>,
    style: SelectionStyle,
    role: String,
    dark: bool,
}

impl NativeComponent for Inks {
    fn render(&mut self, area: Rect, buffer: &mut Buffer) {
        let Some(palette) = &self.palette else { return };
        let mut regions = self.regions.take();
        match self.role.as_str() {
            "sidebar" => regions.sidebar = area,
            "selected" => regions.selected = area,
            "terminal" => regions.terminal = area,
            // The SSH form covers the whole client. Its text must never
            // inherit terminal colors from cells underneath it.
            "panel" => return self.apply(area, buffer, palette, Regions::default()),
            "page" => return self.apply(area, buffer, palette, regions),
            _ => {}
        }
        self.regions.set(regions);
    }

    fn set_props(&mut self, props: &[(Arc<str>, Option<JsonValue>)]) {
        for (key, value) in props {
            match (key.as_ref(), value) {
                ("dark", Some(JsonValue::Bool(dark))) => self.dark = *dark,
                ("role", Some(JsonValue::String(role))) => self.role = role.clone(),
                _ => {}
            }
        }
    }

    fn command(&mut self, _: &Command) -> bool {
        false
    }
}

impl Inks {
    fn apply(&self, area: Rect, buffer: &mut Buffer, palette: &TuiPalette, regions: Regions) {
        let lookup = palette.resolve();
        self.style.set((regions.terminal, self.dark));
        let tone = |c: AdaptiveColor| if self.dark { c.dark } else { c.light };
        let rgb = |c| Color::from_u32(palette::rgb(c, self.dark));
        let on_sidebar = |c| {
            let fill = tone(palette::SIDEBAR).blend(tone(c));
            Color::from_u32(u32::from(fill.to_rgb()) >> 8)
        };
        let selected = on_sidebar(palette::SELECTED);
        let divider = on_sidebar(palette::BORDER);
        let page = if self.role == "panel" {
            rgb(palette::PANEL)
        } else {
            rgb(palette::BACKGROUND)
        };
        let sidebar = rgb(palette::SIDEBAR);
        let panel = rgb(palette::PANEL);
        let control = rgb(palette::CONTROL);
        let text = rgb(palette::TEXT);
        let muted = rgb(palette::MUTED);
        let rail = buffer
            .cell(regions.sidebar.as_position())
            .map(|cell| cell.bg);
        for pos in area.positions() {
            let cell = &mut buffer[pos];
            let in_sidebar = regions.sidebar.contains(pos);
            if !in_sidebar && regions.terminal.contains(pos) {
                let ([r, g, b], [x, y, z]) = lookup(match cell.bg {
                    Color::Rgb(r, g, b) => Some([r, g, b]),
                    _ => None,
                });
                cell.fg = Color::Rgb(r, g, b);
                cell.bg = Color::Rgb(x, y, z);
                continue;
            }
            cell.fg = match cell.fg {
                Color::Red => rgb(palette::FAILED),
                Color::Green => rgb(palette::RUNNING),
                // Both ambers become yellow. The controls have their own fill.
                Color::Yellow
                    if in_sidebar && (Some(cell.bg) == rail || regions.selected.contains(pos)) =>
                {
                    rgb(palette::BLOCKED)
                }
                Color::Yellow => rgb(palette::ACCENT),
                Color::Blue => rgb(palette::COMPLETED),
                Color::Magenta => rgb(palette::QUEUED),
                Color::Cyan => rgb(palette::DIRECTORY),
                // NSH may place a resize edge alongside the sidebar border.
                Color::Rgb(..)
                    if !regions.sidebar.is_empty()
                        && (pos.x..=pos.x.saturating_add(1)).contains(&regions.sidebar.right()) =>
                {
                    divider
                }
                Color::Reset if in_sidebar => muted,
                Color::Rgb(..) => muted,
                Color::Reset | Color::Black | Color::White => text,
                other => other,
            };
            cell.bg = match cell.bg {
                _ if regions.selected.contains(pos) => selected,
                c if in_sidebar && Some(c) == rail => sidebar,
                Color::Reset if in_sidebar => sidebar,
                Color::Reset => page,
                Color::Rgb(..) if in_sidebar => control,
                Color::Rgb(..) => panel,
                other => other,
            };
        }
    }
}

// NSH applies its native text selection as reverse video after rendering
// every component. Only replace that final modifier inside the terminal.
// Program-requested inverse colors have already been resolved by Ghostty.
type SelectionStyle = Rc<Cell<(Rect, bool)>>;

pub(crate) struct Selection<B> {
    inner: B,
    style: SelectionStyle,
}

impl<B: Backend> Backend for Selection<B> {
    type Error = B::Error;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a Glyph)>,
    {
        let (bounds, dark) = self.style.get();
        if bounds.is_empty() {
            return self.inner.draw(content);
        }
        let tint = if dark {
            palette::SELECTED.dark
        } else {
            palette::SELECTED.light
        };
        let mut colored = Vec::new();
        self.inner.draw(content.filter(|&(x, y, cell)| {
            if let Color::Rgb(r, g, b) = cell.bg
                && cell.modifier.contains(Modifier::REVERSED)
                && bounds.contains((x, y).into())
            {
                let mut selected = cell.clone();
                selected.modifier.remove(Modifier::REVERSED);
                let paper = rgb(u32::from_be_bytes([0, r, g, b])).to_hsla().blend(tint);
                selected.bg = Color::from_u32(u32::from(paper.to_rgb()) >> 8);
                colored.push((x, y, selected));
                return false;
            }
            true
        }))?;
        if !colored.is_empty() {
            self.inner
                .draw(colored.iter().map(|(x, y, cell)| (*x, *y, cell)))?;
        }
        Ok(())
    }

    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.hide_cursor()
    }
    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        self.inner.show_cursor()
    }
    fn get_cursor_position(&mut self) -> Result<Position, Self::Error> {
        self.inner.get_cursor_position()
    }
    fn set_cursor_position<P: Into<Position>>(&mut self, p: P) -> Result<(), Self::Error> {
        self.inner.set_cursor_position(p)
    }
    fn clear(&mut self) -> Result<(), Self::Error> {
        self.inner.clear()
    }
    fn clear_region(&mut self, region: ClearType) -> Result<(), Self::Error> {
        self.inner.clear_region(region)
    }
    fn size(&self) -> Result<Size, Self::Error> {
        self.inner.size()
    }
    fn window_size(&mut self) -> Result<WindowSize, Self::Error> {
        self.inner.window_size()
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use nsh_core::prelude::*;
    use nsh_ghostty::{
        GhosttyTerminal, GhosttyTerminalApi, GhosttyTerminalEvent, LINE_HEIGHT, TUI_CELL_WIDTH,
        ghostty_terminal,
    };
    use nsh_platform_tui::{App, AppOptions, CellSize, Root};
    use ratatui_core::{backend::TestBackend, terminal::Terminal};
    use std::time::{Duration, Instant};

    #[test]
    fn sidebar_and_terminal_inks_do_not_bleed_into_the_ssh_form() {
        use super::{
            Buffer, Cell, Color, Inks, NativeComponent, Rc, Rect, Regions, TuiPalette, palette,
        };
        let area = Rect::new(0, 0, 16, 1);
        let mut buffer = Buffer::empty(area);
        let mut form = Inks {
            palette: Some(TuiPalette::default()),
            regions: Rc::new(Cell::new(Regions {
                terminal: area,
                selected: area,
                ..Regions::default()
            })),
            style: Rc::default(),
            role: "panel".into(),
            dark: true,
        };
        form.render(area, &mut buffer);
        assert!(form.style.get().0.is_empty());
        for cell in &buffer.content {
            assert_eq!(cell.fg, Color::from_u32(palette::rgb(palette::TEXT, true)));
            assert_eq!(cell.bg, Color::from_u32(palette::rgb(palette::PANEL, true)));
        }
        // NSH resolves light idle text to the default ink.
        form.role = "page".into();
        form.dark = false;
        form.regions.set(Regions {
            sidebar: area,
            ..Regions::default()
        });
        buffer.reset();
        form.render(area, &mut buffer);
        assert_eq!(
            buffer[(0, 0)].fg,
            Color::from_u32(palette::rgb(palette::IDLE, false))
        );
    }

    #[test]
    fn true_color_survives_hover_and_live_appearance_changes() {
        use crate::ui::palette;
        use nsh_platform_tui::{ColorDepth, Input, MouseInput, MouseKind};
        use ratatui_core::style::Color::Rgb;

        #[component]
        fn Swatches() -> impl IntoElement {
            let terminal = component_ref::<GhosttyTerminal>();
            view()
                .relative()
                .w_full()
                .h_full()
                .child(
                    ghostty_terminal()
                        .tui(true)
                        .minimum_contrast(4.5)
                        .component_ref(&terminal)
                        .w_full()
                        .h_full()
                        .on_resize(move |_: &GhosttyTerminalEvent| {
                            terminal.api::<GhosttyTerminalApi>().unwrap().write_bytes(
                                concat!(
                                    "\x1b]4;2;#ad79d8\x07\x1b[2;1H\x1b[32m█\x1b[30mK\x1b[0m ",
                                    "\x1b[30m█\x1b[0m\x1b[HX\x1b[31mR\x1b[91mB",
                                    "\x1b[38;2;17;154;171;48;2;14;29;52mP\x1b[0;7mI\x1b[0m"
                                )
                                .as_bytes(),
                            );
                        }),
                )
                .child(palette::tui::layer("terminal"))
                .child(palette::tui::layer("page"))
        }

        let mut options = AppOptions::default();
        options.cells = CellSize::new(px(TUI_CELL_WIDTH), px(LINE_HEIGHT)).unwrap();
        options.capabilities.colors = ColorDepth::TrueColor;
        let (mut app, backend) = palette::tui::app_view(options, TestBackend::new(32, 5)).unwrap();
        app.load(App::Rust(Root::of::<Swatches>().tokens(palette::tokens())))
            .unwrap();
        let mut terminal = Terminal::new(backend).unwrap();
        for (mode, text, paper, red, bright) in [
            (
                Appearance::Dark,
                Rgb(191, 189, 182),
                Rgb(16, 20, 28),
                Rgb(230, 73, 90),
                Rgb(240, 113, 120),
            ),
            (
                Appearance::Light,
                Rgb(92, 97, 102),
                Rgb(252, 252, 252),
                Rgb(173, 41, 56),
                Rgb(197, 57, 68),
            ),
        ] {
            app.set_appearance(mode);
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                app.draw_terminal(&mut terminal).unwrap();
                let b = terminal.backend().inner.buffer();
                if b[(0, 0)].symbol() == "X" && b[(0, 0)].bg == paper && b[(1, 0)].fg == red {
                    break;
                }
                assert!(Instant::now() < deadline, "{mode:?} {:?}", &b.content[..6]);
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut hover = MouseInput::default();
            hover.kind = MouseKind::Move;
            hover.column = 3;
            app.handle(Input::Mouse(hover));
            app.draw_terminal(&mut terminal).unwrap();
            let b = terminal.backend().inner.buffer();
            let colors = |x| (b[(x, 0)].fg, b[(x, 0)].bg);
            assert_eq!(colors(0), (text, paper));
            assert_eq!(colors(1), (red, paper));
            assert_eq!(colors(2), (bright, paper));
            assert_eq!(colors(3), (Rgb(17, 154, 171), Rgb(14, 29, 52)));
            assert_eq!(colors(4), (paper, text));
            let cursor = if mode == Appearance::Dark {
                Rgb(230, 180, 80)
            } else {
                Rgb(160, 71, 0)
            };
            assert_eq!(colors(5), (paper, cursor));
            let black = if mode == Appearance::Dark {
                Rgb(10, 0, 0)
            } else {
                Rgb(36, 41, 46)
            };
            assert_eq!(b[(3, 1)].fg, black, "block swatch");
            if mode == Appearance::Dark {
                assert_ne!(b[(1, 1)].fg, black, "low-contrast text");
            }
            assert_eq!(b[(0, 1)].fg, Rgb(173, 121, 216), "OSC 4 override");
            use nsh_platform_tui::MouseButton::Left;
            for (kind, column) in [
                (MouseKind::Down(Left), 0),
                (MouseKind::Move, 3),
                (MouseKind::Up(Left), 4),
            ] {
                let mut mouse = MouseInput::default();
                mouse.kind = kind;
                mouse.column = column;
                app.handle(Input::Mouse(mouse));
                app.draw_terminal(&mut terminal).unwrap();
            }
            let b = terminal.backend().inner.buffer();
            assert_ne!(b[(1, 0)].bg, paper, "{:?}", &b.content[..6]);
            assert_eq!(b[(1, 0)].fg, red);
            assert!(
                !b[(1, 0)]
                    .modifier
                    .contains(ratatui_core::style::Modifier::REVERSED)
            );
            for kind in [MouseKind::Down(Left), MouseKind::Up(Left)] {
                let mut click = MouseInput::default();
                click.kind = kind;
                click.column = 1;
                app.handle(Input::Mouse(click));
            }
            app.draw_terminal(&mut terminal).unwrap();
            assert_eq!(terminal.backend().inner.buffer()[(1, 0)].bg, paper);
        }
    }
}
