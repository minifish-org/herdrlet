use std::process::ExitCode;

#[cfg(target_os = "linux")]
use nsh_platform_linux::{AppOptions, AppSource, Root, run_app};
#[cfg(target_os = "macos")]
use nsh_platform_macos::{AppOptions, AppSource, AssetBase, Root, run_app};

#[cfg(target_os = "macos")]
pub(crate) fn update_assets() -> Option<AssetBase> {
    let executable = std::env::current_exe().ok()?;
    let contents = executable.parent()?.parent()?;
    if contents.file_name()? != "Contents" || contents.parent()?.extension()? != "app" {
        return None;
    }
    let resources = contents.join("Resources/nsh/assets");
    resources
        .join("nsh-updater.json")
        .is_file()
        .then_some(AssetBase::Directory(resources))
}

pub fn run() -> ExitCode {
    let app_id = "org.minifish.herdrlet";
    let root = Root::of::<crate::ui::App>();
    #[cfg(target_os = "macos")]
    let root = root.app_id(app_id);
    let result = run_app(
        AppSource::Rust(root),
        AppOptions {
            app_id: app_id.into(),
            title: crate::APP_NAME.into(),
            #[cfg(target_os = "macos")]
            asset_base: update_assets(),
            #[cfg(all(target_os = "macos", debug_assertions))]
            icon: {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("assets/herdrlet-icon.icns");
                path.is_file().then_some(path)
            },
            size: (920, 620),
            ..Default::default()
        },
    );
    #[cfg(target_os = "linux")]
    let result = result.into();
    result
}
