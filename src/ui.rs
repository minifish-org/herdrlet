use std::{
    collections::BTreeMap,
    sync::OnceLock,
    time::{Duration, Instant},
};

use nsh_core::{
    element::desktop::{MenuItem, OpenChange, popup_menu_at, quit, window as app_window},
    keymap::When,
    prelude::*,
};
use nsh_ghostty::{
    GhosttyTerminal, GhosttyTerminalApi, GhosttyTerminalEvent, TerminalRendererMode,
    TerminalThemeName, ghostty_terminal, painter::format_font_css,
};
use tokio::{runtime::Handle, sync::oneshot};

use crate::{
    core::{Attachment, Catalog, Grid, Listing, Terminal, ViewerCommand, ViewerEvent, start_shell},
    wire::Endpoint,
};

const FONT: &str = "Menlo";
const FONT_SIZE: f32 = 13.0;
const LINE_HEIGHT: f32 = 18.0;
const UPDATE_PERIOD: Duration = Duration::from_millis(12);
const GRID_TIMEOUT: Duration = Duration::from_secs(2);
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
    grid_wait: Option<(Grid, Instant)>,
}

struct PendingLaunch {
    outcome: oneshot::Receiver<Result<Terminal, String>>,
    generation: u64,
}

#[derive(Clone, Copy)]
struct WindowState {
    catalog: Stored<Catalog>,
    viewer: Stored<Option<Viewer>>,
    pending_launch: Stored<Option<PendingLaunch>>,
    launching: Signal<bool>,
    terminal: ComponentRef<GhosttyTerminal>,
    terminal_generation: Stored<Option<u64>>,
    listing: Signal<Listing>,
    selected: Signal<Option<String>>,
    screen_grid: Signal<Option<Grid>>,
    viewport: Signal<Option<Grid>>,
    cell_width: f32,
    attached: Signal<bool>,
    notice: Signal<String>,
    generation: Signal<u64>,
}

impl WindowState {
    fn attach(self, address: String) {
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
        self.start_attachment(address);
    }

    fn start_attachment(self, address: String) {
        let Some(grid) = self.viewport.get_untracked() else {
            self.notice.set("Terminal view is still opening".into());
            return;
        };
        self.detach("");
        self.selected.set(Some(address.clone()));
        self.notice.set("Opening terminal…".into());
        // The widget debounces layout resizes. Hold the attach grid until
        // the first paint is decoded at the requested geometry.
        self.screen_grid.set(Some(grid));
        let (runtime, endpoint) = SETTINGS
            .get()
            .expect("configured before creating the window");
        self.viewer.replace(Some(Viewer {
            attachment: Attachment::start(runtime, endpoint.clone(), address, grid),
            grid_wait: Some((grid, Instant::now() + GRID_TIMEOUT)),
        }));
    }

    fn detach(self, notice: &str) {
        self.generation
            .update(|value| *value = value.wrapping_add(1));
        self.viewer.replace(None);
        self.attached.set(false);
        self.screen_grid.set(None);
        self.notice.set(notice.to_owned());
    }

    fn command(self, command: ViewerCommand) {
        if !self.attached.get_untracked() {
            return;
        }
        let error = self.viewer.with(|viewer| {
            viewer
                .as_ref()
                .is_some_and(|viewer| viewer.attachment.commands.try_send(command).is_err())
        });
        if error {
            self.detach("Terminal connection could not keep up. Open it again.");
        }
    }

    fn launch(self) {
        if self.launching.get_untracked() || !self.listing.with_untracked(|list| list.connected) {
            return;
        }
        let Some(grid) = self.viewport.get_untracked() else {
            self.notice.set("Terminal view is still opening".into());
            return;
        };
        let (runtime, endpoint) = SETTINGS
            .get()
            .expect("configured before creating the window");
        self.pending_launch.replace(Some(PendingLaunch {
            outcome: start_shell(runtime, endpoint.clone(), grid),
            generation: self.generation.get_untracked(),
        }));
        self.launching.set(true);
        self.notice.set("Starting terminal…".into());
    }

    fn update_launch(self) -> bool {
        let completed = self.pending_launch.with(|slot| {
            let pending = slot.as_mut()?;
            let result = match pending.outcome.try_recv() {
                Ok(result) => result,
                Err(oneshot::error::TryRecvError::Empty) => return None,
                Err(oneshot::error::TryRecvError::Closed) => Err(
                    "The launch connection closed. Check the terminal list before retrying.".into(),
                ),
            };
            let generation = pending.generation;
            *slot = None;
            Some((generation, result))
        });
        let Some((generation, result)) = completed else {
            return false;
        };
        self.launching.set(false);
        match result {
            Ok(terminal)
                if terminal.available()
                    && generation == self.generation.get_untracked()
                    && self.listing.with_untracked(|list| list.connected) =>
            {
                // A successful run identifies this launch's terminal even if
                // the event subscription has not published its record yet.
                self.start_attachment(terminal.address);
                return true;
            }
            Ok(terminal) => self.notice.set(format!("Started {}", terminal.label())),
            Err(error) => self.notice.set(error),
        }
        false
    }

    fn update(self, cx: Scope<FeedEvent>) {
        let listing = self.catalog.with(Catalog::updated);
        if let Some(listing) = listing {
            if !listing.connected {
                self.detach("");
            }
            self.listing.set(listing);
        }
        if self.update_launch()
            || self.terminal_generation.get() != Some(self.generation.get_untracked())
        {
            return;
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
                        self.attached.set(true);
                        self.notice.set(String::new());
                        api.focus();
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
                if self.screen_grid.get_untracked().is_some() {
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
        self.pending_launch.replace(None);
        self.launching.set(false);
        self.detach("");
        self.listing.set(Listing::default());
        let (runtime, endpoint) = SETTINGS
            .get()
            .expect("configured before creating the window");
        self.catalog
            .replace(Catalog::start(runtime, endpoint.clone()));
    }

    fn focus_terminal(self) {
        if self.attached.get_untracked()
            && let Some(api) = self.terminal.api::<GhosttyTerminalApi>()
        {
            api.focus();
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
        pending_launch: stored(None),
        launching: signal(false),
        terminal: component_ref::<GhosttyTerminal>(),
        terminal_generation: stored(None),
        listing: signal_with(Listing::default(), SignalEquals::Never),
        selected: signal(None),
        screen_grid: signal(None),
        viewport: signal(None),
        cell_width,
        attached: signal(false),
        notice: signal(String::new()),
        generation: signal(0),
    };
    let menu_open = signal(false);
    let picker_button = element_ref();
    set_interval(UPDATE_PERIOD, move || state.update(cx));

    let new_terminal = move || state.launch();
    let open_terminals = move || open_terminal_menu(state, picker_button, menu_open);
    let shortcuts = KeyOptions {
        when: When::Always,
        over_focused: true,
        ..Default::default()
    };
    on_key_with("mod+n", shortcuts, move |_| new_terminal());
    on_key_with("mod+k", shortcuts, move |_| open_terminals());
    effect(move || {
        if menu_open.get() {
            return;
        }
        on_key_with("mod+c", shortcuts, move |_| {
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
        on_key_with("mod+v", shortcuts, move |_| {
            if !state.attached.get_untracked() {
                return;
            }
            let generation = state.generation.get_untracked();
            let clip = clipboard_string();
            spawn(async move {
                let text = clip.await;
                if let Some(api) = state.terminal.api::<GhosttyTerminalApi>()
                    && state.attached.get_untracked()
                    && state.generation.get_untracked() == generation
                {
                    api.paste(text);
                }
            });
        });
    });

    let destination = match endpoint {
        Endpoint::Local(_) => None,
        Endpoint::Ssh(host) => Some(host.clone()),
    };
    view()
        .relative()
        .flex_1()
        .flex_col()
        .bg(color(20, 23, 29))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .p(px(8.0))
                .child(
                    button("New Terminal", new_terminal)
                        .tooltip(text("New Terminal (⌘N)"))
                        .bg(color(42, 76, 128))
                        .disabled(move || {
                            state.launching.get() || !state.listing.with(|list| list.connected)
                        }),
                )
                .child(
                    button(move || selected_label(state), open_terminals)
                        .element_ref(&picker_button)
                        .tooltip(text("Open terminal (⌘K)"))
                        .disabled(move || !state.listing.with(|list| list.connected)),
                )
                .child(view().flex_1())
                .child(dynamic(move || {
                    state
                        .listing
                        .with(|list| !list.connected && list.notice.is_some())
                        .then(|| button("Reconnect", move || state.reconnect()))
                })),
        )
        .child(
            view()
                .relative()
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
                            .child(dynamic(move || {
                                terminal_view(state, props.feeding, menu_open)
                            })),
                    ),
                )
                .child(dynamic(move || {
                    if state.listing.with(|list| list.connected)
                        && state.selected.get().is_none()
                        && !state.launching.get()
                    {
                        view()
                            .absolute()
                            .inset_0()
                            .items_center()
                            .justify_center()
                            .pointer_events(PointerEvents::None)
                            .child(
                                text("⌘N starts a shell. ⌘K opens an existing terminal.")
                                    .text_size(px(14.0))
                                    .text_color(color(188, 198, 211)),
                            )
                    } else {
                        view()
                    }
                })),
        )
        .child(
            view()
                .min_h(px(29.0))
                .px(px(10.0))
                .flex_row()
                .items_center()
                .child(
                    text(move || window_status(state, destination.as_deref()))
                        .flex_1()
                        .text_size(px(12.0))
                        .text_color(color(188, 198, 211)),
                ),
        )
}

fn window_status(state: WindowState, destination: Option<&str>) -> String {
    let attached = state.attached.get();
    let selected = state.selected.get();
    let notice = state.notice.get();
    state.listing.with(|listing| {
        let mut parts = Vec::new();
        parts.extend(destination);
        if !listing.connected {
            parts.push(if listing.notice.is_some() {
                "Couldn’t connect"
            } else {
                "Connecting…"
            });
        }
        if attached
            && let Some(status) = selected
                .as_ref()
                .and_then(|id| listing.terminals.get(id))
                .and_then(|terminal| terminal.status.as_ref())
        {
            parts.push(status_label(&status.state));
        }
        if !notice.is_empty() {
            parts.push(&notice);
        } else if let Some(error) = &listing.notice {
            parts.push(error);
        }
        parts.join(" · ")
    })
}

fn status_label(state: &str) -> &str {
    match state {
        "working" => "Working",
        "idle" => "Idle",
        "blocked" => "Needs attention",
        "done" => "Done",
        "error" => "Error",
        reported => reported,
    }
}

fn terminal_choices(list: &Listing) -> impl Iterator<Item = (&Terminal, String)> {
    list.terminals
        .values()
        .filter(|terminal| terminal.available())
        .scan(BTreeMap::new(), |counts, terminal| {
            let name = terminal.label();
            let count = counts.entry(name.clone()).or_insert(0);
            *count += 1;
            let label = if *count == 1 {
                name
            } else {
                format!("{name} {count}")
            };
            Some((terminal, label))
        })
}

fn open_terminal_menu(state: WindowState, anchor: ElementRef, open: Signal<bool>) {
    if open.get_untracked() || !state.listing.with_untracked(|list| list.connected) {
        return;
    }
    open.set(true);
    let generation = state.generation.get_untracked();
    let location = anchor.measure();
    spawn(async move {
        if let Some(location) = location.await {
            let current = state.selected.get_untracked();
            let attached = state.attached.get_untracked();
            let mut items = state.listing.with_untracked(|list| {
                terminal_choices(list)
                    .map(|(terminal, label)| {
                        let address = terminal.address.clone();
                        MenuItem::new(label)
                            .checked(attached && current.as_ref() == Some(&address))
                            .on_select(move || {
                                let already_open = state.attached.get_untracked()
                                    && state.selected.get_untracked().as_ref() == Some(&address);
                                if !already_open {
                                    state.attach(address.clone());
                                }
                            })
                    })
                    .collect::<Vec<_>>()
            });
            if items.is_empty() {
                items.push(MenuItem::new("No running terminals").disabled(true));
            }
            let position = point(
                location.page.x,
                location.page.y + location.frame.size.height,
            );
            popup_menu_at(items, position).await;
        }
        open.set(false);
        if state.generation.get_untracked() == generation {
            state.focus_terminal();
        }
    });
}

fn terminal_view(
    state: WindowState,
    feeding: Prop<bool>,
    menu_open: Signal<bool>,
) -> impl IntoElement {
    // Each attachment gets its own native IME field. An emulator reset clears
    // Ghostty's text tracker but leaves the mounted input's old text intact.
    let generation = state.generation.get();
    ghostty_terminal()
        .key(generation.to_string())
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
            if state.generation.get_untracked() != generation {
                return;
            }
            let automatic = feeding.get_untracked();
            if !automatic && menu_open.get_untracked() {
                return;
            }
            let bytes = data.as_bytes();
            if bytes.len() > 256 * 1024 {
                if state.attached.get_untracked() {
                    state.notice.set("Terminal input exceeds 256 KiB".into());
                }
                return;
            }
            let command = if automatic {
                ViewerCommand::Automatic(bytes.to_vec())
            } else {
                ViewerCommand::Input(bytes.to_vec())
            };
            state.command(command);
        })
        .on_resize(move |event: &GhosttyTerminalEvent| {
            if state.generation.get_untracked() == generation
                && let GhosttyTerminalEvent::Resize(cols, rows) = *event
            {
                state.terminal_generation.replace(Some(generation));
                state.command(ViewerCommand::Resize(Grid {
                    cols: cols as u16,
                    rows: rows as u16,
                }));
            }
        })
}

fn selected_label(state: WindowState) -> String {
    let Some(id) = state.selected.get() else {
        return "Terminals  ▾".into();
    };
    state.listing.with(|list| {
        let label = terminal_choices(list)
            .find(|(terminal, _)| terminal.address == id)
            .map_or_else(|| "Terminal".to_owned(), |(_, label)| label);
        format!("{label}  ▾")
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
