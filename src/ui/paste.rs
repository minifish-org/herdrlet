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
    if !state.attached.get_untracked() {
        return false;
    }
    let Some(image) = macos::copied_file(path) else {
        return false;
    };
    upload(state, move || image.bytes());
    true
}

enum Item {
    Text(String),
    CtrlV,
    #[cfg(target_os = "macos")]
    Image(macos::Image),
    #[cfg(not(target_os = "macos"))]
    DataUri(String),
}

async fn read(ctrl_v: bool) -> Result<Item, String> {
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
    if !state.attached.get_untracked() {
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

fn upload(state: WindowState, read: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static) {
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
            let bytes = tokio::task::spawn_blocking(read)
                .await
                .map_err(|e| e.to_string())??;
            let path = core::put(&endpoint, &target.address, image_name(&bytes)?, bytes).await?;
            path_for_paste(path)
        });
        viewer.upload = Some(Upload(task.abort_handle()));
        Some(task)
    });
    let Some(task) = task else { return };
    state.notice.set("Pasting image…".into());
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
            Err(error) => state.notice.set(format!("Image paste failed — {error}")),
        }
    });
}

fn path_for_paste(path: String) -> Result<String, String> {
    // A newline can submit a draft even inside quotes without bracketed paste.
    if !std::path::Path::new(&path).is_absolute() || path.chars().any(char::is_control) {
        return Err("Invalid image path from Herdr".into());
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
