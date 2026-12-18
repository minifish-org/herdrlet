use std::{collections::BTreeMap, path::Path, time::Duration};

use base64::{Engine, engine::general_purpose::STANDARD};

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot, watch},
    time::timeout,
};

use crate::wire::{
    AUTOMATIC_INPUT, CLOSE, CREDIT, Connection, DATA, Endpoint, FACTS, FOCUS, RESIZE, read_frame,
    write_frame,
};

const RPC_TIMEOUT: Duration = Duration::from_secs(15);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const INITIAL_CREDIT: usize = 256 * 1024;
const MAX_EVENT_LINE: usize = 4 * 1024 * 1024;
pub const MAX_PUT_BYTES: usize = 8 << 20;

#[derive(Clone, Deserialize)]
pub struct Terminal {
    pub address: String,
    #[serde(default)]
    created_ms: u64,
    #[serde(default)]
    cols: u16,
    #[serde(default)]
    rows: u16,
    #[serde(default)]
    labels: BTreeMap<String, String>,
    #[serde(default)]
    pub turn: u64,
    pub status_ms: Option<u64>,
    // Only live transitions can alert. Snapshots (including missed events)
    // restore the current state without replaying old notifications.
    #[serde(skip)]
    pub status_event: u64,
    name: Option<String>,
    #[serde(default)]
    argv: Vec<String>,
    #[serde(default)]
    cwd: String,
    foreground: Option<Foreground>,
    pub status: Option<Status>,
    state: String,
    pid: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, serde::Serialize)]
pub struct Identity {
    pub core_id: String,
    pub created_ms: u64,
    pub pid: Option<u32>,
}

impl Identity {
    pub fn known(&self) -> bool {
        !self.core_id.is_empty() && self.created_ms != 0 && self.pid.is_some()
    }
}

impl Terminal {
    fn grid(&self) -> Grid {
        Grid {
            cols: self.cols,
            rows: self.rows,
        }
    }

    pub fn identity(&self, core_id: &str) -> Identity {
        Identity {
            core_id: core_id.to_owned(),
            created_ms: self.created_ms,
            pid: self.pid,
        }
    }

    pub fn seen(&self) -> Option<u64> {
        self.labels.get("herdr.seen")?.parse().ok()
    }

    // Titles, commands and foreground paths may contain private user input.
    pub fn notification_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.address)
    }

    pub fn pinned(&self) -> bool {
        self.labels
            .get("herdr.pinned")
            .is_some_and(|s| !s.is_empty())
    }

    pub fn directory(&self) -> Option<&str> {
        self.foreground
            .as_ref()
            .map(|f| f.cwd.as_str())
            .into_iter()
            .chain([self.cwd.as_str()])
            .find(|path| Path::new(path).is_absolute() && !path.contains('\0'))
    }

    pub fn label(&self) -> String {
        // Programs often animate their terminal title. Keep the row tied to the directory.
        let folder = self
            .directory()
            .map(Path::new)
            .and_then(|dir| dir.file_name().unwrap_or(dir.as_os_str()).to_str())
            .filter(|name| !name.chars().any(char::is_control))
            .unwrap_or(&self.address);
        let foreground = self
            .foreground
            .as_ref()
            .and_then(|foreground| executable_name(&foreground.name));
        let app = self
            .status
            .as_ref()
            .filter(|_| !foreground.is_some_and(is_shell))
            .and_then(|status| executable_name(&status.app))
            .or(foreground)
            .or_else(|| self.argv.first().and_then(|arg| executable_name(arg)));
        match app {
            Some("codex") => format!(">_ {folder}"),
            Some("pi" | "pi-coding-agent") => format!("π {folder}"),
            _ => folder.to_owned(),
        }
    }

    pub fn available(&self) -> bool {
        self.state == "live" && self.pid.is_some()
    }
}

fn executable_name(program: &str) -> Option<&str> {
    let name = program.rsplit(['/', '\\']).next()?;
    let name = name.strip_prefix('-').unwrap_or(name);
    (!name.is_empty()).then_some(name)
}

fn is_shell(program: &str) -> bool {
    matches!(
        program,
        "sh" | "bash" | "zsh" | "fish" | "dash" | "ksh" | "tcsh" | "nu"
    )
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
struct Foreground {
    name: String,
    cwd: String,
}

#[derive(Clone, Deserialize)]
pub struct Status {
    pub state: String,
    pub kind: Option<String>,
    pub progress: Option<u8>,
    #[serde(default)]
    app: String,
}

impl Status {
    fn phase(&self) -> (&str, Option<&str>) {
        let request = self.kind.as_deref().filter(|_| self.state == "blocked");
        (&self.state, request)
    }
}

#[derive(Clone, Default)]
pub struct Listing {
    pub core_id: String,
    pub logout_stops_programs: bool,
    pub resize_notifications: bool,
    pub terminals: BTreeMap<String, Terminal>,
    pub connected: bool,
    pub notice: Option<String>,
    seq: u64,
}

#[derive(Deserialize)]
struct Subscription {
    channel: u32,
    seq: u64,
    terminals: Vec<Terminal>,
}

#[derive(Default)]
struct EventLines {
    pending: Vec<u8>,
}

impl EventLines {
    fn apply(&mut self, listing: &mut Listing, bytes: &[u8]) -> Result<bool, String> {
        let mut changed = false;
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.pending.len() + part.len() > MAX_EVENT_LINE {
                return Err("Herdr event notification exceeds 4 MiB".into());
            }
            self.pending.extend_from_slice(part);
            if part.ends_with(b"\n") {
                changed |= listing.apply(&self.pending)?;
                self.pending.clear();
            }
        }
        Ok(changed)
    }
}

impl Listing {
    pub fn live(&self, address: &str, expected: &Identity) -> Option<&Terminal> {
        self.terminals.get(address).filter(|t| {
            t.available()
                && self.core_id == expected.core_id
                && t.pid == expected.pid
                && t.created_ms == expected.created_ms
        })
    }

    fn replace(&mut self, seq: u64, terminals: Vec<Terminal>) {
        self.seq = seq;
        self.terminals = terminals
            .into_iter()
            // A selected host has its own direct connection. Its Core can also
            // mirror peers, whose addresses are prefixed with `machine/`.
            .filter(|terminal| !terminal.address.contains('/'))
            .map(|t| (t.address.clone(), t))
            .collect();
    }

    fn apply(&mut self, notification: &[u8]) -> Result<bool, String> {
        let message: Value = decode(notification)?;
        let params = &message["params"];
        let Some(seq) = params["seq"].as_u64() else {
            return Ok(false);
        };
        if seq <= self.seq {
            return Ok(false);
        }
        if message["method"] == "missed" {
            self.replace(seq, decode_value(params["terminals"].clone())?);
            return Ok(true);
        }
        if message["method"] != "event" {
            return Ok(false);
        }
        self.seq = seq;
        let Some(address) = params["terminal"]
            .as_str()
            .filter(|address| !address.contains('/'))
        else {
            return Ok(false);
        };
        let data = &params["data"];
        match params["type"].as_str() {
            Some("created" | "restarted") => {
                self.terminals
                    .insert(address.into(), decode_value(data.clone())?);
            }
            Some("finished" | "removed") => {
                self.terminals.remove(address);
            }
            Some(kind @ ("lost" | "status" | "labels" | "turn")) => {
                let Some(terminal) = self.terminals.get_mut(address) else {
                    return Ok(false);
                };
                match kind {
                    "lost" => {
                        terminal.pid = None;
                        terminal.foreground = None;
                    }
                    "status" => {
                        let status: Option<Status> = decode_value(data["status"].clone())?;
                        if terminal.status.as_ref().map(Status::phase)
                            != status.as_ref().map(Status::phase)
                        {
                            terminal.status_event = seq;
                        }
                        terminal.status = status;
                        terminal.status_ms = data["status_ms"].as_u64();
                    }
                    "turn" => terminal.turn = decode_value(data["turn"].clone())?,
                    "labels" => {
                        terminal.labels = decode_value(data["labels"].clone())?;
                        // Marking a completed turn unread again only restores its badge.
                        if terminal.seen().is_some_and(|seen| seen >= terminal.turn)
                            && terminal.status.as_ref().is_some_and(|s| s.state == "done")
                        {
                            terminal.status_event = 0;
                        }
                    }
                    _ => unreachable!(),
                }
            }
            Some("foreground") => {
                let Some(terminal) = self.terminals.get_mut(address) else {
                    return Ok(false);
                };
                let foreground: Option<Foreground> = decode_value(data.clone())?;
                if terminal.foreground == foreground {
                    return Ok(false);
                }
                terminal.foreground = foreground;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

// A catalog is a separate stream and may lag behind a restart. Recheck on
// the connection that is about to resume or upload, before it can have effects.
async fn verify_terminal(
    connection: &mut Connection,
    address: &str,
    expected: &Identity,
) -> Result<(), String> {
    let (current, _) =
        request::<Terminal>(connection, 1, "terminal.get", json!({"terminal":address})).await?;
    if !current.available()
        || current.address != address
        || current.identity(&expected.core_id) != *expected
    {
        return Err("Terminal changed. Select it again.".into());
    }
    Ok(())
}

/// Use a separate connection so a large put never queues ahead of terminal input.
pub struct Uploader {
    connection: Connection,
    terminal: String,
}

impl Uploader {
    pub async fn connect(
        endpoint: &Endpoint,
        terminal: String,
        expected: Identity,
    ) -> Result<Self, String> {
        let mut connection = endpoint.connect().await?;
        let features = connection.negotiate().await?;
        if features.core_id != expected.core_id || !expected.known() {
            return Err("Host changed before upload".into());
        }
        verify_terminal(&mut connection, &terminal, &expected).await?;
        Ok(Self {
            connection,
            terminal,
        })
    }

    pub async fn put(&mut self, name: &str, bytes: Vec<u8>) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Put {
            bytes: usize,
            path: String,
        }
        let len = bytes.len();
        if len > MAX_PUT_BYTES {
            return Err("File exceeds 8 MiB".into());
        }
        let params =
            json!({"terminal": self.terminal, "name": name, "data": STANDARD.encode(bytes)});
        let (put, _) = request::<Put>(&mut self.connection, 2, "terminal.put", params).await?;
        if put.bytes != len {
            return Err("Incomplete upload to Herdr".into());
        }
        Ok(put.path)
    }
}

pub fn start_shell(
    runtime: &Handle,
    endpoint: Endpoint,
    size: Grid,
    display: Display,
    core_id: String,
    cwd: Option<String>,
) -> oneshot::Receiver<Result<Terminal, String>> {
    let (mut outcome, reply) = oneshot::channel();
    runtime.spawn(async move {
        let result = tokio::select! {
            () = outcome.closed() => return,
            result = launch_shell(&endpoint, size, display, &core_id, cwd.as_deref()) => result,
        };
        let _ = outcome.send(result);
    });
    reply
}

async fn launch_shell(
    endpoint: &Endpoint,
    size: Grid,
    display: Display,
    core_id: &str,
    cwd: Option<&str>,
) -> Result<Terminal, String> {
    let mut connection = endpoint.connect().await?;
    if connection.negotiate().await?.core_id != core_id {
        return Err("Herdr Core changed. Check the host before starting a terminal.".into());
    }
    let (home, shell) = host_defaults(&mut connection, cwd).await?;
    let flag = if Path::new(&shell)
        .file_name()
        .is_some_and(|name| name == "zsh")
    {
        "-il"
    } else {
        "-i"
    };
    let (terminal, _) = request(
        &mut connection,
        2,
        "terminal.run",
        json!({
            "argv": [shell, flag],
            "cwd": home,
            "no_parent": true,
            "labels": {"herdr.seen": "0"},
            "display": display.json(),
            "size": {"cols": size.cols, "rows": size.rows}
        }),
    )
    .await?;
    Ok(terminal)
}

#[derive(Deserialize)]
struct ExecOutput {
    code: Option<i32>,
    stdout: String,
}

async fn host_defaults(
    connection: &mut Connection,
    cwd: Option<&str>,
) -> Result<(String, String), String> {
    // Pass the preferred path as a separate argument, including quotes and
    // spaces. Check it before launching: a lost run reply must never retry.
    let script = r#"dir=${HOME:?}
if [ -d "$1" ] && [ -x "$1" ]; then dir=$1; fi
printf '%s\0' "$dir"; command -v zsh || printf '%s\n' "${SHELL:-/bin/sh}""#;
    let (output, _): (ExecOutput, _) = request(
        connection,
        1,
        "machine.exec",
        json!({"argv": ["/bin/sh", "-c", script,"herdrlet",cwd.unwrap_or("")], "timeout": 3}),
    )
    .await?;
    let text = if output.code == Some(0) {
        STANDARD
            .decode(output.stdout)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
    } else {
        None
    }
    .ok_or("Could not read the execution host's home directory and shell")?;
    let (home, shell) = text.split_once('\0').unwrap_or((&text, ""));
    if !Path::new(home).is_absolute() {
        return Err("The execution host did not return an absolute home directory".into());
    }
    let shell = shell.trim_end_matches('\n');
    if !Path::new(shell).is_absolute() {
        return Err("Could not find a shell on the execution host".into());
    }
    Ok((home.into(), shell.into()))
}

#[derive(Clone, Copy, Debug)]
pub enum Label {
    Seen(u64),
    Pinned(bool),
}

impl Label {
    fn change(self, terminal: &Terminal) -> Option<Value> {
        match self {
            Self::Seen(turn)
                if turn == terminal.turn && terminal.seen().is_none_or(|seen| seen < turn) =>
            {
                Some(json!({"herdr.seen": turn.to_string()}))
            }
            Self::Pinned(pinned) if terminal.pinned() != pinned => {
                Some(json!({"herdr.pinned": if pinned { "1" } else { "" }}))
            }
            _ => None,
        }
    }
}

struct LabelEdit {
    address: String,
    identity: Identity,
    label: Label,
    reply: oneshot::Sender<Result<(), String>>,
}

pub struct Catalog {
    listing: watch::Receiver<Listing>,
    edits: mpsc::Sender<LabelEdit>,
}

impl Catalog {
    pub fn label(
        &self,
        address: String,
        identity: Identity,
        label: Label,
    ) -> Result<oneshot::Receiver<Result<(), String>>, String> {
        let (reply, result) = oneshot::channel();
        self.edits
            .try_send(LabelEdit {
                address,
                identity,
                label,
                reply,
            })
            .map_err(|_| "Host is busy or disconnected".to_owned())?;
        Ok(result)
    }

    pub fn updated(&mut self) -> Option<Listing> {
        let latest = self.listing.borrow_and_update();
        latest.has_changed().then(|| latest.clone())
    }

    pub fn start(runtime: &Handle, endpoint: Endpoint) -> Self {
        let (status, listing) = watch::channel(Listing::default());
        let (edits, requested) = mpsc::channel(16);
        runtime.spawn(async move {
            if let Err(error) = catalog_loop(&endpoint, &status, requested).await {
                status.send_modify(|list| {
                    list.connected = false;
                    list.notice = Some(error);
                });
            }
        });
        Self { listing, edits }
    }
}

async fn catalog_loop(
    endpoint: &Endpoint,
    status: &watch::Sender<Listing>,
    mut edits: mpsc::Receiver<LabelEdit>,
) -> Result<(), String> {
    let result = tokio::select! {
        result = open(endpoint, "events.subscribe", json!({})) => result,
        () = status.closed() => return Ok(()),
    };
    let (mut connection, features, start, early): (_, _, Subscription, _) = result?;
    let mut listing = Listing {
        core_id: features.core_id,
        logout_stops_programs: features.logout_stops_programs,
        resize_notifications: features.resize_notifications,
        connected: true,
        ..Listing::default()
    };
    listing.replace(start.seq, start.terminals);
    let mut lines = EventLines::default();
    if let Some(early) = early {
        if early.channel != start.channel {
            return Err("Herdr delivered events on the wrong channel".into());
        }
        lines.apply(&mut listing, &early.bytes)?;
        let bytes = early.bytes.len() as u32;
        credit(&mut connection.writer, start.channel, bytes).await?;
    }
    status.send_replace(listing.clone());

    // Reuse the host subscription for infrequent metadata edits. Keep the
    // in-progress read alive across writes: cancelling read_exact loses bytes.
    let mut pending: Option<oneshot::Sender<Result<(), String>>> = None;
    let mut deadline = tokio::time::Instant::now();
    loop {
        let frame = {
            let incoming = read_frame(&mut connection.reader);
            tokio::pin!(incoming);
            loop {
                tokio::select! {
                    result = &mut incoming => break result,
                    () = status.closed() => return Ok(()),
                    () = tokio::time::sleep_until(deadline), if pending.is_some() => {
                        return Err("Terminal label update timed out".into());
                    }
                    edit = edits.recv(), if pending.is_none() => {
                        let Some(edit) = edit else { return Ok(()) };
                        let Some(terminal) = listing.live(&edit.address, &edit.identity) else {
                            let _ = edit.reply.send(Err("Terminal has changed".into()));
                            continue;
                        };
                        let Some(labels) = edit.label.change(terminal) else {
                            let _ = edit.reply.send(Ok(()));
                            continue;
                        };
                        send_rpc(&mut connection.writer, 2, "terminal.label",
                            json!({"terminal":edit.address,"labels":labels})).await?;
                        pending = Some(edit.reply);
                        deadline = tokio::time::Instant::now() + RPC_TIMEOUT;
                    }
                }
            }
        };
        let frame = match frame {
            Ok(frame) => frame,
            Err(error) => {
                return Err(connection
                    .failure(format!("Herdr connection closed ({error})"))
                    .await);
            }
        };
        if frame.channel == 0
            && frame.kind == DATA
            && let Some(done) = pending.take()
        {
            let _ = done.send(reply::<Value>(&frame.payload, 2).map(|_| ()));
        } else if frame.channel == start.channel {
            match frame.kind {
                DATA => {
                    if lines.apply(&mut listing, &frame.payload)? {
                        status.send_replace(listing.clone());
                    }
                    // Bytes in a partial line are consumed into our bounded buffer too.
                    let bytes = frame.payload.len() as u32;
                    credit(&mut connection.writer, start.channel, bytes).await?;
                }
                CLOSE => {
                    return Err(close_reason(
                        &frame.payload,
                        "Herdr event subscription closed",
                    ));
                }
                _ => {}
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub cols: u16,
    pub rows: u16,
}

impl Grid {
    fn decode(bytes: &[u8]) -> Result<Self, String> {
        let &[a, b, c, d] = bytes else {
            return Err("Invalid observer grid".into());
        };
        let cols = u16::from_le_bytes([a, b]);
        let rows = u16::from_le_bytes([c, d]);
        if cols == 0 || rows == 0 {
            return Err("Empty observer grid".into());
        }
        Ok(Self { cols, rows })
    }

    fn encode(self) -> [u8; 4] {
        let [c0, c1] = self.cols.to_le_bytes();
        let [r0, r1] = self.rows.to_le_bytes();
        [c0, c1, r0, r1]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Display {
    pub fg: u32,
    pub bg: u32,
    pub cell: Option<[u32; 2]>,
}

impl Display {
    fn json(self) -> Value {
        let fg = format!("#{:06x}", self.fg);
        let mut facts = json!({"fg": fg, "bg": format!("#{:06x}", self.bg), "cursor": fg});
        if let Some(cell) = self.cell {
            facts["cell"] = json!(cell);
        }
        facts
    }
}

pub enum ViewerCommand {
    Focus(bool),
    Facts(Display),
    Input(Vec<u8>),
    Automatic(Vec<u8>),
    Resize(Grid),
    Consumed(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachMode {
    Control,
    Observe,
    Resume,
}

pub struct AttachRequest {
    pub terminal: String,
    pub identity: Identity,
    pub grid: Grid,
    pub display: Display,
    pub history: usize,
    pub mode: AttachMode,
}

pub enum ViewerEvent {
    Attached { observing: bool },
    Grid(Grid),
    Output(Vec<u8>),
    Ended(String),
    Closed(String),
}

pub struct Attachment {
    commands: mpsc::Sender<ViewerCommand>,
    pub events: mpsc::Receiver<ViewerEvent>,
}

impl Attachment {
    pub fn send(&self, command: ViewerCommand) -> Result<(), String> {
        use mpsc::error::TrySendError;
        match self.commands.try_send(command) {
            // The worker queues Ended/Closed before exit. Let that event
            // decide whether to reconnect, even if a key or credit races it.
            Ok(()) | Err(TrySendError::Closed(_)) => Ok(()),
            Err(TrySendError::Full(_)) => {
                Err("Terminal connection could not keep up. Open it again.".into())
            }
        }
    }

    pub fn start(runtime: &Handle, endpoint: Endpoint, request: AttachRequest) -> Self {
        // A TUI can deliver a burst of individual key events in a single turn.
        let (commands, requested) = mpsc::channel(256);
        let (events, received) = mpsc::channel(8);
        runtime.spawn(async move {
            if let Err(error) = attach_loop(&endpoint, request, &events, requested).await {
                let _ = events.send(ViewerEvent::Closed(error)).await;
            }
        });
        Self {
            commands,
            events: received,
        }
    }
}

#[derive(Deserialize)]
struct Attached {
    channel: u32,
    terminal: Terminal,
    #[serde(default)]
    automatic_input: bool,
    #[serde(default)]
    resize_notifications: bool,
}

impl AttachRequest {
    async fn connect(
        &self,
        endpoint: &Endpoint,
        mode: AttachMode,
    ) -> Result<(Connection, Attached, bool), String> {
        let mut connection = endpoint.connect().await?;
        let features = connection.negotiate().await?;
        if features.core_id != self.identity.core_id {
            return Err("Herdr Core changed. Select the terminal again.".into());
        }
        if mode == AttachMode::Resume {
            verify_terminal(&mut connection, &self.terminal, &self.identity).await?;
        }
        let observing = mode == AttachMode::Observe;
        if observing && !features.resize_notifications {
            return Err("Read-only viewing requires Core resize notifications".into());
        }
        let mut params = json!({
            "terminal": self.terminal,
            "cols": self.grid.cols,
            "rows": self.grid.rows,
            "history": self.history,
            "observe": observing,
        });
        if observing {
            params["resize_notifications"] = json!(true);
        } else {
            params["display"] = self.display.json();
            params["resumed"] = json!(mode == AttachMode::Resume);
        }
        let (attached, _) =
            request::<Attached>(&mut connection, 2, "terminal.attach", params).await?;
        if observing && !attached.resize_notifications {
            return Err("The connection cannot follow read-only grid changes".into());
        }
        if attached.terminal.address != self.terminal
            || attached.terminal.identity(&features.core_id) != self.identity
            || !attached.terminal.available()
        {
            return Err("Terminal changed. Select it again.".into());
        }
        let automatic = features.automatic_input && attached.automatic_input;
        Ok((connection, attached, automatic))
    }
}

async fn attach_loop(
    endpoint: &Endpoint,
    request: AttachRequest,
    events: &mpsc::Sender<ViewerEvent>,
    mut requested: mpsc::Receiver<ViewerCommand>,
) -> Result<(), String> {
    let mut mode = request.mode;
    let (mut connection, attached, use_automatic_input) = loop {
        let result = tokio::select! {
            result = request.connect(endpoint, mode) => result?,
            () = events.closed() => return Ok(()),
        };
        // A different active viewer kept its grid. Resume without taking it
        // back or decoding the other viewer's paint at our dimensions.
        if mode == AttachMode::Resume && result.1.terminal.grid() != request.grid {
            mode = AttachMode::Observe;
            continue;
        }
        break result;
    };
    let observing = mode == AttachMode::Observe;
    if events
        .send(ViewerEvent::Attached { observing })
        .await
        .is_err()
    {
        return Ok(());
    }
    let channel = attached.channel;
    let mut have_grid = !observing;
    'stream: loop {
        let frame = {
            let incoming = read_frame(&mut connection.reader);
            tokio::pin!(incoming);
            loop {
                let command = tokio::select! {
                    result = &mut incoming => break result,
                    () = events.closed() => None,
                    command = requested.recv() => command,
                };
                let Some(command) = command.filter(|_| !events.is_closed()) else {
                    break 'stream;
                };
                match command {
                    ViewerCommand::Consumed(bytes) => {
                        credit(&mut connection.writer, channel, bytes).await?
                    }
                    // Even automatic replies and focus would count as activity
                    // on a legacy path. Observer streams only return credit.
                    _ if observing => continue,
                    ViewerCommand::Focus(focused) => {
                        send(&mut connection.writer, channel, FOCUS, &[u8::from(focused)]).await?
                    }
                    ViewerCommand::Facts(display) => {
                        let facts = display.json().to_string();
                        send(&mut connection.writer, channel, FACTS, facts.as_bytes()).await?
                    }
                    ViewerCommand::Resize(size) => {
                        send(&mut connection.writer, channel, RESIZE, &size.encode()).await?
                    }
                    ViewerCommand::Input(bytes) => {
                        send(&mut connection.writer, channel, DATA, &bytes).await?
                    }
                    ViewerCommand::Automatic(bytes) => {
                        let kind = if use_automatic_input {
                            AUTOMATIC_INPUT
                        } else {
                            DATA
                        };
                        send(&mut connection.writer, channel, kind, &bytes).await?;
                    }
                }
            }
        };
        let frame = match frame {
            Ok(frame) => frame,
            Err(error) => {
                return Err(connection
                    .failure(format!("Terminal connection closed ({error})"))
                    .await);
            }
        };
        if frame.channel != channel {
            continue;
        }
        let event = match frame.kind {
            RESIZE if observing => {
                have_grid = true;
                ViewerEvent::Grid(Grid::decode(&frame.payload)?)
            }
            DATA if !have_grid => return Err("Observer paint arrived before its grid".into()),
            DATA => ViewerEvent::Output(frame.payload),
            CLOSE => {
                let _ = events
                    .send(ViewerEvent::Ended(close_reason(
                        &frame.payload,
                        "Terminal detached",
                    )))
                    .await;
                return Ok(());
            }
            _ => continue,
        };
        if events.send(event).await.is_err() {
            break;
        }
    }
    let _ = send(&mut connection.writer, channel, CLOSE, &[]).await;
    Ok(())
}

struct EarlyEvents {
    channel: u32,
    bytes: Vec<u8>,
}

async fn open<T: DeserializeOwned>(
    endpoint: &Endpoint,
    method: &str,
    params: Value,
) -> Result<(Connection, crate::wire::Features, T, Option<EarlyEvents>), String> {
    let mut connection = endpoint.connect().await?;
    let features = connection.negotiate().await?;
    let (response, early) = request(&mut connection, 1, method, params).await?;
    Ok((connection, features, response, early))
}

async fn request<T: DeserializeOwned>(
    connection: &mut Connection,
    id: u32,
    method: &str,
    params: Value,
) -> Result<(T, Option<EarlyEvents>), String> {
    send_rpc(&mut connection.writer, id, method, params).await?;
    let mut early = None;
    let first_reply = async {
        loop {
            let frame = read_frame(&mut connection.reader)
                .await
                .map_err(|error| error.to_string())?;
            if frame.channel == 0 && frame.kind == DATA {
                return reply(&frame.payload, id);
            }
            if method != "events.subscribe" || frame.channel == 0 || frame.kind != DATA {
                return Err("expected a Herdr RPC reply".into());
            }
            // The event subscription may start sending before its RPC reply.
            let pending = early.get_or_insert_with(|| EarlyEvents {
                channel: frame.channel,
                bytes: Vec::new(),
            });
            if frame.channel != pending.channel
                || pending.bytes.len() + frame.payload.len() > INITIAL_CREDIT
            {
                return Err("invalid event stream before the subscription reply".into());
            }
            pending.bytes.extend_from_slice(&frame.payload);
        }
    };
    let response = match timeout(RPC_TIMEOUT, first_reply).await {
        Ok(Ok(response)) => response,
        Ok(Err(error)) => return Err(connection.failure(format!("{method}: {error}")).await),
        Err(_) if method == "terminal.run" => {
            return Err(
                "The launch reply timed out. Check the terminal list before retrying.".into(),
            );
        }
        Err(_) => return Err(connection.failure(format!("{method} timed out")).await),
    };
    Ok((response, early))
}

async fn credit(
    writer: &mut (impl tokio::io::AsyncWrite + Unpin),
    channel: u32,
    count: u32,
) -> Result<(), String> {
    send(writer, channel, CREDIT, &count.to_le_bytes()).await
}

async fn send_rpc(
    writer: &mut (impl tokio::io::AsyncWrite + Unpin),
    id: u32,
    method: &str,
    params: Value,
) -> Result<(), String> {
    let bytes = json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params}).to_string();
    send(writer, 0, DATA, bytes.as_bytes()).await
}

async fn send(
    writer: &mut (impl tokio::io::AsyncWrite + Unpin),
    channel: u32,
    kind: u8,
    payload: &[u8],
) -> Result<(), String> {
    timeout(WRITE_TIMEOUT, write_frame(writer, channel, kind, payload))
        .await
        .map_err(|_| "Writing to Herdr timed out".to_owned())?
        .map_err(|error| format!("Writing to Herdr: {error}"))
}

fn reply<T: DeserializeOwned>(bytes: &[u8], id: u32) -> Result<T, String> {
    let mut response: Value = decode(bytes)?;
    if response["jsonrpc"] != "2.0" || response["id"] != id {
        return Err("Unexpected Herdr RPC reply".into());
    }
    if let Some(message) = response["error"]["message"].as_str() {
        return Err(message.to_owned());
    }
    decode_value(response["result"].take())
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|error| format!("Invalid Herdr JSON: {error}"))
}

fn decode_value<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| format!("Invalid Herdr response: {error}"))
}

fn close_reason(bytes: &[u8], fallback: &str) -> String {
    let reason = decode::<Value>(bytes).ok().and_then(|value| {
        value["reason"]
            .as_str()
            .map(|reason| format!("Terminal stream ended ({reason})"))
    });
    reason.unwrap_or_else(|| fallback.to_owned())
}

#[cfg(all(test, not(target_os = "ios")))]
mod live;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_shutdown_takes_precedence_over_a_racing_send() {
        let (commands, receive) = mpsc::channel(1);
        let (send, events) = mpsc::channel(1);
        let mut viewer = Attachment { commands, events };
        viewer.send(ViewerCommand::Input(vec![1])).unwrap();
        assert!(viewer.send(ViewerCommand::Input(vec![2])).is_err());
        drop(receive);
        send.try_send(ViewerEvent::Closed("connection reset".into()))
            .unwrap();
        viewer.send(ViewerCommand::Consumed(1)).unwrap();
        assert!(
            matches!(viewer.events.try_recv(), Ok(ViewerEvent::Closed(reason)) if reason == "connection reset")
        );
    }

    #[test]
    fn observer_grids_must_be_complete_and_nonempty() {
        let grid = Grid {
            cols: 315,
            rows: 23,
        };
        assert_eq!(Grid::decode(&grid.encode()).unwrap(), grid);
        for bytes in [
            &[2, 0, 0][..],
            &[0, 0, 1, 0],
            &[1, 0, 0, 0],
            &[1, 0, 1, 0, 1],
        ] {
            assert!(Grid::decode(bytes).is_err());
        }
    }

    #[test]
    fn title_events_advance_the_sequence_without_changing_the_row() {
        let mut l = Listing::default();
        for (seq, kind, data) in [
            (
                1,
                "created",
                json!({"address":"t1","state":"live","created_ms":80,"pid":63,
                       "cwd":"/work/herdrlet","title":"⠴ herdrlet"}),
            ),
            (
                2,
                "status",
                json!({"status":{"app":"codex","state":"idle"},"status_ms":107}),
            ),
            (3, "turn", json!({"turn":2})),
            (4, "title", json!({"title":"Build output"})),
            (
                5,
                "labels",
                json!({"labels":{"herdr.pinned":"1","herdr.seen":"1"}}),
            ),
        ] {
            let changed = l
                .apply(&notification(
                    "event",
                    json!({"type":kind,"seq":seq,"terminal":"t1","data":data}),
                ))
                .unwrap();
            assert_eq!(l.seq, seq);
            assert_eq!(changed, kind != "title");
        }
        let t = &l.terminals["t1"];
        assert_eq!((t.turn, t.seen(), t.status_ms), (2, Some(1), Some(107)));
        assert!(t.pinned());
        assert_eq!(t.label(), ">_ herdrlet");
        assert_eq!(t.notification_name(), "t1");
        assert_ne!(t.identity("a"), t.identity("b"));
        assert!(t.identity("a").known());
        assert_eq!(Label::Seen(2).change(t), Some(json!({"herdr.seen":"2"})));
        assert!(Label::Seen(1).change(t).is_none());
        assert_eq!(
            Label::Pinned(false).change(t),
            Some(json!({"herdr.pinned":""}))
        );
        assert!(
            l.apply(&notification(
                "event",
                json!({
                    "type":"labels","seq":6,"terminal":"t1","data":{"labels":{"herdr.seen":"3"}}
                })
            ))
            .unwrap()
        );
        assert!(!l.terminals["t1"].pinned());
        assert!(Label::Seen(2).change(&l.terminals["t1"]).is_none());
    }

    #[test]
    fn final_connection_error_survives_sender_drop() {
        let (status, listing) = watch::channel(Listing::default());
        let mut catalog = Catalog {
            listing,
            edits: mpsc::channel(1).0,
        };
        status.send_modify(|listing| listing.notice = Some("host key rejected".into()));
        drop(status);

        assert_eq!(
            catalog.updated().unwrap().notice.as_deref(),
            Some("host key rejected")
        );
        assert!(catalog.updated().is_none());
    }

    fn notification(method: &str, params: Value) -> Vec<u8> {
        let json = json!({"jsonrpc":"2.0", "method":method, "params":params});
        format!("{json}\n").into_bytes()
    }

    #[test]
    fn only_live_changes_start_a_new_alert() {
        let mut list = Listing::default();
        let snapshot = json!([{"address":"t1","state":"live","pid":123,"created_ms":45,
            "status":{"state":"blocked","kind":"permission"}}]);
        list.replace(1, decode_value(snapshot.clone()).unwrap());
        let mut event = |seq, kind, data: Value| {
            list.apply(&notification(
                "event",
                json!({
                    "seq":seq,"terminal":"t1","type":kind,"data":data
                }),
            ))
            .unwrap();
            list.terminals["t1"].status_event
        };
        let progress = json!({"status":{"state":"blocked","kind":"permission","progress":25}});
        assert_eq!(event(2, "status", progress.clone()), 0);
        assert_eq!(
            event(
                3,
                "status",
                json!({"status":{"state":"blocked","kind":"question"}})
            ),
            3
        );
        assert_eq!(event(4, "status", progress.clone()), 4);
        assert_eq!(event(5, "status", progress), 4);
        let working = json!({"status":{"state":"working"}});
        let done = json!({"status":{"state":"done"}});
        event(6, "status", working.clone());
        assert_eq!(event(7, "status", done.clone()), 7);
        assert_eq!(event(8, "turn", json!({"turn":1})), 7);
        assert_eq!(event(9, "labels", json!({"labels":{"herdr.seen":"1"}})), 0);
        assert_eq!(event(10, "labels", json!({"labels":{}})), 0);
        event(11, "status", working);
        assert_eq!(event(12, "status", done), 12);
        list.apply(&notification(
            "missed",
            json!({"seq":20,"terminals":snapshot}),
        ))
        .unwrap();
        assert_eq!(list.terminals["t1"].status_event, 0);
    }

    #[test]
    fn framed_events_can_split_and_coalesce_notification_lines() {
        let mut listing = Listing::default();
        let mut stream = EventLines::default();
        let created = notification(
            "event",
            json!({
                "type":"created", "seq":1, "terminal":"t1",
                "data":{"address":"t1", "name":"test", "state":"live", "pid":100}
            }),
        );
        let status = notification(
            "event",
            json!({
                "type":"status", "seq":2, "terminal":"t1", "data":{"status":{"state":"working"}}
            }),
        );
        let split = created.len() - 3;
        assert!(!stream.apply(&mut listing, &created[..split]).unwrap());
        assert!(listing.terminals.is_empty());
        let chunk = [&created[split..], &status].concat();
        assert!(stream.apply(&mut listing, &chunk).unwrap());
        assert_eq!(listing.seq, 2);
        assert_eq!(
            listing.terminals["t1"].status.as_ref().unwrap().state,
            "working"
        );
        assert!(stream.pending.is_empty());
    }

    #[test]
    fn foreground_job_and_directory_update_the_terminal_label() {
        let mut listing = Listing::default();
        let terminal = decode_value(json!({
            "address":"t1", "state":"live", "pid":100,
            "argv":["/bin/zsh"], "cwd":"/Users/example"
        }))
        .unwrap();
        listing.replace(1, vec![terminal]);
        let foreground = |seq, data| {
            notification(
                "event",
                json!({"type":"foreground", "seq":seq, "terminal":"t1", "data":data}),
            )
        };
        assert_eq!(listing.terminals["t1"].label(), "example");
        let shell = foreground(
            2,
            json!({"pid":100, "name":"zsh", "argv":["-zsh"], "cwd":"/work/herdrlet"}),
        );
        assert!(listing.apply(&shell).unwrap());
        assert_eq!(listing.terminals["t1"].label(), "herdrlet");
        let codex = foreground(
            3,
            json!({"pid":101, "name":"codex", "argv":["codex", "a prompt"], "cwd":"/work/herdrlet"}),
        );
        assert!(listing.apply(&codex).unwrap());
        assert_eq!(listing.terminals["t1"].label(), ">_ herdrlet");
        let same_label = foreground(
            4,
            json!({"pid":102, "name":"codex", "argv":["codex", "a different prompt"], "cwd":"/work/herdrlet"}),
        );
        assert!(!listing.apply(&same_label).unwrap());
        let node = foreground(5, json!({"name":"node", "cwd":"/work/herdrlet"}));
        assert!(listing.apply(&node).unwrap());
        assert_eq!(listing.terminals["t1"].label(), "herdrlet");
        let status = |seq, data| {
            notification(
                "event",
                json!({"type":"status", "seq":seq, "terminal":"t1", "data":{"status":data}}),
            )
        };
        assert!(
            listing
                .apply(&status(6, json!({"state":"working", "app":"pi"})))
                .unwrap()
        );
        assert_eq!(listing.terminals["t1"].label(), "π herdrlet");
        let shell = foreground(7, json!({"name":"zsh", "cwd":"/work/herdrlet"}));
        assert!(listing.apply(&shell).unwrap());
        assert_eq!(listing.terminals["t1"].label(), "herdrlet");
        assert!(listing.apply(&status(8, Value::Null)).unwrap());
        assert!(listing.apply(&foreground(9, Value::Null)).unwrap());
        assert_eq!(listing.terminals["t1"].label(), "example");

        let terminal = listing.terminals.get_mut("t1").unwrap();
        terminal.name = Some("build".into());
        assert_eq!(terminal.label(), "example");
        assert_eq!(terminal.notification_name(), "build");
    }

    #[test]
    fn launch_labels_use_only_the_program_and_directory() {
        for (program, cwd, expected) in [
            ("/usr/bin/pi-coding-agent", "/work/项目/", "π 项目"),
            ("codex", "/apps/herdrlet", ">_ herdrlet"),
            ("-zsh", "/", "/"),
            ("cargo", "/work/herdrlet", "herdrlet"),
            ("sh", "", "t9"),
        ] {
            let terminal: Terminal = decode_value(json!({
                "address":"t9", "state":"live", "cwd":cwd, "argv":[program, "private"],
                "title":"temporary title"
            }))
            .unwrap();
            assert_eq!(terminal.label(), expected);
        }
    }

    #[test]
    fn missed_snapshot_replaces_catalog_and_rejects_stale_events() {
        let mut listing = Listing::default();
        listing.replace(
            1,
            vec![decode_value(json!({"address":"old", "state":"live", "pid":101})).unwrap()],
        );
        let snapshot = notification(
            "missed",
            json!({
                "seq":4, "terminals":[
                    {"address":"t1", "state":"live", "pid":100},
                    {"address":"peer/t1", "state":"live", "pid":200}
                ]
            }),
        );
        let removed = |seq| {
            notification(
                "event",
                json!({
                    "type":"removed", "seq":seq, "terminal":"t1", "data":{}
                }),
            )
        };
        assert!(listing.apply(&snapshot).unwrap());
        assert!(!listing.terminals.contains_key("old"));
        assert!(!listing.terminals.contains_key("peer/t1"));
        assert!(!listing.apply(&removed(3)).unwrap());
        assert!(listing.terminals.contains_key("t1"));
        let peer = notification(
            "event",
            json!({
                "type":"created", "seq":5, "terminal":"peer/t2",
                "data":{"address":"peer/t2", "state":"live", "pid":201}
            }),
        );
        assert!(!listing.apply(&peer).unwrap());
        assert_eq!(listing.seq, 5);
        assert!(listing.apply(&removed(6)).unwrap());
        assert!(listing.terminals.is_empty());
    }
}
