#[cfg(target_os = "macos")]
mod macos;

use nsh_core::{keymap::Modifiers, prelude::*};

use super::{WindowState, settings};
use crate::core;

// The viewer owns the transfer. Switching terminals, disconnecting or
// backgrounding on iOS drops the viewer, even if the same address reopens.
pub(super) struct Upload(tokio::task::AbortHandle);

impl Drop for Upload {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) fn clipboard(state: WindowState) {
    paste(state, false);
}

pub(super) fn ctrl_v(state: WindowState) {
    paste(state, true);
}

// A Finder copy can arrive as a bracketed paste of a shell-escaped path.
// Only the terminal sink reaches here. Text fields retain normal pasting.
#[cfg(all(target_os = "macos", feature = "tui"))]
pub(super) fn finder_file(state: WindowState, bytes: &[u8]) -> bool {
    let Some(path) = bytes
        .strip_prefix(b"\x1b[200~")
        .and_then(|s| s.strip_suffix(b"\x1b[201~"))
        .filter(|s| s.starts_with(b"/"))
    else {
        return false;
    };
    if !state.attached.get_untracked() || state.observing.get_untracked() {
        return false;
    }
    let Some(image) = macos::copied_file(path) else {
        return false;
    };
    upload(state, move || image.bytes());
    true
}

enum Item {
    #[cfg(target_os = "macos")]
    Files(Vec<std::path::PathBuf>),
    Text(String),
    CtrlV,
    #[cfg(target_os = "macos")]
    Image(macos::Image),
    #[cfg(not(target_os = "macos"))]
    DataUri(String),
}

async fn read(ctrl_v: bool) -> Result<Item, String> {
    #[cfg(target_os = "macos")]
    if !ctrl_v
        && !settings().frontend.is_tui()
        && let Some(files) = macos::files()?
    {
        return Ok(Item::Files(files));
    }
    #[cfg(target_os = "macos")]
    if let Some(image) = macos::image(ctrl_v)? {
        return Ok(Item::Image(image));
    }
    // A copied photo may also advertise its filename as text. The iOS key
    // row is the only image paste action available without a hardware keyboard.
    #[cfg(not(target_os = "macos"))]
    if cfg!(target_os = "ios") && clipboard_has_image().await {
        return clipboard_image()
            .await
            .map(|image| Item::DataUri(image.url))
            .ok_or_else(|| "Could not read image. Check paste access and size.".into());
    }
    // Ctrl+V without an image still belongs to the foreground program.
    Ok(if ctrl_v {
        Item::CtrlV
    } else {
        Item::Text(clipboard_string().await)
    })
}

fn paste(state: WindowState, ctrl_v: bool) {
    if !state.attached.get_untracked() || state.observing.get_untracked() {
        return;
    }
    let generation = state.generation.get_untracked();
    state.setup.await_result(async move {
        let item = read(ctrl_v).await;
        if state.generation.get_untracked() != generation || !state.attached.get_untracked() {
            return;
        }
        let Some(api) = state.terminal_handle() else {
            return;
        };
        match item {
            Ok(Item::Text(text)) => api.paste(text),
            #[cfg(target_os = "macos")]
            Ok(Item::Files(files)) => files_for_terminal(state, files),
            Ok(Item::CtrlV) => api.send_key(
                "v",
                "KeyV",
                Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            ),
            #[cfg(target_os = "macos")]
            Ok(Item::Image(image)) => upload(state, move || image.bytes()),
            #[cfg(not(target_os = "macos"))]
            Ok(Item::DataUri(url)) => upload(state, move || decode_image(&url)),
            Err(error) => state.notice.set(error),
        }
    });
}

#[cfg(any(test, not(target_os = "macos")))]
fn decode_image(url: &str) -> Result<Vec<u8>, String> {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let (_, data) = url
        .split_once(";base64,")
        .ok_or("Invalid clipboard image")?;
    if data.len() > core::MAX_PUT_BYTES.div_ceil(3) * 4 {
        return Err("Image exceeds 8 MiB".into());
    }
    STANDARD
        .decode(data)
        .map_err(|_| "Invalid clipboard image".into())
}

fn image_name(bytes: &[u8]) -> Result<&'static str, String> {
    match nsh_core::platform::clipboard::Image::sniff(bytes).map(|image| image.mime) {
        Some("image/png") => Ok("image.png"),
        Some("image/jpeg") => Ok("image.jpg"),
        Some("image/gif") => Ok("image.gif"),
        Some("image/webp") => Ok("image.webp"),
        _ => Err("Unsupported clipboard image".into()),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn drop_files(state: WindowState, event: &nsh_core::element::FileDropEvent) {
    if !state.attached.get_untracked() || state.observing.get_untracked() {
        return;
    }
    let paths = event
        .uris
        .iter()
        .map(|url| macos::resolve(&objc2_foundation::NSString::from_str(url)))
        .collect::<Result<Vec<_>, _>>();
    match paths {
        Ok(paths) if !paths.is_empty() => files_for_terminal(state, paths),
        Ok(_) => state.notice.set("Drop files from Finder".into()),
        Err(err) => state.notice.set(err),
    }
}

// Leave room for the opening and closing bracketed-paste sequences.
const MAX_PATH_BYTES: usize = super::MAX_INPUT_BYTES - 12;

#[cfg(target_os = "macos")]
fn quoted_paths(paths: &[std::path::PathBuf]) -> Result<String, String> {
    let mut result = String::new();
    for path in paths {
        let value = path.to_str().ok_or("Filename is not valid UTF-8")?;
        result.push_str(&path_for_paste(value.to_owned())?);
        if result.len() > MAX_PATH_BYTES {
            return Err("Too many file paths".into());
        }
    }
    Ok(result)
}

#[cfg(target_os = "macos")]
fn files_for_terminal(state: WindowState, files: Vec<std::path::PathBuf>) {
    let Some(target) = state.selected.get_untracked() else {
        return;
    };
    if files.is_empty() || !state.attached.get_untracked() || state.observing.get_untracked() {
        return;
    }
    let paths = match quoted_paths(&files) {
        Ok(text) => text,
        Err(error) => {
            state.notice.set(error);
            return;
        }
    };
    let crate::hosts::Host::Ssh(host) = target.host else {
        if let Some(api) = state.terminal_handle() {
            api.paste(paths);
            state.focus_terminal();
        }
        return;
    };
    let generation = state.generation.get_untracked();
    state.menu_open.set(true);
    state.setup.await_result(async move {
        let count = files.len();
        let names = files
            .iter()
            .take(4)
            .filter_map(|p| p.file_name()?.to_str())
            .collect::<Vec<_>>()
            .join(", ");
        let more = if count > 4 { "…" } else { "" };
        let answer = nsh_base::alert_dialog()
            .title(format!("Upload to {host}?"))
            .description(format!(
                "{names}{more}\nPaste the remote paths after upload. Up to 8 MiB per file."
            ))
            .cancel("cancel", "Cancel")
            .action("upload", format!("Upload {count}"))
            .show()
            .await;
        state.menu_open.set(false);
        if state.generation.get_untracked() != generation || !state.attached.get_untracked() {
            return;
        }
        state.focus_terminal();
        if answer.is_ok_and(|a| a.action.as_deref() == Some("upload")) {
            let sources = files.into_iter().map(Source::File).collect();
            transfer(state, sources, format!("Uploading to {host}…"));
        }
    });
}

enum Source {
    Image(Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send>),
    #[cfg(target_os = "macos")]
    File(std::path::PathBuf),
}

impl Source {
    fn read(self) -> Result<(String, Vec<u8>), String> {
        match self {
            Self::Image(read) => {
                let bytes = read()?;
                Ok((image_name(&bytes)?.to_owned(), bytes))
            }
            #[cfg(target_os = "macos")]
            Self::File(path) => {
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .ok_or("Invalid filename")?
                    .to_owned();
                Ok((name, macos::read_file(path)?))
            }
        }
    }
}

fn upload(state: WindowState, read: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static) {
    transfer(
        state,
        vec![Source::Image(Box::new(read))],
        "Pasting image…".into(),
    );
}

fn transfer(state: WindowState, sources: Vec<Source>, notice: String) {
    if !state.attached.get_untracked() || state.observing.get_untracked() {
        return;
    }
    let Some(target) = state.selected.get_untracked() else {
        return;
    };
    let Some(endpoint) = state.setup.machine(&target.host).and_then(|m| m.endpoint) else {
        return;
    };
    let generation = state.generation.get_untracked();
    let task = state.viewer.with(|slot| {
        let viewer = slot.as_mut()?;
        if viewer.upload.is_some() {
            return None;
        }
        let task = settings().runtime.spawn(async move {
            let mut upload =
                core::Uploader::connect(&endpoint, target.address, target.identity).await?;
            let mut combined = String::new();
            for (i, source) in sources.into_iter().enumerate() {
                let send = async {
                    let (name, bytes) = tokio::task::spawn_blocking(move || source.read())
                        .await
                        .map_err(|e| e.to_string())??;
                    path_for_paste(upload.put(&name, bytes).await?)
                }
                .await;
                match send {
                    Ok(text) if combined.len() + text.len() <= MAX_PATH_BYTES => {
                        combined.push_str(&text)
                    }
                    Ok(_) => return Err(format!("{} uploaded, paths too long to paste", i + 1)),
                    Err(err) if i > 0 => {
                        return Err(format!("{i} uploaded, no paths pasted — {err}"));
                    }
                    Err(err) => return Err(err),
                }
            }
            Ok(combined)
        });
        viewer.upload = Some(Upload(task.abort_handle()));
        Some(task)
    });
    let Some(task) = task else { return };
    state.notice.set(notice);
    state.setup.await_result(async move {
        let result = task.await.unwrap_or_else(|e| Err(e.to_string()));
        if state.generation.get_untracked() != generation || !state.attached.get_untracked() {
            return;
        }
        state.viewer.with(|slot| {
            if let Some(viewer) = slot {
                viewer.upload = None;
            }
        });
        match result {
            Ok(path) => {
                state.notice.set(String::new());
                if let Some(api) = state.terminal_handle() {
                    api.paste(path);
                }
            }
            Err(error) => state.notice.set(format!("Paste failed — {error}")),
        }
    });
}

fn path_for_paste(path: String) -> Result<String, String> {
    // A newline can submit a draft even inside quotes without bracketed paste.
    if !std::path::Path::new(&path).is_absolute() || path.chars().any(char::is_control) {
        return Err("Invalid file path".into());
    }
    // Pi keeps the literal path in its editor. Separate it from the next word.
    if path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
    {
        Ok(format!("{path} "))
    } else {
        Ok(format!("'{}' ", path.replace('\'', "'\\''")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_image_bytes_instead_of_trusting_extensions_or_clipboard_labels() {
        let gif =
            b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        let uri = nsh_core::platform::clipboard::data_uri("image/png", gif);
        let data = decode_image(&uri).unwrap();
        assert_eq!(data, gif);
        assert_eq!(image_name(&data).unwrap(), "image.gif");
        assert!(decode_image("file:///tmp/file.png").is_err());
        assert!(image_name(b"not a PNG").is_err());
    }

    #[test]
    fn paste_only_a_safe_host_path_without_return() {
        assert_eq!(
            path_for_paste("/tmp/image.png".into()).unwrap(),
            "/tmp/image.png "
        );
        assert_eq!(
            path_for_paste("/tmp/图 O'Brien.png".into()).unwrap(),
            r"'/tmp/图 O'\''Brien.png' "
        );
        for path in ["", "image.png", "/a\rb", "/a\nb", "/a\x1b[201~"] {
            assert!(path_for_paste(path.into()).is_err());
        }
    }
}
