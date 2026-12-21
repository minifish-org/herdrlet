use std::{fs::File, io::Read, os::unix::fs::OpenOptionsExt, path::PathBuf};

use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard};
use objc2_foundation::{NSData, NSDictionary, NSString, NSURL};

use crate::core::MAX_PUT_BYTES;

pub(super) enum Image {
    File(PathBuf),
    Data(Vec<u8>),
}

pub(super) fn image(explicit: bool) -> Result<Option<Image>, String> {
    autoreleasepool(|_| read(&NSPasteboard::generalPasteboard(), explicit))
}

pub(super) fn files() -> Result<Option<Vec<PathBuf>>, String> {
    autoreleasepool(|_| paths(&NSPasteboard::generalPasteboard()))
}

fn paths(board: &NSPasteboard) -> Result<Option<Vec<PathBuf>>, String> {
    let kind = NSString::from_str("public.file-url");
    if !board.types().is_some_and(|ts| ts.containsObject(&kind)) {
        return Ok(None);
    }
    let items = board
        .pasteboardItems()
        .ok_or("Could not read Finder items")?;
    let mut paths = Vec::new();
    for i in 0..items.count() {
        let url = items
            .objectAtIndex(i)
            .stringForType(&kind)
            .ok_or("Missing Finder file URL")?;
        paths.push(resolve(&url)?);
    }
    Ok(Some(paths))
}

pub(super) fn resolve(url: &NSString) -> Result<PathBuf, String> {
    let file = NSURL::URLWithString(url)
        .filter(|url| url.isFileURL())
        .and_then(|url| url.filePathURL()?.absoluteString())
        .and_then(|url| nsh_core::access::file_url_path(&url.to_string()))
        .ok_or("Could not resolve the copied file. Copy it again.")?;
    Ok(file)
}

fn image_path(board: &NSPasteboard) -> Result<Option<PathBuf>, String> {
    // Finder often supplies file:///.file/id=… rather than a filename.
    let Some(files) = paths(board)? else {
        return Ok(None);
    };
    let [path] = files.as_slice() else {
        return Ok(None);
    };
    let ext = path.extension().unwrap_or_default().to_ascii_lowercase();
    if !matches!(
        ext.to_str(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "tif" | "tiff")
    ) {
        return Ok(None);
    }
    Ok(Some(path.clone()))
}

#[cfg(feature = "tui")]
pub(super) fn copied_file(pasted: &[u8]) -> Option<Image> {
    autoreleasepool(|_| matching_file(&NSPasteboard::generalPasteboard(), pasted))
}

// Use only the typed Finder URL as the upload source. A string that looks
// like a filename can never grant access to a local file.
#[cfg(any(test, feature = "tui"))]
fn matching_file(board: &NSPasteboard, pasted: &[u8]) -> Option<Image> {
    if !board
        .types()?
        .containsObject(&NSString::from_str("public.file-url"))
    {
        return None;
    }
    let path = image_path(board).ok()??;
    let raw = path.as_os_str().as_encoded_bytes();
    let mut text = pasted.iter().copied();
    let matches = raw.iter().all(|&byte| {
        let ch = match text.next() {
            Some(b'\\') => text.next(),
            ch => ch,
        };
        ch == Some(byte)
    }) && text.next().is_none();
    (pasted == raw || matches).then_some(Image::File(path))
}

fn read(board: &NSPasteboard, explicit: bool) -> Result<Option<Image>, String> {
    let Some(types) = board.types() else {
        return Ok(None);
    };
    let has = |kind: &str| types.containsObject(&NSString::from_str(kind));
    // A Finder item can also advertise its filename as text and its icon as TIFF.
    if has("public.file-url") {
        return Ok(image_path(board)?.map(Image::File));
    }
    if !explicit && has("public.utf8-plain-text") {
        return Ok(None);
    }
    for kind in [
        "public.png",
        "public.jpeg",
        "com.compuserve.gif",
        "org.webmproject.webp",
        "public.tiff",
    ] {
        if has(kind)
            && let Some(data) = board.dataForType(&NSString::from_str(kind))
        {
            if kind == "public.tiff" {
                if data.length() > nsh_core::platform::clipboard::MAX_IMAGE_BYTES {
                    return Err("Clipboard TIFF is too large to convert".into());
                }
            } else if data.length() > MAX_PUT_BYTES {
                return Err("Image exceeds 8 MiB".into());
            }
            return Ok(Some(Image::Data(data.to_vec())));
        }
    }
    Ok(None)
}

pub(super) fn read_file(path: PathBuf) -> Result<Vec<u8>, String> {
    // Check the opened object itself and never wait on a named pipe.
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Only regular files can be uploaded".into());
    }
    if meta.len() > MAX_PUT_BYTES as u64 {
        return Err("File exceeds 8 MiB".into());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_PUT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_PUT_BYTES {
        return Err("File exceeds 8 MiB".into());
    }
    Ok(bytes)
}

impl Image {
    // File reads and TIFF conversion run off the UI thread.
    pub(super) fn bytes(self) -> Result<Vec<u8>, String> {
        let bytes = match self {
            Self::File(path) => read_file(path)?,
            Self::Data(bytes) => bytes,
        };
        if nsh_core::platform::clipboard::image_mime(&bytes) != Some("image/tiff") {
            return Ok(bytes);
        }
        autoreleasepool(|_| {
            let rep = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(&bytes))?;
            // SAFETY: PNG accepts an empty dictionary of encoding options.
            unsafe {
                rep.representationUsingType_properties(
                    NSBitmapImageFileType::PNG,
                    &NSDictionary::new(),
                )
            }
            .map(|data| data.to_vec())
        })
        .ok_or_else(|| "Could not convert TIFF to PNG".into())
    }
}

// Concurrent Finder fixtures have read each other's types on macOS even
// with pasteboardWithUniqueName. Keep their AppKit operations separate.
#[cfg(test)]
static FINDER_FIXTURE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn finder_paths_and_file_references_beat_the_icon_and_name_but_text_stays_text() {
    let _guard = FINDER_FIXTURE.lock().unwrap();
    autoreleasepool(|_| {
        let board = NSPasteboard::pasteboardWithUniqueName();
        board.clearContents();
        let text = NSString::from_str("public.utf8-plain-text");
        let file = NSString::from_str("public.file-url");
        let png = NSString::from_str("public.png");
        let path = "/tmp/图 1.png";
        assert!(board.setString_forType(&NSString::from_str(path), &text));
        assert!(read(&board, false).unwrap().is_none());
        assert!(read(&board, true).unwrap().is_none());

        assert!(matching_file(&board, path.as_bytes()).is_none());

        let data = NSData::with_bytes(b"icon");
        assert!(board.setData_forType(Some(&data), &png));
        assert!(read(&board, false).unwrap().is_none());
        assert!(matches!(read(&board, true).unwrap(), Some(Image::Data(_))));

        let url = NSString::from_str("file:///tmp/%E5%9B%BE%201.png");
        assert!(board.setString_forType(&url, &file));
        assert!(
            matches!(read(&board, false).unwrap(), Some(Image::File(p)) if p == std::path::Path::new(path))
        );

        assert!(matching_file(&board, path.as_bytes()).is_some());
        assert!(matching_file(&board, r"/tmp/图\ 1.png".as_bytes()).is_some());
        assert!(matching_file(&board, b"/tmp/different.png").is_none());
        assert!(matching_file(&board, format!("{path} next").as_bytes()).is_none());

        // Keep the icon and name, but replace the URL with a real Finder reference.
        let path = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("herdrlet 图 #{}.png", std::process::id()));
        File::create_new(&path).unwrap();
        let reference = NSURL::from_file_path(&path)
            .unwrap()
            .fileReferenceURL()
            .unwrap();
        assert!(reference.isFileReferenceURL());
        assert!(board.setString_forType(&reference.absoluteString().unwrap(), &file));
        let results = [read(&board, false), read(&board, true)];
        std::fs::remove_file(&path).unwrap();
        assert!(read(&board, true).is_err());
        board.clearContents();
        for item in results {
            assert!(matches!(item.unwrap(), Some(Image::File(p)) if p == path));
        }
    });
}

#[test]
fn remote_upload_rejects_symlinks_directories_and_oversized_files() {
    use std::{fs, os::unix::fs::symlink};

    let root = std::env::temp_dir().join(format!("herdrlet-drop-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let file = root.join("doc.txt");
    fs::write(&file, b"example").unwrap();
    let alias = root.join("alias.txt");
    symlink(&file, &alias).unwrap();
    assert_eq!(read_file(file.clone()).unwrap(), b"example");
    assert!(read_file(alias).is_err());
    assert!(read_file(root.clone()).is_err());
    File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(MAX_PUT_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(read_file(file).unwrap_err(), "File exceeds 8 MiB");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn finder_multiple_items_retain_their_order_and_distinct_filenames() {
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::NSPasteboardItem;
    use objc2_foundation::NSArray;
    let _guard = FINDER_FIXTURE.lock().unwrap();
    autoreleasepool(|_| {
        let board = NSPasteboard::pasteboardWithUniqueName();
        board.clearContents();
        let file = NSString::from_str("public.file-url");
        let first = NSPasteboardItem::new();
        let second = NSPasteboardItem::new();
        assert!(first.setString_forType(&NSString::from_str("file:///tmp/A%201.txt"), &file));
        assert!(
            second.setString_forType(&NSString::from_str("file:///tmp/%E5%9B%BE%27s.txt"), &file)
        );
        let items = NSArray::from_slice(&[
            ProtocolObject::from_ref(&*first),
            ProtocolObject::from_ref(&*second),
        ]);
        assert!(board.writeObjects(&items));
        assert_eq!(
            paths(&board).unwrap().unwrap(),
            [
                PathBuf::from("/tmp/A 1.txt"),
                PathBuf::from("/tmp/图's.txt")
            ]
        );
        assert!(image_path(&board).unwrap().is_none());
        board.clearContents();
    });
}
