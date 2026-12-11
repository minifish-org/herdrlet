use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_core::clipboard::ClipboardBackend;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

pub(crate) struct MacClipboard;

impl ClipboardBackend for MacClipboard {
    fn text(&self) -> Option<String> {
        autoreleasepool(|_| {
            NSPasteboard::generalPasteboard()
                .stringForType(unsafe { NSPasteboardTypeString })
                .map(|text| text.to_string())
        })
    }

    fn set_text(&self, text: Option<String>) {
        autoreleasepool(|_| {
            let board = NSPasteboard::generalPasteboard();
            board.clearContents();
            if let Some(text) = text {
                board.setString_forType(&NSString::from_str(&text), unsafe {
                    NSPasteboardTypeString
                });
            }
        });
    }
}

const MAX_ENCODED_CLIPBOARD: usize = 128 * 1024;

// The NSH Ghostty provider does not expose clipboard events. Observe only
// clipboard writes with a bounded VTE parser. Ghostty still renders the stream.
#[derive(Default)]
pub(crate) struct ClipboardOutput(vte::Parser<{ MAX_ENCODED_CLIPBOARD + 16 }>);

impl ClipboardOutput {
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Option<String> {
        let mut write = ClipboardWrite(None);
        self.0.advance(&mut write, bytes);
        write.0
    }
}

struct ClipboardWrite(Option<String>);

impl vte::Perform for ClipboardWrite {
    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        if let [b"52", b"c" | b"", encoded] = params
            && encoded.len() <= MAX_ENCODED_CLIPBOARD
            && let Ok(bytes) = STANDARD.decode(encoded)
            && let Ok(text) = String::from_utf8(bytes)
        {
            self.0 = Some(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_clipboard_writes_split_across_output_frames() {
        let mut output = Box::<ClipboardOutput>::default();
        assert_eq!(output.feed(b"\x1b]52;c;5L"), None);
        assert_eq!(output.feed(b"it"), None);
        assert_eq!(output.feed(b"\x07").as_deref(), Some("中"));
        assert_eq!(
            output.feed(b"\x1b]52;c;dGV4dA==\x1b\\").as_deref(),
            Some("text")
        );
    }

    #[test]
    fn ignores_queries_and_oversized_writes() {
        let mut output = Box::<ClipboardOutput>::default();
        assert_eq!(output.feed(b"\x1b]52;c;?\x07"), None);
        assert_eq!(output.feed(b"\x1b]52;c;not valid base64\x07"), None);
        assert_eq!(output.feed(b"\x1b]52;c;"), None);
        assert_eq!(output.feed(&vec![b'A'; MAX_ENCODED_CLIPBOARD + 64]), None);
        assert_eq!(output.feed(b"\x07"), None);
        assert_eq!(
            output.feed(b"\x1b]52;c;dGV4dA==\x07").as_deref(),
            Some("text")
        );
    }
}
