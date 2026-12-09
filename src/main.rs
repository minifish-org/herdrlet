mod core;
mod hosts;
mod ui;
mod wire;

use std::{ffi::OsString, process::ExitCode};

use nsh_platform_macos::{AppOptions, AppSource, Root, run_app};
use wire::Endpoint;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if matches!(args.as_slice(), [flag] if flag == "--help" || flag == "-h") {
        println!("{}", usage());
        return ExitCode::SUCCESS;
    }
    let endpoint = match endpoint(&args) {
        Ok(endpoint) => endpoint,
        Err(error) => {
            eprintln!("{error}\n{}", usage());
            return ExitCode::FAILURE;
        }
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("start Herdr connection worker");
    ui::configure(runtime.handle().clone(), endpoint);
    let result = run_app(
        AppSource::Rust(Root::of::<ui::App>()),
        AppOptions {
            title: "hcview".into(),
            size: (920, 620),
            ..Default::default()
        },
    );
    runtime.shutdown_timeout(std::time::Duration::from_millis(300));
    result
}

fn endpoint(args: &[OsString]) -> Result<Option<Endpoint>, String> {
    let endpoint = match args {
        [] => return Ok(None),
        [flag, path] if flag == "--socket" && !path.is_empty() => Endpoint::Local(path.into()),
        [flag, host] if flag == "--ssh" => {
            let host = host.to_str().ok_or("Invalid SSH host")?;
            Endpoint::Ssh(host.into())
        }
        _ => return Err("Invalid arguments".into()),
    };
    Ok(Some(endpoint))
}

fn usage() -> &'static str {
    "Usage: hcview [--socket PATH | --ssh [USER@]HOST]"
}
