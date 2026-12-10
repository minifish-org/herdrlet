//! In-process SSH transport for the same Herdr Core wire protocol used on desktop.

use std::{
    collections::VecDeque,
    net::Ipv6Addr,
    sync::{Arc, Mutex},
    time::Duration,
};

use russh::{
    ChannelId, client,
    keys::{HashAlg, PrivateKey, PublicKeyOrCertificate},
};
#[cfg(any(target_os = "ios", test))]
use russh::{ChannelMsg, keys::PrivateKeyWithHashAlg};
#[cfg(any(target_os = "ios", test))]
use tokio::io::split;
use tokio::time::timeout;

use super::{CONNECT_TIMEOUT, MAX_DIAGNOSTICS, keychain};
#[cfg(any(target_os = "ios", test))]
use super::{Connection, SSH_CONNECT, SshDiagnostics};

static KEYCHAIN_WRITE: Mutex<()> = Mutex::new(());
const DEVICE_KEY: &str = "device-ed25519";

#[derive(Clone)]
pub(crate) struct PendingHostKey {
    account: String,
    pub(crate) fingerprint: String,
}

pub(crate) fn ssh_target_valid(host: &str) -> bool {
    Target::parse(host).is_ok()
}

pub(crate) fn public_key() -> Result<String, String> {
    device_key()?
        .public_key()
        .to_openssh()
        .map_err(|error| format!("Reading the public key: {error}"))
}

pub(crate) async fn probe_host(host: &str) -> Result<Option<PendingHostKey>, String> {
    let target = Target::parse(host)?;
    let account = target.keychain_account();
    let Some(fingerprint) = target.probe(trusted_fingerprint(&account)?).await? else {
        return Ok(None);
    };
    Ok(Some(PendingHostKey {
        account,
        fingerprint,
    }))
}

pub(crate) fn confirm_host_key(key: &PendingHostKey) -> Result<(), String> {
    let _guard = KEYCHAIN_WRITE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    match trusted_fingerprint(&key.account)? {
        Some(fingerprint) if fingerprint == key.fingerprint => Ok(()),
        Some(_) => Err("A different SSH host key is already trusted for this machine".into()),
        None => keychain::set(&key.account, key.fingerprint.as_bytes()),
    }
}

#[cfg(target_os = "ios")]
pub(super) async fn connect_ssh(host: &str) -> Result<Connection, String> {
    let target = Target::parse(host)?;
    let fingerprint = trusted_fingerprint(&target.keychain_account())?
        .ok_or("Confirm this machine's SSH host key first")?;
    target.connect(fingerprint, device_key()?).await
}

fn trusted_fingerprint(account: &str) -> Result<Option<String>, String> {
    keychain::get(account)?
        .map(|bytes| String::from_utf8(bytes).map_err(|_| "Invalid saved SSH host key".into()))
        .transpose()
}

fn device_key() -> Result<PrivateKey, String> {
    let _guard = KEYCHAIN_WRITE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if let Some(bytes) = keychain::get(DEVICE_KEY)? {
        return PrivateKey::from_bytes(&zeroize::Zeroizing::new(bytes))
            .map_err(|error| format!("Reading the device SSH key: {error}"));
    }
    let mut key = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
        .map_err(|error| format!("Creating the device SSH key: {error}"))?;
    key.set_comment("herdrlet");
    let bytes = key
        .to_bytes()
        .map_err(|error| format!("Encoding the device SSH key: {error}"))?;
    keychain::set(DEVICE_KEY, &bytes)?;
    Ok(key)
}

struct Target<'a> {
    #[cfg(any(target_os = "ios", test))]
    user: &'a str,
    hostname: &'a str,
    port: u16,
}

impl<'a> Target<'a> {
    fn parse(host: &'a str) -> Result<Self, String> {
        Self::parse_address(host)
            .ok_or_else(|| "Enter an SSH address like user@host or user@host:port".into())
    }

    fn parse_address(address: &'a str) -> Option<Self> {
        if address.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return None;
        }
        let (user, host) = address.split_once('@')?;
        if user.is_empty()
            || !user
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._$".contains(&c))
        {
            return None;
        }
        let (hostname, port) = if let Some(address) = host.strip_prefix('[') {
            let (name, suffix) = address.split_once(']')?;
            name.parse::<Ipv6Addr>().ok()?;
            let port = if suffix.is_empty() {
                22
            } else {
                suffix.strip_prefix(':')?.parse().ok()?
            };
            (name, port)
        } else {
            let (name, port) = match host.split_once(':') {
                Some((name, port)) => (name, port.parse().ok()?),
                None => (host, 22),
            };
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
            {
                return None;
            }
            (name, port)
        };
        (port != 0).then_some(Self {
            #[cfg(any(target_os = "ios", test))]
            user,
            hostname,
            port,
        })
    }

    fn keychain_account(&self) -> String {
        format!("host:{}:{}", self.hostname.to_ascii_lowercase(), self.port)
    }

    async fn probe(&self, fingerprint: Option<String>) -> Result<Option<String>, String> {
        let result = timeout(CONNECT_TIMEOUT, self.handshake(fingerprint, Arc::default()))
            .await
            .map_err(|_| "Timed out connecting over SSH".to_string())?;
        match result {
            Ok(_) => Ok(None),
            Err(HandshakeError::UnknownHost(key)) => Ok(Some(key)),
            Err(error) => Err(error.message()),
        }
    }

    #[cfg(any(target_os = "ios", test))]
    async fn connect(&self, fingerprint: String, key: PrivateKey) -> Result<Connection, String> {
        timeout(CONNECT_TIMEOUT, self.connect_inner(fingerprint, key))
            .await
            .map_err(|_| "Timed out connecting over SSH".to_string())?
    }

    #[cfg(any(target_os = "ios", test))]
    async fn connect_inner(
        &self,
        fingerprint: String,
        key: PrivateKey,
    ) -> Result<Connection, String> {
        let errors = Arc::new(Mutex::new(VecDeque::new()));
        let mut session = self
            .handshake(Some(fingerprint), Arc::clone(&errors))
            .await
            .map_err(HandshakeError::message)?;
        let auth = session
            .authenticate_publickey(self.user, PrivateKeyWithHashAlg::new(Arc::new(key), None))
            .await
            .map_err(|error| format!("SSH authentication failed: {error}"))?;
        if !auth.success() {
            return Err(
                "SSH authentication failed. Add this device's public key on the machine.".into(),
            );
        }
        let mut channel = session
            .channel_open_session()
            .await
            .map_err(|error| format!("Opening SSH session: {error}"))?;
        // The SSH session carries the Core protocol, which uses binary stdout.
        channel
            .exec(true, SSH_CONNECT)
            .await
            .map_err(|error| format!("Starting Herdr Core connection: {error}"))?;
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => break,
                Some(ChannelMsg::WindowAdjusted { .. }) => continue,
                _ => return Err("The SSH server refused to run Herdr Core".into()),
            }
        }
        let (reader, writer) = split(channel.into_stream());
        Ok(Connection::new(
            reader,
            writer,
            Some(SshDiagnostics {
                _transport: Box::new(session),
                drain: None,
                errors,
            }),
        ))
    }

    async fn handshake(
        &self,
        fingerprint: Option<String>,
        errors: Arc<Mutex<VecDeque<u8>>>,
    ) -> Result<client::Handle<VerifyHost>, HandshakeError> {
        let config = Arc::new(client::Config {
            keepalive_interval: Some(Duration::from_secs(15)),
            keepalive_max: 4,
            nodelay: true,
            ..Default::default()
        });
        let handler = VerifyHost {
            fingerprint,
            errors,
        };
        client::connect(config, (self.hostname, self.port), handler).await
    }
}

struct VerifyHost {
    fingerprint: Option<String>,
    errors: Arc<Mutex<VecDeque<u8>>>,
}

#[derive(Debug)]
enum HandshakeError {
    UnknownHost(String),
    ChangedKey { expected: String, received: String },
    Transport(russh::Error),
}

impl From<russh::Error> for HandshakeError {
    fn from(error: russh::Error) -> Self {
        Self::Transport(error)
    }
}

impl HandshakeError {
    fn message(self) -> String {
        match self {
            Self::UnknownHost(_) => "Confirm this machine's SSH host key first".into(),
            Self::ChangedKey { expected, received } => {
                format!("SSH host key changed. Expected {expected}, received {received}")
            }
            Self::Transport(error) => format!("Connecting over SSH: {error}"),
        }
    }
}

impl client::Handler for VerifyHost {
    type Error = HandshakeError;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let received = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        match &self.fingerprint {
            Some(expected) if *expected == received => Ok(true),
            Some(expected) => Err(HandshakeError::ChangedKey {
                expected: expected.clone(),
                received,
            }),
            None => Err(HandshakeError::UnknownHost(received)),
        }
    }

    async fn extended_data(
        &mut self,
        _channel: ChannelId,
        stream: u32,
        data: &[u8],
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if stream == 1 {
            let mut errors = self
                .errors
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let data = &data[data.len().saturating_sub(MAX_DIAGNOSTICS)..];
            let overflow = (errors.len() + data.len()).saturating_sub(MAX_DIAGNOSTICS);
            errors.drain(..overflow);
            errors.extend(data);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::wire::{CREDIT, DATA, read_frame, write_frame};

    #[test]
    fn parses_ssh_destinations() {
        let target = Target::parse("alice@work").unwrap();
        assert_eq!(
            (target.user, target.hostname, target.port),
            ("alice", "work", 22)
        );
        let target = Target::parse("alice@[::1]:2200").unwrap();
        assert_eq!(
            (target.user, target.hostname, target.port),
            ("alice", "::1", 2200)
        );
        for invalid in [
            "work",
            "alice@",
            "alice@@host",
            "alice@host:0",
            "alice@host:65536",
            "alice@[host]",
            "alice@::1",
            "user name@host",
            "alice@host\n",
        ] {
            assert!(Target::parse(invalid).is_err(), "{invalid:?}");
        }
    }

    #[tokio::test]
    #[ignore = "requires a disposable OpenSSH server with Herdr Core on its PATH"]
    async fn connects_to_real_herdr_core() {
        let address = std::env::var("HERDRLET_TEST_SSH_ADDRESS").unwrap();
        let fingerprint = std::env::var("HERDRLET_TEST_SSH_FINGERPRINT").unwrap();
        let keyfile = std::env::var_os("HERDRLET_TEST_SSH_KEY").unwrap();
        let key = PrivateKey::read_openssh_file(&keyfile).unwrap();
        let target = Target::parse(&address).unwrap();
        assert_eq!(target.probe(None).await.unwrap(), Some(fingerprint.clone()));
        assert_eq!(target.probe(Some(fingerprint.clone())).await.unwrap(), None);
        assert!(matches!(
            target
                .handshake(Some("SHA256:untrusted".into()), Arc::default())
                .await,
            Err(HandshakeError::ChangedKey { .. })
        ));
        let rejected =
            PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
        assert!(matches!(
            target.connect(fingerprint.clone(), rejected).await,
            Err(error) if error.contains("SSH authentication failed")
        ));

        let mut connection = target
            .connect(fingerprint.clone(), key.clone())
            .await
            .unwrap();
        connection.negotiate().await.unwrap();
        let before = rpc(
            &mut connection,
            "terminal.get",
            json!({"terminal": "mobile-fixture"}),
        )
        .await;
        let terminal = before["address"].as_str().unwrap();
        let pid = before["pid"].as_u64().unwrap();
        let prefix = format!("HERDRLET_MOBILE_{}", std::process::id());
        let command = |stage| format!("printf '%s_%s\\n' {prefix} {stage}\r");
        let before_marker = format!("{prefix}_BEFORE");
        let after_marker = format!("{prefix}_AFTER");
        let channel = attach(&mut connection, terminal).await;
        write_frame(
            &mut connection.writer,
            channel,
            DATA,
            command("BEFORE").as_bytes(),
        )
        .await
        .unwrap();
        expect_output(&mut connection, channel, before_marker.as_bytes()).await;
        // The fixture writes this marker to SSH stderr before starting hc connect.
        let diagnostics = connection.failure("SSH diagnostic check").await;
        assert!(
            diagnostics.contains("HERDRLET_MOBILE_SSH_STDERR"),
            "{diagnostics}"
        );
        drop(connection);

        let mut connection = target.connect(fingerprint, key).await.unwrap();
        connection.negotiate().await.unwrap();
        let after = rpc(
            &mut connection,
            "terminal.get",
            json!({"terminal": terminal}),
        )
        .await;
        assert_eq!(after["pid"].as_u64(), Some(pid));
        assert_eq!(after["address"], terminal);
        let channel = attach(&mut connection, terminal).await;
        expect_output(&mut connection, channel, before_marker.as_bytes()).await;
        write_frame(
            &mut connection.writer,
            channel,
            DATA,
            command("AFTER").as_bytes(),
        )
        .await
        .unwrap();
        expect_output(&mut connection, channel, after_marker.as_bytes()).await;
        println!("Core terminal {terminal}, PID {pid}, preserved across mobile SSH reconnect");
    }

    async fn rpc(connection: &mut Connection, method: &str, params: Value) -> Value {
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        write_frame(
            &mut connection.writer,
            0,
            DATA,
            request.to_string().as_bytes(),
        )
        .await
        .unwrap();
        let frame = timeout(Duration::from_secs(5), read_frame(&mut connection.reader))
            .await
            .unwrap()
            .unwrap();
        assert_eq!((frame.channel, frame.kind), (0, DATA));
        let response: Value = serde_json::from_slice(&frame.payload).unwrap();
        assert_eq!(response["id"], 1);
        assert!(response.get("error").is_none(), "{response}");
        response["result"].clone()
    }

    async fn attach(connection: &mut Connection, terminal: &str) -> u32 {
        let params = json!({"terminal": terminal, "cols": 80, "rows": 24, "history": 10});
        let attached = rpc(connection, "terminal.attach", params).await;
        u32::try_from(attached["channel"].as_u64().unwrap()).unwrap()
    }

    async fn expect_output(connection: &mut Connection, channel: u32, marker: &[u8]) {
        timeout(Duration::from_secs(5), async {
            let mut output = Vec::new();
            loop {
                let frame = read_frame(&mut connection.reader).await.unwrap();
                assert_eq!((frame.channel, frame.kind), (channel, DATA));
                output.extend_from_slice(&frame.payload);
                let count = u32::try_from(frame.payload.len()).unwrap();
                write_frame(
                    &mut connection.writer,
                    channel,
                    CREDIT,
                    &count.to_le_bytes(),
                )
                .await
                .unwrap();
                if output.windows(marker.len()).any(|bytes| bytes == marker) {
                    break;
                }
                output.drain(..output.len().saturating_sub(marker.len() - 1));
            }
        })
        .await
        .unwrap_or_else(|_| panic!("No terminal output for {}", String::from_utf8_lossy(marker)));
    }
}
