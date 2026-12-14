//! Herdr Core generation 1 transport and framing.

use std::{
    collections::VecDeque,
    env,
    fmt::Display,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::{Value, json};
#[cfg(not(target_os = "ios"))]
use std::{fs, os::unix::fs::PermissionsExt, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    task::JoinHandle,
    time::timeout,
};
#[cfg(not(target_os = "ios"))]
use tokio::{
    net::UnixStream,
    process::{Child, ChildStderr, Command},
};

#[cfg(all(feature = "mobile", target_vendor = "apple"))]
mod keychain;
#[cfg(all(feature = "mobile", target_vendor = "apple"))]
pub(crate) mod mobile;
#[cfg(target_os = "ios")]
use mobile::connect_ssh;

const HEADER_LEN: usize = 9;
const MAX_FRAME: usize = 16 * 1024 * 1024;
const MAX_HELLO: u64 = 64 * 1024;
const MAX_DIAGNOSTICS: usize = 8 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
#[cfg(not(target_os = "ios"))]
const VERSION_TIMEOUT: Duration = Duration::from_secs(3);

// Match Herdr's Unix executable lookup. Also accept its `hc` alias when only that is installed.
const SSH_CONNECT: &str = r#"sh -c '
p=$(command -v herdr-core) || p=$HOME/.local/bin/herdr-core
if [ -x "$p" ]; then exec "$p" connect; fi
for p in "$(command -v hc)" "$HOME/.local/bin/hc"; do
    [ -x "$p" ] || continue
    case "$("$p" --version 2>/dev/null)" in
        "hc "*) exec "$p" connect ;;
    esac
done
printf "%s\n" "Herdr Core was not found on PATH or in ~/.local/bin" >&2
exit 127
'"#;

pub const DATA: u8 = 0;
pub const CREDIT: u8 = 1;
pub const CLOSE: u8 = 2;
pub const RESIZE: u8 = 3;
pub const FOCUS: u8 = 4;
pub const FACTS: u8 = 5;
pub const AUTOMATIC_INPUT: u8 = 6;

#[derive(Clone, PartialEq, Eq)]
pub enum Endpoint {
    Local(PathBuf),
    Ssh(String),
}

impl Endpoint {
    pub fn local_default() -> io::Result<Self> {
        if let Some(socket) = env_path("HC_SOCKET") {
            return Ok(Self::Local(socket));
        }
        let session = env::var("HC_SESSION").unwrap_or_default();
        let session = session.trim();
        let session = if session.is_empty() {
            "default"
        } else {
            session
        };
        if matches!(session, "." | "..")
            || session
                .chars()
                .any(|c| c.is_control() || r#"/\:*?"<>|"#.contains(c))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid HC_SESSION",
            ));
        }
        let file = format!("{session}.sock");
        if let Some(runtime) = env_path("XDG_RUNTIME_DIR").or_else(login_runtime_dir) {
            return Ok(Self::Local(runtime.join("herdr-core").join(file)));
        }
        let state = env_path("XDG_STATE_HOME")
            .or_else(|| env::home_dir().map(|dir| dir.join(".local/state")))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "could not find a home directory")
            })?;
        Ok(Self::Local(
            state.join("herdr-core").join(session).join(file),
        ))
    }

    pub async fn connect(&self) -> Result<Connection, String> {
        match self {
            #[cfg(not(target_os = "ios"))]
            Self::Local(path) => {
                let stream = timeout(CONNECT_TIMEOUT, UnixStream::connect(path))
                    .await
                    .map_err(|_| format!("Timed out connecting to {}", path.display()))?
                    .map_err(|error| format!("Connecting to {}: {error}", path.display()))?;
                let (reader, writer) = stream.into_split();
                Ok(Connection::new(reader, writer, None))
            }
            #[cfg(target_os = "ios")]
            Self::Local(_) => Err("Connect to a machine over SSH".into()),
            Self::Ssh(host) => connect_ssh(host).await,
        }
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn login_runtime_dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        // getuid has no arguments or preconditions. Match Core's Linux login fallback.
        let uid = unsafe { libc::getuid() };
        let path = PathBuf::from(format!("/run/user/{uid}"));
        path.is_dir().then_some(path)
    }
    #[cfg(not(target_os = "linux"))]
    None
}

#[cfg(not(target_os = "ios"))]
pub async fn local_core_executable() -> Result<PathBuf, String> {
    let path = env::var_os("PATH").unwrap_or_default();
    let home_bin = env::home_dir().map(|home| home.join(".local/bin"));
    for directory in env::split_paths(&path)
        .chain(home_bin)
        .filter(|path| path.is_absolute())
    {
        for name in ["herdr-core", "hc"] {
            let executable = directory.join(name);
            if fs::metadata(&executable)
                .is_ok_and(|info| info.is_file() && info.permissions().mode() & 0o111 != 0)
                && is_herdr_core(&executable).await
            {
                return Ok(executable);
            }
        }
    }
    Err("Herdr Core was not found on PATH or in ~/.local/bin".into())
}

#[cfg(not(target_os = "ios"))]
async fn is_herdr_core(executable: &Path) -> bool {
    let Ok(mut child) = Command::new(executable)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    else {
        return false;
    };
    let Some(stdout) = child.stdout.take() else {
        return false;
    };
    let checked = async { tokio::try_join!(child.wait(), bounded_output(stdout)) };
    matches!(
        timeout(VERSION_TIMEOUT, checked).await,
        Ok(Ok((status, output))) if status.success() && output.starts_with(b"hc ")
    )
}

#[cfg(not(target_os = "ios"))]
pub async fn start_local_core(executable: &Path, socket: &Path) -> Result<(), String> {
    let socket = std::path::absolute(socket).map_err(|error| error.to_string())?;
    let mut child = Command::new(executable)
        .args(["server", "start"])
        .env("HC_SOCKET", socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("Starting Herdr Core: {error}"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Herdr Core stderr is unavailable")?;
    let started = async { tokio::try_join!(child.wait(), bounded_output(stderr)) };
    let (status, diagnostics) = timeout(CONNECT_TIMEOUT, started)
        .await
        .map_err(|_| "Timed out waiting for Herdr Core. Reconnect to check whether it started.")?
        .map_err(|error| format!("Starting Herdr Core: {error}"))?;
    if status.success() {
        return Ok(());
    }
    let diagnostics = String::from_utf8_lossy(&diagnostics);
    let diagnostics = diagnostics.trim();
    if diagnostics.is_empty() {
        Err(format!("Herdr Core start failed ({status})"))
    } else {
        Err(format!("Herdr Core start failed: {diagnostics}"))
    }
}

#[cfg(target_os = "ios")]
pub async fn local_core_executable() -> Result<PathBuf, String> {
    Err("Connect to a machine over SSH".into())
}

#[cfg(target_os = "ios")]
pub async fn start_local_core(_: &Path, _: &Path) -> Result<(), String> {
    Err("Connect to a machine over SSH".into())
}

#[cfg(not(target_os = "ios"))]
async fn bounded_output(mut reader: impl AsyncRead + Unpin) -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    (&mut reader)
        .take(MAX_DIAGNOSTICS as u64)
        .read_to_end(&mut output)
        .await?;
    tokio::io::copy(&mut reader, &mut tokio::io::sink()).await?;
    Ok(output)
}

#[cfg(not(target_os = "ios"))]
async fn connect_ssh(host: &str) -> Result<Connection, String> {
    if host.is_empty()
        || host.starts_with('-')
        || host.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Expected an OpenSSH host alias or user@host".into());
    }
    let mut child = Command::new("ssh")
        .args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=4",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "ForwardAgent=no",
            "--",
            host,
            SSH_CONNECT,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("Starting SSH for {host}: {error}"))?;
    let reader = child.stdout.take().ok_or("SSH stdout is unavailable")?;
    let writer = child.stdin.take().ok_or("SSH stdin is unavailable")?;
    let stderr = child.stderr.take().ok_or("SSH stderr is unavailable")?;
    Ok(Connection::new(
        reader,
        writer,
        Some(SshDiagnostics::new(child, stderr)),
    ))
}

type Reader = BufReader<Box<dyn AsyncRead + Unpin + Send>>;
type Writer = Box<dyn AsyncWrite + Unpin + Send>;

pub struct Connection {
    pub reader: Reader,
    pub writer: Writer,
    ssh: Option<SshDiagnostics>,
}

impl Connection {
    fn new(
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
        ssh: Option<SshDiagnostics>,
    ) -> Self {
        Self {
            reader: BufReader::new(Box::new(reader)),
            writer: Box::new(writer),
            ssh,
        }
    }

    pub async fn negotiate(&mut self) -> Result<Features, String> {
        let error = match timeout(CONNECT_TIMEOUT, self.hello()).await {
            Ok(Ok(features)) => return Ok(features),
            Ok(Err(error)) => format!("Herdr Core handshake: {error}"),
            Err(_) => "Herdr Core handshake timed out".into(),
        };
        Err(self.failure(error).await)
    }

    async fn hello(&mut self) -> Result<Features, String> {
        let request = json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "hello",
            "params": {
                "generation": 1,
                "framed": true,
                "features": ["automatic_input", "resize_notifications"],
            },
        });
        self.writer
            .write_all(format!("{request}\n").as_bytes())
            .await
            .map_err(|error| error.to_string())?;
        self.writer
            .flush()
            .await
            .map_err(|error| error.to_string())?;
        let mut line = Vec::new();
        (&mut self.reader)
            .take(MAX_HELLO)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|error| error.to_string())?;
        if !line.ends_with(b"\n") {
            return Err("no complete hello reply".into());
        }
        let reply: Value = serde_json::from_slice(&line).map_err(|error| error.to_string())?;
        if reply["jsonrpc"] != "2.0" || reply["id"] != 0 {
            return Err("invalid hello reply".into());
        }
        if let Some(message) = reply["error"]["message"].as_str() {
            return Err(message.into());
        }
        let result = &reply["result"];
        if result["generation"] != 1 || result["framed"] != true {
            return Err("server does not support framed protocol generation 1".into());
        }
        let supports = |name: &str| {
            result["features"]
                .as_array()
                .is_some_and(|features| features.iter().any(|value| value == name))
        };
        Ok(Features {
            core_id: result["core"]["id"].as_str().unwrap_or_default().into(),
            logout_stops_programs: result["keeps_running_after_logout"].as_bool() == Some(false),
            automatic_input: supports("automatic_input"),
            resize_notifications: supports("resize_notifications"),
        })
    }

    pub async fn failure(&mut self, context: impl Display) -> String {
        let Some(ssh) = self.ssh.as_mut() else {
            return context.to_string();
        };
        // stdout may close before the stderr drain has read the reason.
        if let Some(drain) = ssh.drain.as_mut()
            && timeout(Duration::from_millis(250), drain).await.is_ok()
        {
            ssh.drain = None;
        }
        let mut errors = ssh.errors.lock().unwrap_or_else(|error| error.into_inner());
        let message = String::from_utf8_lossy(errors.make_contiguous());
        let message = message.trim();
        // Keep the last SSH diagnostic visible in the sidebar's compact summary.
        match message.rsplit_once('\n') {
            Some((details, summary)) => format!("{summary}\n{context}\n{details}"),
            None if !message.is_empty() => format!("{message}\n{context}"),
            None => context.to_string(),
        }
    }
}

struct SshDiagnostics {
    _transport: Box<dyn Send>,
    drain: Option<JoinHandle<()>>,
    errors: Arc<Mutex<VecDeque<u8>>>,
}

impl SshDiagnostics {
    #[cfg(not(target_os = "ios"))]
    fn new(child: Child, mut stderr: ChildStderr) -> Self {
        let errors = Arc::new(Mutex::new(VecDeque::<u8>::new()));
        let tail = Arc::clone(&errors);
        let drain = tokio::spawn(async move {
            let mut buf = [0; 1024];
            while let Ok(count @ 1..) = stderr.read(&mut buf).await {
                let mut tail = tail.lock().unwrap_or_else(|error| error.into_inner());
                let overflow = (tail.len() + count).saturating_sub(MAX_DIAGNOSTICS);
                tail.drain(..overflow);
                tail.extend(&buf[..count]);
            }
        });
        Self {
            _transport: Box::new(child),
            drain: Some(drain),
            errors,
        }
    }
}

impl Drop for SshDiagnostics {
    fn drop(&mut self) {
        if let Some(drain) = &self.drain {
            drain.abort();
        }
    }
}

pub struct Features {
    pub core_id: String,
    pub logout_stops_programs: bool,
    pub resize_notifications: bool,
    pub automatic_input: bool,
}

#[derive(Debug)]
pub struct Frame {
    pub channel: u32,
    pub kind: u8,
    pub payload: Vec<u8>,
}

pub async fn read_frame(reader: &mut (impl AsyncRead + Unpin)) -> io::Result<Frame> {
    let mut header = [0; HEADER_LEN];
    reader.read_exact(&mut header).await?;
    let channel = u32::from_le_bytes(header[..4].try_into().unwrap());
    let kind = header[4];
    let len = u32::from_le_bytes(header[5..].try_into().unwrap()) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Herdr Core frame exceeds 16 MiB",
        ));
    }
    let mut payload = vec![0; len];
    reader.read_exact(&mut payload).await?;
    Ok(Frame {
        channel,
        kind,
        payload,
    })
}

pub async fn write_frame(
    writer: &mut (impl AsyncWrite + Unpin),
    channel: u32,
    kind: u8,
    payload: &[u8],
) -> io::Result<()> {
    if payload.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Herdr Core frame exceeds 16 MiB",
        ));
    }
    let mut header = [0; HEADER_LEN];
    header[..4].copy_from_slice(&channel.to_le_bytes());
    header[4] = kind;
    header[5..].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    writer.write_all(&header).await?;
    writer.write_all(payload).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_explicit_false_warns_about_logout() {
        for linger in [
            Some(json!(false)),
            Some(json!(true)),
            Some(Value::Null),
            None,
        ] {
            let mut result = json!({
                "generation":1, "framed":true, "core":{"id":"fixture"},
                "features":["automatic_input", "resize_notifications"]
            });
            if let Some(value) = &linger {
                result["keeps_running_after_logout"] = value.clone();
            }
            let reply = json!({"jsonrpc":"2.0","id":0,"result":result});
            let (mut host, peer) = tokio::io::duplex(4096);
            let (reader, writer) = tokio::io::split(peer);
            host.write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
            let hello = Connection::new(reader, writer, None)
                .negotiate()
                .await
                .unwrap();
            assert_eq!(hello.core_id, "fixture");
            assert!(hello.automatic_input && hello.resize_notifications);
            assert_eq!(hello.logout_stops_programs, linger == Some(json!(false)));
        }
    }

    #[tokio::test]
    async fn frame_can_span_reads_smaller_than_its_header() {
        let (mut writer, mut reader) = tokio::io::duplex(3);
        let (sent, received) = tokio::join!(
            write_frame(&mut writer, 17, DATA, b"\x1b[32m\xe4\xb8\xad"),
            read_frame(&mut reader),
        );
        sent.unwrap();
        let frame = received.unwrap();
        assert_eq!(frame.channel, 17);
        assert_eq!(frame.kind, DATA);
        assert_eq!(frame.payload, b"\x1b[32m\xe4\xb8\xad");
    }

    #[tokio::test]
    async fn rejects_oversize_before_reading_and_fails_on_truncation() {
        let oversize = [0, 0, 0, 0, 0, 1, 0, 0, 1];
        let error = read_frame(&mut oversize.as_slice()).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let truncated = [0, 0, 0, 0, 0, 2, 0, 0, 0, 7];
        let error = read_frame(&mut truncated.as_slice()).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }
}
