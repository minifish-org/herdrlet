use nsh_platform_ios::{AppOptions, AppSource, run_app};

pub fn run() -> ! {
    run_app(AppSource::Rust(crate::ui::root()), AppOptions::default())
}
