//! Ayu 9.1.0 (https://github.com/ayu-theme/ayu-colors), light then dark.
//! Use the editor pair for the terminal and the base surface for the sidebar.
//! Strengthen small labels and light ANSI inks against the off-white paper.
use nsh_core::prelude::{AdaptiveColor, Tokens, rgba};

use crate::core::Display;

#[cfg(feature = "tui")]
pub(crate) mod tui;

pub(super) const BACKGROUND: AdaptiveColor = AdaptiveColor::rgb(0xfcfcfc, 0x10141c);
pub(super) const SIDEBAR: AdaptiveColor = AdaptiveColor::rgb(0xf8f9fa, 0x0d1017);
pub(super) const PANEL: AdaptiveColor = AdaptiveColor::rgb(0xfafafa, 0x141821);
pub(super) const TEXT: AdaptiveColor = AdaptiveColor::rgb(0x5c6166, 0xbfbdb6);
pub(super) const SECONDARY: AdaptiveColor = AdaptiveColor::rgb(0x505861, 0xa5adba);
pub(super) const MUTED: AdaptiveColor = AdaptiveColor::rgb(0x5f6873, 0x969fab);
pub(super) const ACCENT: AdaptiveColor = AdaptiveColor::rgb(0xa04700, 0xe6b450);
pub(super) const DIRECTORY: AdaptiveColor = AdaptiveColor::rgb(0x00646f, 0x39bae6);
pub(super) const BORDER: AdaptiveColor = AdaptiveColor {
    light: rgba(0x6b7d8f1f).to_hsla(),
    dark: rgba(0x1b1f29ff).to_hsla(),
};
pub(super) const FIELD: AdaptiveColor = AdaptiveColor::rgb(0xebeef0, 0x1b1f29);
pub(super) const CONTROL: AdaptiveColor = AdaptiveColor::rgb(0xedeff1, 0x1b202c);
pub(super) const HOVER: AdaptiveColor = AdaptiveColor::rgb(0xe6eaed, 0x212733);
pub(super) const SELECTED: AdaptiveColor = AdaptiveColor {
    light: rgba(0xf2971829).to_hsla(),
    dark: rgba(0xe6b45029).to_hsla(),
};
pub(super) const FOCUS: AdaptiveColor = AdaptiveColor {
    light: rgba(0xf2971833).to_hsla(),
    dark: rgba(0xe6b4502e).to_hsla(),
};

pub(super) const RUNNING: AdaptiveColor = AdaptiveColor::rgb(0x4e6900, 0xaad94c);
pub(super) const BLOCKED: AdaptiveColor = AdaptiveColor::rgb(0x994300, 0xffb454);
pub(super) const FAILED: AdaptiveColor = AdaptiveColor::rgb(0xb73040, 0xf07178);
pub(super) const COMPLETED: AdaptiveColor = AdaptiveColor::rgb(0x006397, 0x59c2ff);
pub(super) const QUEUED: AdaptiveColor = AdaptiveColor::rgb(0x774ca1, 0xd2a6ff);
pub(super) const IDLE: AdaptiveColor = MUTED;

// ANSI 0–7 and 8–15. Leave the 256-color cube, grays and explicit RGB to Ghostty.
const ANSI: [AdaptiveColor; 16] = [
    AdaptiveColor::rgb(0x24292e, 0x0a0000),
    AdaptiveColor::rgb(0xad2938, 0xe6495a),
    AdaptiveColor::rgb(0x4e6900, 0x97c142),
    AdaptiveColor::rgb(0x885700, 0xe89d37),
    AdaptiveColor::rgb(0x006397, 0x17acf2),
    AdaptiveColor::rgb(0x774ca1, 0xc385fe),
    AdaptiveColor::rgb(0x006460, 0x84ceb5),
    TEXT,
    AdaptiveColor::rgb(0x686e77, 0x8994a5),
    AdaptiveColor::rgb(0xc53944, 0xf07178),
    AdaptiveColor::rgb(0x567600, 0xaad94c),
    AdaptiveColor::rgb(0xa35b00, 0xffb454),
    AdaptiveColor::rgb(0x0072ab, 0x59c2ff),
    AdaptiveColor::rgb(0x8b56b5, 0xd2a6ff),
    AdaptiveColor::rgb(0x007774, 0x95e6cb),
    AdaptiveColor::rgb(0x353b41, 0xffffff),
];

pub(super) fn tokens() -> Tokens {
    let mut tokens = nsh_base::Theme::default().into_tokens();
    for (name, color) in [
        ("background", BACKGROUND),
        ("foreground", TEXT),
        ("primary", ACCENT),
        ("muted-foreground", MUTED),
        ("border", BORDER),
        ("ring", ACCENT),
        ("selection", SELECTED),
        ("terminal-foreground", TEXT),
        ("terminal-background", BACKGROUND),
        ("terminal-cursor", ACCENT),
    ] {
        tokens.set_color(name, color);
    }
    for (index, color) in ANSI.into_iter().enumerate() {
        tokens.set_color(&format!("terminal-ansi-{index}"), color);
    }
    tokens
}

pub(crate) fn rgb(color: AdaptiveColor, dark: bool) -> u32 {
    let value = if dark { color.dark } else { color.light };
    u32::from(value.to_rgb()) >> 8
}

pub(crate) fn display(dark: bool, cell: Option<[u32; 2]>) -> Display {
    Display {
        fg: rgb(TEXT, dark),
        bg: rgb(BACKGROUND, dark),
        cursor: rgb(ACCENT, dark),
        cell,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_statuses_remain_readable_in_both_appearances() {
        for dark in [false, true] {
            let tone = |c: AdaptiveColor| if dark { c.dark } else { c.light };
            let readable = |ink: AdaptiveColor, paper| {
                let ratio = tone(ink).contrast_ratio(paper);
                assert!(
                    ratio >= 4.5,
                    "{ink:?} on {paper:?} (dark={dark}): {ratio:.2}"
                );
            };
            for paper in [BACKGROUND, SIDEBAR, PANEL, HOVER, CONTROL, FIELD] {
                for ink in [TEXT, SECONDARY, MUTED, ACCENT] {
                    readable(ink, tone(paper));
                }
            }
            for paper in [
                tone(SIDEBAR),
                tone(SIDEBAR).blend(tone(SELECTED)),
                tone(SIDEBAR).blend(tone(FOCUS)),
                tone(HOVER),
            ] {
                for ink in [
                    TEXT, ACCENT, DIRECTORY, RUNNING, BLOCKED, FAILED, COMPLETED, QUEUED, IDLE,
                ] {
                    readable(ink, paper);
                }
            }
            readable(TEXT, tone(BACKGROUND).blend(tone(SELECTED)));
            readable(TEXT, tone(FIELD).blend(tone(SELECTED)));
            readable(TEXT, tone(BACKGROUND).blend(tone(SELECTED).alpha(0.30)));
            // ANSI black is also used as a background. The binding protects
            // individual low-contrast glyphs without changing color pairs.
            for ink in &ANSI[1..] {
                readable(*ink, tone(BACKGROUND));
            }
        }
    }
}
