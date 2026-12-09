use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use nsh_core::{
    element::{
        desktop::{OpenChange, quit, window as app_window},
        input,
    },
    keymap::When,
    prelude::*,
};
use nsh_ghostty::{
    GhosttyTerminal, GhosttyTerminalApi, GhosttyTerminalEvent, TerminalRendererMode,
    TerminalThemeName, ghostty_terminal, painter::format_font_css,
};
use tokio::runtime::Handle;

use crate::{
    core::{Attachment, Catalog, Grid, Launch, Listing, Mode, ViewerCommand, ViewerEvent},
    wire::Endpoint,
};

const FONT: &str = "Menlo";
const FONT_SIZE: f32 = 13.0;
const LINE_HEIGHT: f32 = 18.0;
const UPDATE_PERIOD: Duration = Duration::from_millis(12);
const GRID_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_OBSERVER_CELLS: u32 = 120_000;
static SETTINGS: OnceLock<(Handle, Endpoint)> = OnceLock::new();

pub fn configure(runtime: Handle, endpoint: Endpoint) {
    let _ = SETTINGS.set((runtime, endpoint));
}

#[derive(Clone, Debug, PartialEq, Event)]
enum FeedEvent {
    #[args(active)]
    Feeding(bool),
}

#[component]
pub fn App() -> impl IntoElement {
    let feeding = signal(false);
    app_window()
        .id("main")
        .title("hcview")
        .default_size(Size::new(px(920.0), px(620.0)))
        .on_open_change(|change: &OpenChange| {
            if !change.open {
                quit();
            }
        })
        .content(move || {
            client_window()
                .on_feeding(move |active: &bool| feeding.set(*active))
                .feeding(feeding)
        })
}

#[derive(Clone, Copy, PartialEq, Props)]
struct WindowProps {
    feeding: Prop<bool>,
}

struct Viewer {
    attachment: Attachment,
    mode: Mode,
    grid_wait: Option<(Grid, Instant)>,
}

#[derive(Clone, Copy)]
struct WindowState {
    catalog: Stored<Catalog>,
    viewer: Stored<Option<Viewer>>,
    terminal: ComponentRef<GhosttyTerminal>,
    listing: Signal<Listing>,
    selected: Signal<Option<String>>,
    screen_grid: Signal<Option<Grid>>,
    viewport: Signal<Option<Grid>>,
    cell_width: f32,
    mode: Signal<Option<Mode>>,
    notice: Signal<String>,
    generation: Stored<u64>,
}

impl WindowState {
    fn attach(self, address: String, mode: Mode) {
        if !self.listing.with_untracked(|list| {
            list.connected
                && list
                    .terminals
                    .get(&address)
                    .is_some_and(|entry| entry.available())
        }) {
            self.notice.set("Select an available terminal".into());
            return;
        }
        let Some(grid) = self.viewport.get_untracked() else {
            self.notice.set("Terminal view is still opening".into());
            return;
        };
        self.detach("");
        self.selected.set(Some(address.clone()));
        self.notice.set("Attaching…".into());
        let grid_wait = (mode == Mode::Control).then(|| {
            // The widget debounces layout resizes. Hold the attach grid until
            // the first paint is decoded at the requested geometry.
            self.screen_grid.set(Some(grid));
            (grid, Instant::now() + GRID_TIMEOUT)
        });
        let (runtime, endpoint) = SETTINGS
            .get()
            .expect("configured before creating the window");
        self.viewer.replace(Some(Viewer {
            attachment: Attachment::start(runtime, endpoint.clone(), address, grid, mode),
            mode,
            grid_wait,
        }));
    }

    fn detach(self, notice: &str) {
        self.generation.with(|value| *value = value.wrapping_add(1));
        self.viewer.replace(None);
        self.mode.set(None);
        self.screen_grid.set(None);
        if let Some(api) = self.terminal.api::<GhosttyTerminalApi>() {
            api.reset();
        }
        self.notice.set(notice.to_owned());
    }

    fn command(self, command: ViewerCommand, control_only: bool) {
        let error = self.viewer.with(|viewer| {
            let Some(viewer) = viewer else { return false };
            if control_only && (viewer.mode != Mode::Control || self.mode.get_untracked().is_none())
            {
                return false;
            }
            viewer.attachment.commands.try_send(command).is_err()
        });
        if error {
            self.detach("Terminal connection could not keep up. Attach again.");
        }
    }

    fn update(self, cx: Scope<FeedEvent>) {
        let listing = self.catalog.with(Catalog::updated);
        if let Some(listing) = listing {
            if !listing.connected {
                self.detach("");
            }
            self.listing.set(listing);
        }
        let Some(api) = self.terminal.api::<GhosttyTerminalApi>() else {
            return;
        };
        let updates = self.viewer.with(|viewer| {
            let Some(viewer) = viewer else { return Ok(()) };
            if let Some((grid, deadline)) = viewer.grid_wait {
                if api.cols() != u32::from(grid.cols) || api.rows() != u32::from(grid.rows) {
                    return if Instant::now() >= deadline {
                        Err(format!(
                            "Could not match the {}×{} terminal grid",
                            grid.cols, grid.rows
                        ))
                    } else {
                        Ok(())
                    };
                }
                viewer.grid_wait = None;
            }
            let mut consumed = 0;
            let mut first_output = true;
            for _ in 0..8 {
                match viewer.attachment.events.try_recv() {
                    Ok(ViewerEvent::Attached) => {
                        self.mode.set(Some(viewer.mode));
                        self.notice.set(String::new());
                        if viewer.mode == Mode::Control {
                            api.focus();
                        }
                    }
                    Ok(ViewerEvent::Grid(grid)) => {
                        if u32::from(grid.cols) * u32::from(grid.rows) > MAX_OBSERVER_CELLS {
                            if !first_output {
                                cx.emit(FeedEvent::Feeding(false));
                            }
                            return Err(format!(
                                "Observer grid {}×{} is too large to display",
                                grid.cols, grid.rows
                            ));
                        }
                        // Every observer RESIZE is followed by an authoritative replacement paint.
                        api.reset();
                        self.screen_grid.set(Some(grid));
                        viewer.grid_wait = Some((grid, Instant::now() + GRID_TIMEOUT));
                        break;
                    }
                    Ok(ViewerEvent::Output(bytes)) => {
                        if first_output {
                            // NSH delivers these markers and child Data events in emission order.
                            cx.emit(FeedEvent::Feeding(true));
                            first_output = false;
                        }
                        api.write_bytes(&bytes);
                        consumed += bytes.len() as u32;
                    }
                    Ok(ViewerEvent::Closed(reason)) => {
                        if !first_output {
                            cx.emit(FeedEvent::Feeding(false));
                        }
                        return Err(reason);
                    }
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                        if !first_output {
                            cx.emit(FeedEvent::Feeding(false));
                        }
                        return Err("Terminal connection closed".into());
                    }
                }
            }
            if !first_output {
                cx.emit(FeedEvent::Feeding(false));
            }
            if consumed > 0 {
                if viewer.mode == Mode::Control && self.screen_grid.get_untracked().is_some() {
                    self.screen_grid.set(None);
                }
                viewer
                    .attachment
                    .commands
                    .try_send(ViewerCommand::Consumed(consumed))
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        });
        if let Err(error) = updates {
            self.detach(&error);
        }
    }

    fn reconnect(self) {
        self.detach("");
        self.listing.set(Listing::default());
        let (runtime, endpoint) = SETTINGS
            .get()
            .expect("configured before creating the window");
        self.catalog
            .replace(Catalog::start(runtime, endpoint.clone()));
    }

    fn attach_selected(self, mode: Mode) {
        if let Some(address) = self.selected.get_untracked() {
            self.attach(address, mode);
        }
    }
}

#[component]
fn ClientWindow(props: WindowProps, cx: Scope<FeedEvent>) -> impl IntoElement {
    let (runtime, endpoint) = SETTINGS
        .get()
        .expect("configured before creating the window");
    let cell_width = (measure_text(
        &format_font_css(FONT, FONT_SIZE, false, false),
        "0000000000",
    )
    .0 / 10.0)
        .max(1.0);
    let state = WindowState {
        catalog: stored(Catalog::start(runtime, endpoint.clone())),
        viewer: stored(None),
        terminal: component_ref::<GhosttyTerminal>(),
        listing: signal_with(Listing::default(), SignalEquals::Never),
        selected: signal(None),
        screen_grid: signal(None),
        viewport: signal(None),
        cell_width,
        mode: signal(None),
        notice: signal(String::new()),
        generation: stored(0),
    };
    let picker = signal(false);
    let launcher = signal(false);
    set_interval(UPDATE_PERIOD, move || state.update(cx));

    on_key("mod+k", move |_| {
        launcher.set(false);
        picker.update(|open| *open = !*open);
    });
    let editing = KeyOptions {
        when: When::Always,
        over_focused: true,
        ..Default::default()
    };
    effect(move || {
        if launcher.get() {
            return;
        }
        on_key_with("mod+c", editing, move |_| {
            if let Some(api) = state.terminal.api::<GhosttyTerminalApi>() {
                let selection = api.selection_text();
                if !selection.is_empty() {
                    let write = set_clipboard(selection);
                    spawn(async move {
                        write.await;
                    });
                }
            }
        });
        on_key_with("mod+v", editing, move |_| {
            if state.mode.get_untracked() != Some(Mode::Control) {
                return;
            }
            let generation = state.generation.get();
            let clip = clipboard_string();
            spawn(async move {
                let text = clip.await;
                if let Some(api) = state.terminal.api::<GhosttyTerminalApi>()
                    && state.mode.get_untracked() == Some(Mode::Control)
                    && state.generation.get() == generation
                {
                    api.paste(text);
                }
            });
        });
    });

    let destination = match endpoint {
        Endpoint::Local(_) => "Local".to_owned(),
        Endpoint::Ssh(host) => host.clone(),
    };
    view()
        .flex_1()
        .flex_col()
        .bg(color(20, 23, 29))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .p(px(8.0))
                .child(button(
                    move || selected_label(state),
                    move || {
                        launcher.set(false);
                        picker.update(|open| *open = !*open);
                    },
                ))
                .child(
                    button("Observe", move || state.attach_selected(Mode::Observe)).disabled(
                        move || {
                            state.selected.get().is_none()
                                || !state.listing.with(|list| list.connected)
                        },
                    ),
                )
                .child(
                    button("Take control", move || state.attach_selected(Mode::Control)).disabled(
                        move || {
                            state.selected.get().is_none()
                                || !state.listing.with(|list| list.connected)
                        },
                    ),
                )
                .child(
                    button("Detach", move || state.detach("Detached"))
                        .disabled(move || state.selected.get().is_none()),
                )
                .child(
                    button("New", move || {
                        picker.set(false);
                        launcher.update(|open| *open = !*open);
                    })
                    .disabled(move || !state.listing.with(|list| list.connected)),
                )
                .child(view().flex_1())
                .child(button("Reconnect", move || state.reconnect())),
        )
        .child(dynamic(move || {
            if !picker.get() {
                return view().into_element();
            }
            let mut choices = view().flex_col().gap(px(3.0)).p(px(8.0));
            state.listing.with(|list| {
                for terminal in list.terminals.values().filter(|t| t.available()) {
                    let suffix = terminal
                        .status
                        .as_ref()
                        .map(|s| s.state.as_str())
                        .unwrap_or("unknown");
                    let label = format!("{}  ·  {}", terminal.label(), suffix);
                    let address = terminal.address.clone();
                    choices =
                        std::mem::replace(&mut choices, view()).child(button(label, move || {
                            picker.set(false);
                            state.attach(address.clone(), Mode::Observe);
                        }));
                }
            });
            scroll().max_h(px(160.0)).child(choices).into_element()
        }))
        .child(dynamic(move || {
            if launcher.get() {
                launch_form(state, launcher).into_element()
            } else {
                view().into_element()
            }
        }))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .overflow_hidden()
                .on_layout(move |bounds: &Bounds<Points>| {
                    let next = Grid {
                        cols: (bounds.size.width.0 / state.cell_width)
                            .floor()
                            .clamp(1.0, u16::MAX as f32) as u16,
                        rows: (bounds.size.height.0 / LINE_HEIGHT)
                            .floor()
                            .clamp(1.0, u16::MAX as f32) as u16,
                    };
                    if state.viewport.get_untracked() != Some(next) {
                        state.viewport.set(Some(next));
                    }
                })
                .child(
                    scroll().horizontal().h_full().min_w(px(0.0)).child(
                        scroll()
                            .w(move || pane_size(state, true))
                            .h(move || visible_height(state))
                            .child(
                                ghostty_terminal()
                                    .component_ref(&state.terminal)
                                    .renderer(TerminalRendererMode::Canvas)
                                    .theme(TerminalThemeName::GhosttyDark)
                                    .font_family(FONT)
                                    .font_size(px(FONT_SIZE))
                                    .line_height(px(LINE_HEIGHT))
                                    .padding(px(0.0))
                                    .ligatures(false)
                                    .auto_detect_links(false)
                                    .clipboard_read(false)
                                    .clipboard_write(false)
                                    .w(move || pane_size(state, true))
                                    .h(move || pane_size(state, false))
                                    .flex_shrink(0.0)
                                    .on_data(move |data: &SharedString| {
                                        let bytes = data.as_bytes().to_vec();
                                        if bytes.len() > 256 * 1024 {
                                            if state.mode.get_untracked() == Some(Mode::Control) {
                                                state
                                                    .notice
                                                    .set("Terminal input exceeds 256 KiB".into());
                                            }
                                            return;
                                        }
                                        let command = if props.feeding.get_untracked() {
                                            ViewerCommand::Automatic(bytes)
                                        } else {
                                            ViewerCommand::Input(bytes)
                                        };
                                        state.command(command, true);
                                    })
                                    .on_resize(move |event: &GhosttyTerminalEvent| {
                                        if let GhosttyTerminalEvent::Resize(cols, rows) = *event {
                                            state.command(
                                                ViewerCommand::Resize(Grid {
                                                    cols: cols as u16,
                                                    rows: rows as u16,
                                                }),
                                                true,
                                            );
                                        }
                                    }),
                            ),
                    ),
                ),
        )
        .child(
            view().px(px(10.0)).py(px(6.0)).child(
                text(move || {
                    let connected = if state.listing.with(|l| l.connected) {
                        "Connected"
                    } else {
                        "Disconnected"
                    };
                    let mode = match state.mode.get() {
                        Some(Mode::Observe) => " · Observe only",
                        Some(Mode::Control) => " · Control",
                        None => "",
                    };
                    let notice = state.notice.get();
                    let notice = if notice.is_empty() {
                        state.listing.with(|l| l.notice.clone()).unwrap_or_default()
                    } else {
                        notice
                    };
                    if notice.is_empty() {
                        format!("{destination} · {connected}{mode}")
                    } else {
                        format!("{destination} · {connected}{mode} · {notice}")
                    }
                })
                .text_size(px(12.0))
                .text_color(color(188, 198, 211)),
            ),
        )
}

fn selected_label(state: WindowState) -> String {
    let Some(id) = state.selected.get() else {
        return "Terminals  ▾".into();
    };
    state.listing.with(|list| {
        list.terminals.get(&id).map_or_else(
            || format!("{id}  ▾"),
            |entry| {
                let status = entry
                    .status
                    .as_ref()
                    .map(|s| s.state.as_str())
                    .unwrap_or("unknown");
                format!("{}  ·  {status}  ▾", entry.label())
            },
        )
    })
}

fn pane_size(state: WindowState, horizontal: bool) -> Points {
    let grid = state
        .screen_grid
        .get()
        .or_else(|| state.viewport.get())
        .unwrap_or(Grid { cols: 80, rows: 24 });
    let extra = if state.screen_grid.get().is_some() {
        0.5
    } else {
        0.1
    };
    if horizontal {
        px(state.cell_width * (f32::from(grid.cols) + extra))
    } else {
        px(LINE_HEIGHT * (f32::from(grid.rows) + extra))
    }
}

fn visible_height(state: WindowState) -> Points {
    let rows = state.viewport.get().map_or(24, |grid| grid.rows);
    px(LINE_HEIGHT * (f32::from(rows) + 0.1))
}

fn launch_form(state: WindowState, visible: Signal<bool>) -> impl IntoElement {
    let command = signal(String::new());
    let cwd = signal(String::new());
    let start = move || {
        let line = command.get_untracked();
        let cwd = cwd.get_untracked();
        if line.trim().is_empty() || cwd.trim().is_empty() {
            state
                .notice
                .set("Enter a command and its working directory on the execution host".into());
            return;
        }
        if state
            .catalog
            .with(|catalog| catalog.launch.try_send(Launch { line, cwd }))
            .is_err()
        {
            state.notice.set("Could not queue launch".into());
            return;
        }
        state.notice.set(String::new());
        visible.set(false);
    };
    view()
        .flex_row()
        .gap(px(6.0))
        .p(px(8.0))
        .child(
            input()
                .flex_1()
                .placeholder("Command")
                .value(command)
                .on_change(move |value: &str| command.set(value.to_owned())),
        )
        .child(
            input()
                .flex_1()
                .placeholder("Working directory on host")
                .value(cwd)
                .on_change(move |value: &str| cwd.set(value.to_owned())),
        )
        .child(button("Start", start))
}

fn button(label: impl IntoReactive<SharedString>, press: impl Fn() + 'static) -> View {
    view()
        .role(AccessibilityRole::Button)
        .focusable(true)
        .on_press(press)
        .bg(color(37, 43, 54))
        .rounded(px(5.0))
        .px(px(9.0))
        .py(px(5.0))
        .child(
            text(label)
                .text_size(px(13.0))
                .text_color(color(231, 237, 245)),
        )
}

fn color(r: u8, g: u8, b: u8) -> Hsla {
    rgb(u32::from_be_bytes([0, r, g, b])).into()
}
