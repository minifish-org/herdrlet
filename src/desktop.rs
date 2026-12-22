use std::process::ExitCode;

#[cfg(target_os = "linux")]
use nsh_platform_linux::{AppOptions, AppSource, run_app};
#[cfg(target_os = "macos")]
use nsh_platform_macos::{AppOptions, AppSource, AssetBase, run_app};

#[cfg(target_os = "macos")]
pub(crate) fn preferred_font_scale() -> f32 {
    use objc2_app_kit::{NSFont, NSFontTextStyleBody};
    use objc2_foundation::NSDictionary;

    // NSH 0.10 reports 1 for the Mac text scale. Ask AppKit for the
    // preferred body size separately from the display's backing scale.
    // SAFETY: the style is an AppKit constant and the options are empty.
    let body = unsafe {
        NSFont::preferredFontForTextStyle_options(NSFontTextStyleBody, &NSDictionary::new())
    };
    (body.pointSize() / NSFont::systemFontSize()) as f32
}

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
    let root = crate::ui::root();
    #[cfg(target_os = "macos")]
    let root = root.app_id(app_id);
    let options = AppOptions {
        app_id: app_id.into(),
        title: crate::APP_NAME.into(),
        #[cfg(target_os = "macos")]
        asset_base: update_assets(),
        #[cfg(all(target_os = "macos", debug_assertions))]
        icon: {
            let path =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/herdrlet-icon.icns");
            path.is_file().then_some(path)
        },
        size: (crate::ui::DEFAULT_WINDOW_WIDTH as i32, 620),
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    let _modifiers = OptionMonitor::new(&options);
    let result = run_app(AppSource::Rust(root), options);
    #[cfg(target_os = "linux")]
    let result = result.into();
    result
}

#[cfg(target_os = "macos")]
pub(crate) const OPTION_EVENT: &str = "herdrlet.option";

// NSH routes shortcuts to the native field editor without bubbling physical
// modifier transitions to the terminal's parent. Pass only the two Option
// flags from this app's windows. AppKit and NSH keep the original events.
#[cfg(target_os = "macos")]
struct OptionMonitor(objc2::rc::Retained<objc2::runtime::AnyObject>);

#[cfg(target_os = "macos")]
impl OptionMonitor {
    fn new(options: &AppOptions) -> Option<Self> {
        use objc2_app_kit::{NSEvent, NSEventMask};
        let host = options.host.clone();
        let block = block2::RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
            // SAFETY: AppKit supplies a live event for the duration of the block.
            let flags = unsafe { event.as_ref() }.modifierFlags().bits();
            // NX_DEVICELALTKEYMASK and NX_DEVICERALTKEYMASK in IOLLEvent.h.
            let side = (flags & (0x20 | 0x40)) >> 5;
            let _ = host.send(OPTION_EVENT, side.into());
            event.as_ptr()
        });
        // SAFETY: this local monitor always returns the same event. It is
        // removed on the main thread after the app loop exits.
        unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::FlagsChanged, &block)
        }
        .map(Self)
    }
}

#[cfg(target_os = "macos")]
impl Drop for OptionMonitor {
    fn drop(&mut self) {
        // SAFETY: the retained object is the token returned by AppKit above.
        unsafe { objc2_app_kit::NSEvent::removeMonitor(&self.0) }
    }
}
