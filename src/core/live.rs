//! Opt-in interoperability test. All hc processes see a new private socket,
//! state directory and HOME. Never use the login session's default Core.
use super::*;
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf, process::Command};

struct Sandbox(PathBuf);

impl Sandbox {
    fn start() -> Self {
        let dir = PathBuf::from(format!("/tmp/herdrlet-live-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let host = Self(dir);
        let start = host.hc().args(["server", "start"]).output().unwrap();
        assert!(
            start.status.success(),
            "{}",
            String::from_utf8_lossy(&start.stderr)
        );
        host
    }

    fn hc(&self) -> Command {
        let mut hc = Command::new("hc");
        hc.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.0)
            .env("HC_SESSION", "herdrlet-live")
            .env("HC_SOCKET", self.0.join("hc.sock"))
            .env("XDG_CONFIG_HOME", &self.0)
            .env("XDG_STATE_HOME", &self.0)
            .env("XDG_RUNTIME_DIR", &self.0);
        hc
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if self
            .hc()
            .args(["server", "stop"])
            .output()
            .is_ok_and(|out| out.status.success())
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

async fn next(a: &mut Attachment) -> ViewerEvent {
    match timeout(Duration::from_secs(5), a.events.recv())
        .await
        .unwrap()
        .unwrap()
    {
        ViewerEvent::Closed(e) | ViewerEvent::Ended(e) => panic!("{e}"),
        event => event,
    }
}

async fn first_paint(a: &mut Attachment, expected: Grid) {
    assert!(matches!(next(a).await, ViewerEvent::Attached(size) if size == expected));
    assert!(matches!(next(a).await, ViewerEvent::Output(_)));
}

async fn expect_output(a: &mut Attachment, marker: &[u8]) {
    let mut output = Vec::new();
    timeout(Duration::from_secs(5), async {
        while !output.windows(marker.len()).any(|w| w == marker) {
            let ViewerEvent::Output(bytes) = next(a).await else {
                panic!("expected output on the same stream");
            };
            a.send(ViewerCommand::Consumed(bytes.len() as u32)).unwrap();
            output.extend_from_slice(&bytes);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires the hc executable, starts its own disposable Core"]
async fn interactive_resume_resize_and_shared_labels() {
    let host = Sandbox::start();
    let endpoint = Endpoint::Local(host.0.join("hc.sock"));
    let (_, features, t, _) = open::<Terminal>(
        &endpoint,
        "terminal.run",
        json!({
            "argv":["/bin/cat"],"cwd":host.0,"no_parent":true,"labels":{"fixture":"kept"}
        }),
    )
    .await
    .unwrap();
    let identity = t.identity(&features.core_id);
    assert!(identity.known());
    let large = Grid {
        cols: 111,
        rows: 38,
    };
    let small = Grid { cols: 42, rows: 20 };
    let display = Display {
        fg: 0x1b2331,
        bg: 0xf8f9fb,
        cell: Some([16, 36]),
    };
    // The preferred directory is data, even with shell metacharacters.
    let preferred = host.0.join("it's 中文 $(false)");
    fs::create_dir(&preferred).unwrap();
    let mut lookup = endpoint.connect().await.unwrap();
    lookup.negotiate().await.unwrap();
    let (chosen, _) = host_defaults(&mut lookup, preferred.to_str())
        .await
        .unwrap();
    assert_eq!(Path::new(&chosen), preferred);
    fs::remove_dir(&preferred).unwrap();
    let (fallback, _) = host_defaults(&mut lookup, preferred.to_str())
        .await
        .unwrap();
    assert_eq!(Path::new(&fallback), host.0);
    let mut stale = identity.clone();
    stale.created_ms += 1;
    assert!(
        Uploader::connect(&endpoint, t.address.clone(), stale.clone())
            .await
            .is_err()
    );

    // No other viewer is attached. A stale resume would resize this PTY
    // before an identity check on the attach response could reject it.
    let invalid = AttachRequest {
        identity: stale,
        terminal: t.address.clone(),
        grid: small,
        resumed: true,
        display,
        history: 0,
    };
    assert!(invalid.connect(&endpoint).await.is_err());
    let (unchanged, _) = request::<Terminal>(
        &mut lookup,
        2,
        "terminal.get",
        json!({"terminal": t.address}),
    )
    .await
    .unwrap();
    assert_ne!(t.grid(), small);
    assert_eq!(unchanged.grid(), t.grid());

    let attach = |grid, resumed| {
        Attachment::start(
            &Handle::current(),
            endpoint.clone(),
            AttachRequest {
                identity: identity.clone(),
                terminal: t.address.clone(),
                grid,
                resumed,
                display,
                history: 30,
            },
        )
    };
    let mut first = attach(large, false);
    first_paint(&mut first, large).await;
    let mut resumed = attach(small, true);
    first_paint(&mut resumed, large).await;

    // Returning the widget to its own size after replay must not count as a
    // user resize. An automatic reply is an ordered barrier on this stream.
    resumed.send(ViewerCommand::Resize(small)).unwrap();
    resumed
        .send(ViewerCommand::Automatic(b"automatic\n".to_vec()))
        .unwrap();
    expect_output(&mut first, b"automatic").await;
    let (before_input, _) = request::<Terminal>(
        &mut lookup,
        3,
        "terminal.get",
        json!({"terminal": t.address}),
    )
    .await
    .unwrap();
    assert_eq!(before_input.grid(), large);

    // The first keystroke on the resumed stream reaches the same program.
    resumed
        .send(ViewerCommand::Input(b"direct-input\n".to_vec()))
        .unwrap();
    expect_output(&mut first, b"direct-input").await;
    expect_output(&mut resumed, b"direct-input").await;
    let (after_input, _) = request::<Terminal>(
        &mut lookup,
        4,
        "terminal.get",
        json!({"terminal": t.address}),
    )
    .await
    .unwrap();
    assert_eq!(after_input.grid(), small);
    assert_eq!(after_input.identity(&features.core_id), identity);

    // The original client can still type and resize too.
    first
        .send(ViewerCommand::Input(b"still-here\n".to_vec()))
        .unwrap();
    expect_output(&mut resumed, b"still-here").await;
    first.send(ViewerCommand::Resize(small)).unwrap();
    first
        .send(ViewerCommand::Automatic(b"resized\n".to_vec()))
        .unwrap();
    expect_output(&mut resumed, b"resized").await;
    let mut catalog = Catalog::start(&Handle::current(), endpoint.clone());
    timeout(Duration::from_secs(4), catalog.listing.changed())
        .await
        .unwrap()
        .unwrap();
    for edit in [Label::Seen(0), Label::Pinned(true)] {
        let reply = catalog
            .label(t.address.clone(), identity.clone(), edit)
            .unwrap();
        timeout(Duration::from_secs(4), reply)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
    let (_, _, updated, _) =
        open::<Terminal>(&endpoint, "terminal.get", json!({"terminal":t.address}))
            .await
            .unwrap();
    assert_eq!(updated.identity(&features.core_id), identity);
    assert_eq!(updated.grid(), small);
    assert!(updated.pinned());
    assert_eq!(updated.seen(), Some(0));
    assert_eq!(updated.labels["fixture"], "kept");
    drop((first, resumed));
    let mut reopened = attach(small, true);
    first_paint(&mut reopened, small).await;
    reopened
        .send(ViewerCommand::Input(b"reopened\n".to_vec()))
        .unwrap();
    expect_output(&mut reopened, b"reopened").await;
}
