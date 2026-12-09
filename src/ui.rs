mod activity;

use std::{
    collections::BTreeMap,
    sync::OnceLock,
    time::{Duration, Instant},
};

use nsh_base::{HandleEdge, ResizeHandleState, resize_handle};
use nsh_core::{
    desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes},
    element::desktop::{
        MenuItem, OpenChange, popup_menu_at, quit, title_bar, window as app_window,
    },
    keymap::When,
    prelude::*,
};
use nsh_ghostty::{
    GhosttyTerminal, GhosttyTerminalApi, GhosttyTerminalEvent, TerminalRendererMode,
    TerminalThemeName, ghostty_terminal, painter::format_font_css,
};
use tokio::{runtime::Handle, sync::oneshot};

use self::activity::{Activity, indicator};

use crate::{
    core::{Attachment, Catalog, Grid, Listing, Terminal, ViewerCommand, ViewerEvent, start_shell},
    wire::Endpoint,
};

const DEFAULT_WINDOW_WIDTH: f32 = 920.0;
const DEFAULT_SIDEBAR_WIDTH: f32 = 228.0;
const MIN_SIDEBAR_WIDTH: f32 = 168.0;
const MIN_TERMINAL_WIDTH: f32 = 240.0;
const SIDEBAR_BORDER_WIDTH: f32 = 1.0;
const SIDEBAR_BUTTON_WIDTH: f32 = 28.0;
const SIDEBAR_RIGHT_INSET: f32 = 10.0;
const TITLE_BAR_HEIGHT: f32 = 36.0;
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
    let mut bar = TitleBarOptions::default();
    bar.style = TitleBarStyle::Hidden;
    bar.height = Some(px(TITLE_BAR_HEIGHT));
    let mut attributes = WindowAttributes::default();
    attributes.title_bar = Some(bar);
    app_window()
        .id("main")
        .title("hcview")
        .attributes(attributes)
        .default_size(Size::new(px(DEFAULT_WINDOW_WIDTH), px(652.0)))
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
        if self.selected.get_untracked().as_ref() == Some(&address)
            && self.viewer.with(|viewer| viewer.is_some())
        {
            self.focus_terminal();
            return;
        }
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
        self.selected.set(None);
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
    let prefers_sidebar_open = signal(true);
    let preferred_sidebar_width = signal(DEFAULT_SIDEBAR_WIDTH);
    let window_width = signal(DEFAULT_WINDOW_WIDTH);
    let sidebar_fits =
        computed(move || window_width.get() >= MIN_SIDEBAR_WIDTH + MIN_TERMINAL_WIDTH);
    let sidebar_open = computed(move || sidebar_fits.get() && prefers_sidebar_open.get());
    let max_sidebar_width =
        computed(move || (window_width.get() - MIN_TERMINAL_WIDTH).max(MIN_SIDEBAR_WIDTH));
    let sidebar_width =
        computed(move || preferred_sidebar_width.get().min(max_sidebar_width.get()));
    let menu_open = signal(false);
    let picker_anchor = element_ref();
    set_interval(UPDATE_PERIOD, move || state.update(cx));

    let new_terminal = move || state.launch();
    let open_terminals = move || open_terminal_menu(state, picker_anchor, menu_open);
    let press_sidebar_button = move || {
        if sidebar_fits.get_untracked() {
            prefers_sidebar_open.update(|open| *open = !*open);
            state.focus_terminal();
        } else {
            open_terminals();
        }
    };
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
        .flex_row()
        .bg(color(22, 25, 34))
        .on_layout(move |bounds: &Bounds<Points>| window_width.set(bounds.size.width.0))
        .child(when(sidebar_open, move || {
            terminal_sidebar(
                state,
                new_terminal,
                sidebar_width,
                max_sidebar_width,
                preferred_sidebar_width,
            )
        }))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .pt(title_bar_height)
                .child(terminal_panel(
                    state,
                    props.feeding,
                    menu_open,
                    sidebar_open,
                    destination,
                )),
        )
        .child(window_header(
            sidebar_open,
            sidebar_fits,
            sidebar_width,
            picker_anchor,
            press_sidebar_button,
        ))
}

fn title_bar_height() -> Points {
    title_bar().top.max(px(TITLE_BAR_HEIGHT))
}

fn window_header(
    sidebar_open: Memo<bool>,
    sidebar_fits: Memo<bool>,
    sidebar_width: Memo<f32>,
    picker_anchor: ElementRef,
    on_press: impl Fn() + 'static,
) -> View {
    let stroke = color(156, 168, 187);
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .h(title_bar_height)
        .flex_row()
        .items_center()
        .pl(move || {
            let leading = title_bar().left + px(8.0);
            if sidebar_open.get() {
                px(sidebar_width.get()
                    - SIDEBAR_BORDER_WIDTH
                    - SIDEBAR_RIGHT_INSET
                    - SIDEBAR_BUTTON_WIDTH)
                .max(leading)
            } else {
                leading
            }
        })
        .window_drag(true)
        .child(
            view()
                .element_ref(&picker_anchor)
                .role(AccessibilityRole::Button)
                .label(move || {
                    if !sidebar_fits.get() {
                        "Choose Terminal"
                    } else if sidebar_open.get() {
                        "Hide Sidebar"
                    } else {
                        "Show Sidebar"
                    }
                })
                .focusable(true)
                .window_drag(false)
                .on_press(on_press)
                .size(px(SIDEBAR_BUTTON_WIDTH))
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .hover(|style| style.bg(color(44, 54, 70)))
                .focus_visible(|style| style.bg(color(59, 73, 96)))
                .child(
                    view()
                        .w(px(15.0))
                        .h(px(12.0))
                        .rounded(px(3.0))
                        .border(px(1.0))
                        .border_color(stroke)
                        .child(view().ml(px(4.0)).w(px(1.0)).h_full().bg(stroke)),
                ),
        )
}

#[derive(Clone, PartialEq)]
struct SidebarTerminal {
    address: String,
    name: String,
    activity: Activity,
}

fn terminal_sidebar(
    state: WindowState,
    new_terminal: impl Fn() + 'static,
    width: Memo<f32>,
    max_width: Memo<f32>,
    preferred_width: Signal<f32>,
) -> impl IntoElement {
    let rows = computed(move || {
        state.listing.with(|list| {
            terminal_choices(list)
                .map(|(terminal, name)| SidebarTerminal {
                    address: terminal.address.clone(),
                    name,
                    activity: Activity::from_report(
                        terminal.status.as_ref().map(|s| s.state.as_str()),
                    ),
                })
                .collect::<Vec<_>>()
        })
    });
    let drag_start = stored(0.0);
    let divider_active = signal(false);
    view()
        .relative()
        .w(move || px(width.get()))
        .flex_shrink_0()
        .flex_col()
        .pt(title_bar_height)
        .bg(color(27, 31, 39))
        .border_r(px(SIDEBAR_BORDER_WIDTH))
        .border_color(move || {
            if divider_active.get() {
                color(99, 119, 146)
            } else {
                color(45, 52, 64)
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
                    text("Terminals")
                        .flex_1()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(181, 192, 208)),
                )
                .child(
                    view()
                        .role(AccessibilityRole::Button)
                        .label("New Terminal")
                        .focusable(true)
                        .disabled(move || {
                            state.launching.get() || !state.listing.with(|list| list.connected)
                        })
                        .on_press(new_terminal)
                        .w(px(SIDEBAR_BUTTON_WIDTH))
                        .h(px(26.0))
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0))
                        .bg(color(45, 54, 68))
                        .hover(|style| style.bg(color(56, 68, 85)))
                        .focus_visible(|style| style.bg(color(58, 75, 101)))
                        .child(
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
                                        .bg(color(224, 233, 246)),
                                )
                                .child(
                                    view()
                                        .absolute()
                                        .left(px(4.0))
                                        .top(px(0.0))
                                        .w(px(2.0))
                                        .h(px(10.0))
                                        .bg(color(224, 233, 246)),
                                ),
                        ),
                ),
        )
        .child(
            scroll().flex_1().min_h(px(0.0)).child(
                view()
                    .flex_col()
                    .gap(px(3.0))
                    .px(px(8.0))
                    .pb(px(8.0))
                    .child(each(
                        move || rows.get(),
                        |row| row.address.clone(),
                        move |row, _| terminal_row(state, row),
                    )),
            ),
        )
        .child(dynamic(move || {
            state
                .listing
                .with(|list| !list.connected && list.notice.is_some())
                .then(|| {
                    view()
                        .px(px(8.0))
                        .pb(px(8.0))
                        .child(button("Reconnect", move || state.reconnect()))
                })
        }))
        .child(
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
                .on_drag_end(move |_: &Points| state.focus_terminal()),
        )
}

fn terminal_row(state: WindowState, row: ReadSignal<SidebarTerminal>) -> View {
    let activity = computed(move || row.with(|row| row.activity));
    let selected = computed(move || {
        state.selected.with(|selected| {
            selected
                .as_ref()
                .is_some_and(|id| row.with(|row| row.address == *id))
        })
    });
    view()
        .role(AccessibilityRole::Button)
        .label(move || row.with(|row| row.name.clone()))
        .optional_hint(move || activity.get().label().map(SharedString::from))
        .accessibility_state(move || AccessibilityState {
            selected: selected.get(),
            ..Default::default()
        })
        .focusable(true)
        .on_press(move || state.attach(row.with_untracked(|row| row.address.clone())))
        .bg(move || {
            if selected.get() {
                color(50, 62, 81)
            } else {
                color(27, 31, 39)
            }
        })
        .hover(|style| style.bg(color(44, 54, 70)))
        .focus_visible(|style| style.bg(color(59, 73, 96)))
        .rounded(px(7.0))
        .flex_row()
        .items_center()
        .h(px(34.0))
        .min_w(px(0.0))
        .px(px(8.0))
        .gap(px(6.0))
        .child(indicator(activity))
        .child(
            text(move || row.with(|row| row.name.clone()))
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(13.0))
                .text_color(move || {
                    if selected.get() {
                        color(242, 246, 253)
                    } else {
                        color(202, 212, 227)
                    }
                }),
        )
        .child(
            text(move || activity.get().label().unwrap_or(""))
                .flex_shrink_0()
                .text_size(px(10.0))
                .text_color(move || activity.get().color()),
        )
}

fn terminal_panel(
    state: WindowState,
    feeding: Prop<bool>,
    menu_open: Signal<bool>,
    sidebar_open: Memo<bool>,
    destination: Option<String>,
) -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(0.0))
        .flex_col()
        .pt(px(10.0))
        .px(px(10.0))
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
                .child(when(
                    move || state.selected.with(Option::is_some),
                    move || {
                        scroll().horizontal().h_full().min_w(px(0.0)).child(
                            scroll()
                                .w(move || pane_size(state, true))
                                .h(move || visible_height(state))
                                .child(dynamic(move || terminal_view(state, feeding, menu_open))),
                        )
                    },
                ))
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
                            .px(px(12.0))
                            .pointer_events(PointerEvents::None)
                            .child(
                                text(move || {
                                    state.listing.with(|list| {
                                        if list.terminals.values().any(Terminal::available) {
                                            if sidebar_open.get() {
                                                "Choose a terminal"
                                            } else {
                                                "Press ⌘K to choose a terminal"
                                            }
                                        } else {
                                            "Press ⌘N to start a shell"
                                        }
                                    })
                                })
                                .text_size(px(14.0))
                                .text_color(color(188, 198, 211)),
                            )
                    } else {
                        view()
                    }
                })),
        )
        .child(
            view().min_h(px(23.0)).flex_row().items_center().child(
                text(move || window_status(state, destination.as_deref()))
                    .flex_1()
                    .text_size(px(12.0))
                    .text_color(color(181, 192, 208)),
            ),
        )
}

fn window_status(state: WindowState, destination: Option<&str>) -> String {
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
        if !notice.is_empty() {
            parts.push(&notice);
        } else if let Some(error) = &listing.notice {
            parts.push(error);
        }
        parts.join(" · ")
    })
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
                            .on_select(move || state.attach(address.clone()))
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
