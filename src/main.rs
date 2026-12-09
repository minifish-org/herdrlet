mod core;
mod ui;
mod wire;

use std::{ffi::OsString, process::ExitCode};

use nsh_platform_macos::{AppOptions, AppSource, Root, run_app};
use wire::Endpoint;

fn main() -> ExitCode {
    let endpoint = match endpoint(std::env::args_os().skip(1).collect()) {
        Ok(Some(endpoint)) => endpoint,
        Ok(None) => {
            println!("{}", usage());
            return ExitCode::SUCCESS;
        }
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

fn endpoint(args: Vec<OsString>) -> Result<Option<Endpoint>, String> {
    let endpoint = match args.as_slice() {
        [] => Endpoint::local_default().map_err(|error| error.to_string())?,
        [flag] if flag == "--help" || flag == "-h" => return Ok(None),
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
