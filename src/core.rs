use std::{collections::BTreeMap, time::Duration};

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    runtime::Handle,
    sync::{mpsc, watch},
    time::timeout,
};

use crate::wire::{
    AUTOMATIC_INPUT, CLOSE, CREDIT, Connection, DATA, Endpoint, RESIZE, read_frame, write_frame,
};

const RPC_TIMEOUT: Duration = Duration::from_secs(15);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const INITIAL_CREDIT: usize = 256 * 1024;
const MAX_EVENT_LINE: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Terminal {
    pub address: String,
    pub name: Option<String>,
    #[serde(default)]
    pub title: String,
    pub status: Option<Status>,
    state: String,
    pid: Option<u32>,
}

impl Terminal {
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.address)
    }

    pub fn available(&self) -> bool {
        self.state == "live" && self.pid.is_some()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Status {
    pub state: String,
}

#[derive(Clone, Debug, Default)]
pub struct Listing {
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
    fn replace(&mut self, seq: u64, terminals: Vec<Terminal>) {
        self.seq = seq;
        self.terminals = terminals
            .into_iter()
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
        let Some(address) = params["terminal"].as_str() else {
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
            Some("lost" | "status" | "title") => {
                let Some(terminal) = self.terminals.get_mut(address) else {
                    return Ok(false);
                };
                match params["type"].as_str() {
                    Some("lost") => terminal.pid = None,
                    Some("status") => terminal.status = decode_value(data["status"].clone())?,
                    _ => terminal.title = data["title"].as_str().unwrap_or_default().to_owned(),
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

pub struct Launch {
    pub line: String,
    pub cwd: String,
}

pub struct Catalog {
    listing: watch::Receiver<Listing>,
    pub launch: mpsc::Sender<Launch>,
}

impl Catalog {
    pub fn updated(&mut self) -> Option<Listing> {
        let latest = self.listing.borrow_and_update();
        latest.has_changed().then(|| latest.clone())
    }

    pub fn start(runtime: &Handle, endpoint: Endpoint) -> Self {
        let (status, listing) = watch::channel(Listing::default());
        let (launch, requests) = mpsc::channel(1);
        runtime.spawn(async move {
            if let Err(error) = catalog_loop(&endpoint, &status, requests).await {
                status.send_modify(|list| {
                    list.connected = false;
                    list.notice = Some(error);
                });
            }
        });
        Self { listing, launch }
    }
}

async fn catalog_loop(
    endpoint: &Endpoint,
    status: &watch::Sender<Listing>,
    mut requests: mpsc::Receiver<Launch>,
) -> Result<(), String> {
    let result = tokio::select! {
        result = open(endpoint, "events.subscribe", json!({})) => result,
        () = status.closed() => return Ok(()),
    };
    let (mut connection, _, start, early): (_, _, Subscription, _) = result?;
    let mut listing = Listing {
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
        credit(&mut connection, start.channel, early.bytes.len()).await?;
    }
    status.send_replace(listing.clone());
    let mut launch_pending = false;
    let mut launched_at = tokio::time::Instant::now();

    loop {
        let frame = {
            let incoming = read_frame(&mut connection.reader);
            tokio::pin!(incoming);
            loop {
                tokio::select! {
                    result = &mut incoming => break result,
                    () = status.closed() => return Ok(()),
                    () = tokio::time::sleep_until(launched_at + RPC_TIMEOUT), if launch_pending => {
                        return Err("The launch reply timed out. Reconnect to check the terminal list before retrying.".into());
                    }
                    Some(launch) = requests.recv(), if !launch_pending => {
                        send_rpc(
                            &mut connection.writer, 2, "terminal.run",
                            json!({"line":launch.line, "cwd":launch.cwd, "no_parent":true}),
                        ).await?;
                        launch_pending = true;
                        launched_at = tokio::time::Instant::now();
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
        if frame.channel == 0 && frame.kind == DATA {
            let message: Value = decode(&frame.payload)?;
            if message["id"] == 2 && launch_pending {
                launch_pending = false;
                listing.notice = match reply::<Terminal>(&frame.payload, 2) {
                    Ok(terminal) => Some(format!("Started {}", terminal.label())),
                    Err(error) => Some(error),
                };
                status.send_replace(listing.clone());
            }
        } else if frame.channel == start.channel {
            match frame.kind {
                DATA => {
                    if lines.apply(&mut listing, &frame.payload)? {
                        status.send_replace(listing.clone());
                    }
                    // Bytes in a partial line are consumed into our bounded buffer too.
                    credit(&mut connection, start.channel, frame.payload.len()).await?;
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
    fn encode(self) -> [u8; 4] {
        let [c0, c1] = self.cols.to_le_bytes();
        let [r0, r1] = self.rows.to_le_bytes();
        [c0, c1, r0, r1]
    }

    fn decode(bytes: &[u8]) -> Result<Self, String> {
        let &[c0, c1, r0, r1] = bytes else {
            return Err("Malformed Herdr resize".into());
        };
        let grid = Self {
            cols: u16::from_le_bytes([c0, c1]),
            rows: u16::from_le_bytes([r0, r1]),
        };
        if grid.cols == 0 || grid.rows == 0 {
            return Err("Herdr returned an empty terminal grid".into());
        }
        Ok(grid)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Observe,
    Control,
}

pub enum ViewerCommand {
    Input(Vec<u8>),
    Automatic(Vec<u8>),
    Resize(Grid),
    Consumed(u32),
}

pub enum ViewerEvent {
    Attached,
    Grid(Grid),
    Output(Vec<u8>),
    Closed(String),
}

pub struct Attachment {
    pub commands: mpsc::Sender<ViewerCommand>,
    pub events: mpsc::Receiver<ViewerEvent>,
}

impl Attachment {
    pub fn start(
        runtime: &Handle,
        endpoint: Endpoint,
        terminal: String,
        grid: Grid,
        mode: Mode,
    ) -> Self {
        let (commands, requested) = mpsc::channel(32);
        let (events, received) = mpsc::channel(8);
        runtime.spawn(async move {
            if let Err(error) =
                attach_loop(&endpoint, &terminal, grid, mode, &events, requested).await
            {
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
    #[serde(default)]
    resize_notifications: bool,
    #[serde(default)]
    automatic_input: bool,
}

async fn attach_loop(
    endpoint: &Endpoint,
    terminal: &str,
    grid: Grid,
    mode: Mode,
    events: &mpsc::Sender<ViewerEvent>,
    mut requested: mpsc::Receiver<ViewerCommand>,
) -> Result<(), String> {
    let observe = mode == Mode::Observe;
    let params = json!({"terminal":terminal, "cols":grid.cols, "rows":grid.rows,
        "history":200, "observe":observe, "resize_notifications":observe});
    let result = tokio::select! {
        result = open(endpoint, "terminal.attach", params) => result,
        () = events.closed() => return Ok(()),
    };
    let (mut connection, features, attached, _): (_, _, Attached, _) = result?;
    if observe && !(features.resize_notifications && attached.resize_notifications) {
        return Err("This Herdr path does not support ordered observer resize notifications (hc 0.1.23 or later is required).".into());
    }
    let use_automatic_input = features.automatic_input && attached.automatic_input;
    if events.send(ViewerEvent::Attached).await.is_err() {
        return Ok(());
    }
    let channel = attached.channel;
    let mut has_grid = !observe;
    loop {
        let frame = {
            let incoming = read_frame(&mut connection.reader);
            tokio::pin!(incoming);
            loop {
                tokio::select! {
                    result = &mut incoming => break result,
                    () = events.closed() => {
                        let _ = send(&mut connection.writer, channel, CLOSE, &[]).await;
                        return Ok(());
                    }
                    command = requested.recv() => {
                        let Some(command) = command.filter(|_| !events.is_closed()) else {
                            let _ = send(&mut connection.writer, channel, CLOSE, &[]).await;
                            return Ok(());
                        };
                        match command {
                            ViewerCommand::Consumed(bytes) => send(&mut connection.writer, channel, CREDIT, &bytes.to_le_bytes()).await?,
                            ViewerCommand::Resize(size) if !observe => send(&mut connection.writer, channel, RESIZE, &size.encode()).await?,
                            ViewerCommand::Input(bytes) if !observe => send(&mut connection.writer, channel, DATA, &bytes).await?,
                            ViewerCommand::Automatic(bytes) if !observe => {
                                let kind = if use_automatic_input { AUTOMATIC_INPUT } else { DATA };
                                send(&mut connection.writer, channel, kind, &bytes).await?;
                            }
                            _ => {}
                        }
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
            RESIZE if observe => {
                has_grid = true;
                ViewerEvent::Grid(Grid::decode(&frame.payload)?)
            }
            DATA if has_grid => ViewerEvent::Output(frame.payload),
            DATA => return Err("Herdr sent observer output before the terminal grid".into()),
            CLOSE => return Err(close_reason(&frame.payload, "Terminal detached")),
            _ => continue,
        };
        if events.send(event).await.is_err() {
            let _ = send(&mut connection.writer, channel, CLOSE, &[]).await;
            return Ok(());
        }
    }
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
    send_rpc(&mut connection.writer, 1, method, params).await?;
    let mut early = None;
    let first_reply = async {
        loop {
            let frame = read_frame(&mut connection.reader)
                .await
                .map_err(|error| error.to_string())?;
            if frame.channel == 0 && frame.kind == DATA {
                return reply(&frame.payload, 1);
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
        Err(_) => return Err(connection.failure(format!("{method} timed out")).await),
    };
    Ok((connection, features, response, early))
}

async fn credit(connection: &mut Connection, channel: u32, count: usize) -> Result<(), String> {
    send(
        &mut connection.writer,
        channel,
        CREDIT,
        &(count as u32).to_le_bytes(),
    )
    .await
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_connection_error_survives_sender_drop() {
        let (status, listing) = watch::channel(Listing::default());
        let (launch, _) = mpsc::channel(1);
        let mut catalog = Catalog { listing, launch };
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
    fn missed_snapshot_replaces_catalog_and_rejects_stale_events() {
        let mut listing = Listing::default();
        let mut stream = EventLines::default();
        let snapshot = notification(
            "missed",
            json!({
                "seq":4, "terminals":[{"address":"t1", "state":"live", "pid":100}]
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
        assert!(stream.apply(&mut listing, &snapshot).unwrap());
        assert!(!stream.apply(&mut listing, &removed(3)).unwrap());
        assert!(listing.terminals.contains_key("t1"));
        assert!(stream.apply(&mut listing, &removed(5)).unwrap());
        assert!(listing.terminals.is_empty());
    }
}
