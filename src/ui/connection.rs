use std::path::PathBuf;

use nsh_core::{element::input, prelude::*};

use crate::{
    core::{Catalog, Listing},
    hosts::{Host, Hosts},
    wire::{Endpoint, local_core_executable, start_local_core},
};

use super::{WindowState, color, settings, title_bar_height};

#[derive(Clone)]
pub(super) struct Machine {
    pub host: Host,
    pub endpoint: Option<Endpoint>,
    pub listing: Signal<Listing>,
    catalog: Stored<Option<Catalog>>,
}

impl Machine {
    fn new(host: Host, endpoint: Result<Endpoint, String>) -> Self {
        let mut listing = Listing::default();
        let (endpoint, catalog) = match endpoint {
            Ok(endpoint) => {
                let catalog = Catalog::start(&settings().runtime, endpoint.clone());
                (Some(endpoint), Some(catalog))
            }
            Err(error) => {
                listing.notice = Some(error);
                (None, None)
            }
        };
        Self {
            host,
            endpoint,
            listing: signal_with(listing, SignalEquals::Never),
            catalog: stored(catalog),
        }
    }

    pub(super) fn label(&self) -> String {
        match &self.host {
            Host::Local if cfg!(target_os = "macos") => "This Mac".into(),
            Host::Local => "This computer".into(),
            Host::Ssh(address) => address.clone(),
        }
    }
}

impl PartialEq for Machine {
    fn eq(&self, other: &Self) -> bool {
        self.host == other.host && self.listing == other.listing
    }
}

impl Eq for Machine {}

#[derive(Clone, Copy)]
pub(super) struct ConnectionSetup {
    owner: Owner,
    saved: Stored<Hosts>,
    pending_pick: Stored<Option<Host>>,
    save_error: Stored<Option<String>>,
    pub(super) machines: Signal<Vec<Machine>>,
    pub(super) active: Signal<Host>,
    pub(super) editing_ssh: Signal<bool>,
    address: Signal<String>,
    local_start: Signal<Option<LocalStart>>,
    local_generation: Stored<u64>,
}

#[derive(Clone, PartialEq, Eq)]
enum LocalStart {
    Checking,
    Available(PathBuf),
    Missing,
    Starting,
}

impl ConnectionSetup {
    pub(super) fn new(explicit: Option<Endpoint>) -> Self {
        let saved = Hosts::load().unwrap_or_default();
        let default_local = || Endpoint::local_default().map_err(|error| error.to_string());
        let (local, explicit_host) = match explicit {
            Some(endpoint @ Endpoint::Local(_)) => (Ok(endpoint), Some(Host::Local)),
            Some(Endpoint::Ssh(address)) => (default_local(), Some(Host::Ssh(address))),
            None => (default_local(), None),
        };
        let mut machines = vec![Machine::new(Host::Local, local)];
        for address in saved.ssh.iter().cloned().chain(
            explicit_host
                .iter()
                .chain(saved.last.iter())
                .filter_map(|host| match host {
                    Host::Ssh(address) => Some(address.clone()),
                    Host::Local => None,
                }),
        ) {
            let host = Host::Ssh(address.clone());
            if !machines.iter().any(|machine| machine.host == host) {
                machines.push(Machine::new(host, Ok(Endpoint::Ssh(address))));
            }
        }
        let active = explicit_host
            .clone()
            .or_else(|| saved.last.clone())
            .unwrap_or(Host::Local);
        Self {
            owner: Owner::current(),
            saved: stored(saved),
            pending_pick: stored(explicit_host),
            save_error: stored(None),
            machines: signal(machines),
            active: signal(active),
            editing_ssh: signal(false),
            address: signal(String::new()),
            local_start: signal(None),
            local_generation: stored(0),
        }
    }

    pub(super) fn machine(self, host: &Host) -> Option<Machine> {
        self.machines.with_untracked(|machines| {
            machines
                .iter()
                .find(|machine| &machine.host == host)
                .cloned()
        })
    }

    pub(super) fn update(self, state: WindowState) {
        for machine in self.machines.get_untracked() {
            let Some(listing) = machine
                .catalog
                .with(|catalog| catalog.as_mut().and_then(Catalog::updated))
            else {
                continue;
            };
            let was_connected = machine.listing.with_untracked(|list| list.connected);
            let connected = listing.connected;
            let failed = listing.notice.is_some();
            machine.listing.set(listing);
            if connected && !was_connected {
                let chosen = self.pending_pick.with(|pending| {
                    if pending.as_ref() == Some(&machine.host) {
                        pending.take();
                        true
                    } else {
                        false
                    }
                });
                if chosen {
                    self.active.set(machine.host.clone());
                }
                self.save_connection(&machine, chosen);
            } else if !connected {
                if was_connected {
                    state.detach_host(&machine.host);
                }
                if failed
                    && machine.host == Host::Local
                    && self.local_start.with_untracked(Option::is_none)
                {
                    self.check_local_start();
                }
            }
        }
        if let Some(error) = self.save_error.with(Option::take) {
            state.notice.set(error);
        }
    }

    pub(super) fn pick(self, host: Host) {
        let Some(machine) = self.machine(&host) else {
            return;
        };
        if machine.listing.with_untracked(|listing| listing.connected) {
            self.active.set(host);
            self.pending_pick.replace(None);
            self.save_connection(&machine, true);
        } else {
            self.pending_pick.replace(Some(host));
        }
    }

    fn save_connection(self, machine: &Machine, chosen: bool) {
        let Some(endpoint) = &machine.endpoint else {
            return;
        };
        let result = self.saved.with(|saved| match (&machine.host, chosen) {
            (Host::Local, true) if Endpoint::local_default().ok().as_ref() == Some(endpoint) => {
                saved.remember(Host::Local)
            }
            (Host::Ssh(address), true) => saved.remember(Host::Ssh(address.clone())),
            (Host::Ssh(address), false) => saved.learn(address.clone()),
            (Host::Local, _) => Ok(()),
        });
        if let Err(error) = result {
            self.save_error
                .replace(Some(format!("Couldn’t save this connection ({error})")));
        }
    }

    pub(super) fn retry(self, host: &Host) {
        let Some(machine) = self.machine(host) else {
            return;
        };
        if !machine
            .listing
            .with_untracked(|listing| !listing.connected && listing.notice.is_some())
        {
            return;
        }
        let Some(endpoint) = machine.endpoint else {
            return;
        };
        if *host == Host::Local {
            self.local_generation
                .with(|generation| *generation = generation.wrapping_add(1));
            self.local_start.set(None);
        }
        machine.listing.set(Listing::default());
        machine
            .catalog
            .replace(Some(Catalog::start(&settings().runtime, endpoint)));
    }

    pub(super) fn status_for(self, machine: &Machine) -> &'static str {
        machine.listing.with(|listing| {
            if listing.connected {
                "Connected"
            } else if machine.host == Host::Local
                && self.local_start.get() == Some(LocalStart::Starting)
            {
                "Starting…"
            } else if listing.notice.is_some() {
                "Couldn’t connect"
            } else {
                "Connecting…"
            }
        })
    }

    pub(super) fn action_for(
        self,
        machine: &Machine,
    ) -> Option<(&'static str, impl Fn() + 'static)> {
        if machine.endpoint.is_none()
            || !machine
                .listing
                .with(|listing| !listing.connected && listing.notice.is_some())
        {
            return None;
        }
        let local_start = if machine.host == Host::Local {
            self.local_start.get()
        } else {
            None
        };
        let label = match &local_start {
            Some(LocalStart::Checking | LocalStart::Starting) => return None,
            Some(LocalStart::Available(_)) => "Start hc",
            Some(LocalStart::Missing) => "Install Herdr Core",
            None => "Reconnect",
        };
        let host = machine.host.clone();
        Some((label, move || match local_start {
            Some(LocalStart::Available(_)) => self.start_here(),
            Some(LocalStart::Missing) => {
                let opening = open_url("https://github.com/herdrdev/herdr-core#install");
                self.await_result(async move {
                    opening.await;
                });
            }
            _ => self.retry(&host),
        }))
    }

    pub(super) fn edit_ssh(self, address: String) {
        self.address.set(address);
        self.editing_ssh.set(true);
    }

    pub(super) fn forget(self, state: WindowState, host: &Host) {
        let Host::Ssh(address) = host else {
            return;
        };
        let Some(machine) = self.machine(host) else {
            return;
        };
        let saved_last = match self.saved.with(|saved| {
            saved.forget(address)?;
            Ok::<_, std::io::Error>(saved.last.clone())
        }) {
            Ok(last) => last,
            Err(error) => {
                state
                    .notice
                    .set(format!("Couldn’t forget {address} ({error})"));
                return;
            }
        };
        self.pending_pick.with(|pending| {
            if pending.as_ref() == Some(host) {
                pending.take();
            }
        });
        machine.catalog.replace(None);
        self.machines.update(|machines| {
            machines.retain(|machine| &machine.host != host);
        });
        machine.listing.set(Listing::default());
        if self.active.with_untracked(|active| active == host) {
            let fallback = self.machines.with_untracked(|machines| {
                let mut connected = machines
                    .iter()
                    .filter(|machine| machine.listing.with_untracked(|listing| listing.connected));
                connected
                    .clone()
                    .find(|machine| Some(&machine.host) == saved_last.as_ref())
                    .or_else(|| connected.next())
                    .map(|machine| machine.host.clone())
                    .unwrap_or(Host::Local)
            });
            self.active.set(fallback);
        }
        state.forget_host(host);
    }

    fn add_ssh(self, address: String) {
        let host = Host::Ssh(address.clone());
        if self.machine(&host).is_some() {
            self.retry(&host);
        } else {
            let machine = self
                .owner
                .run(|| Machine::new(host.clone(), Ok(Endpoint::Ssh(address))));
            self.machines.update(|machines| machines.push(machine));
        }
        self.pick(host);
        self.editing_ssh.set(false);
    }

    pub(super) fn await_result(self, future: impl Future<Output = ()> + 'static) {
        self.owner.run(|| {
            spawn(future);
        });
    }

    fn check_local_start(self) {
        self.local_start.set(Some(LocalStart::Checking));
        let generation = self.local_generation.with(|current| *current);
        let task = settings().runtime.spawn(local_core_executable());
        self.await_result(async move {
            let result = task.await;
            if self.local_generation.with(|current| *current) == generation {
                self.local_start.set(Some(match result {
                    Ok(Ok(path)) => LocalStart::Available(path),
                    _ => LocalStart::Missing,
                }));
            }
        });
    }

    fn start_here(self) {
        let Some(LocalStart::Available(executable)) = self.local_start.get_untracked() else {
            return;
        };
        let Some(machine) = self.machine(&Host::Local) else {
            return;
        };
        let Some(Endpoint::Local(socket)) = machine.endpoint else {
            return;
        };
        self.local_start.set(Some(LocalStart::Starting));
        let generation = self.local_generation.with(|current| *current);
        let start = executable.clone();
        let task = settings()
            .runtime
            .spawn(async move { start_local_core(&start, &socket).await });
        self.await_result(async move {
            let result = task
                .await
                .unwrap_or_else(|error| Err(format!("Couldn’t start Herdr Core ({error})")));
            if self.local_generation.with(|current| *current) != generation {
                return;
            }
            match result {
                Ok(()) => self.retry(&Host::Local),
                Err(error) => {
                    machine
                        .listing
                        .update(|listing| listing.notice = Some(error));
                    self.local_start
                        .set(Some(LocalStart::Available(executable)));
                }
            }
        });
    }
}

pub(super) fn panel(state: WindowState) -> impl IntoElement {
    let setup = state.setup;
    let submit = move |address: &str| {
        let address = address.trim();
        if !address.is_empty() {
            setup.add_ssh(address.to_owned());
            state.focus_terminal();
        }
    };
    let cancel = move || {
        setup.editing_ssh.set(false);
        state.focus_terminal();
    };
    view()
        .absolute()
        .inset_0()
        .pt(title_bar_height)
        .px(px(24.0))
        .items_center()
        .justify_center()
        .bg(color(22, 25, 34))
        .child(
            view()
                .w_full()
                .max_w(px(320.0))
                .flex_col()
                .gap(px(10.0))
                .child(
                    text("Connect over SSH")
                        .text_size(px(17.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(235, 240, 248)),
                )
                .child(
                    input()
                        .label("SSH address")
                        .value(move || setup.address.get())
                        .placeholder("SSH alias or user@host")
                        .auto_focus(true)
                        .on_change(move |text: &str| setup.address.set(text.to_owned()))
                        .on_submit(submit)
                        .on_key_press(move |key: &str| {
                            if key == "Escape" {
                                cancel();
                            }
                        })
                        .h(px(38.0))
                        .px(px(10.0))
                        .rounded(px(7.0))
                        .bg(color(35, 42, 53))
                        .text_color(color(235, 240, 248)),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap(px(8.0))
                        .child(action("Cancel", cancel))
                        .child(
                            action("Connect", move || submit(&setup.address.get_untracked()))
                                .disabled(move || {
                                    setup.address.with(|address| address.trim().is_empty())
                                }),
                        ),
                ),
        )
}

fn action(label: &'static str, press: impl Fn() + 'static) -> View {
    view()
        .role(AccessibilityRole::Button)
        .label(label)
        .focusable(true)
        .on_press(press)
        .h(px(34.0))
        .px(px(11.0))
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .bg(color(43, 52, 67))
        .hover(|style| style.bg(color(56, 68, 85)))
        .focus_visible(|style| style.bg(color(59, 73, 96)))
        .child(
            text(label)
                .text_size(px(13.0))
                .text_color(color(231, 237, 245)),
        )
}
