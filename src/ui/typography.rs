//! Font policy is independent of the active palette. NSH resolves the system
//! family and scales UI text. Canvas needs the corresponding logical size.
use nsh_core::{
    LineHeight,
    element::{FONT_SANS, Root, Tokens},
    prelude::*,
};

use super::DesktopPreferences;

// Fixed-height rows leave room for a larger title than for a trailing
// timestamp, a marker, or a shortcut. Body and terminal text scale freely.
pub(super) const MAX_ROW_SCALE: f32 = 1.8;
pub(super) const MAX_CONTROL_SCALE: f32 = 1.4;

#[derive(Clone, Copy)]
pub(super) enum Font {
    Heading,
    Section,
    Session,
    Selected,
    Body,
    Secondary,
    Caption,
    Label,
    Action,
    Counter,
    Status,
    Indicator,
    Disclosure,
    Back,
}

pub(super) trait Typography: Styled {
    fn typography(self, role: Font) -> Self {
        use Font::*;
        let (size, weight) = match role {
            Heading => (18., FontWeight::SEMIBOLD),
            Section => (13., FontWeight::SEMIBOLD),
            Session => (14., FontWeight::SEMIBOLD),
            Selected | Action => (14., FontWeight::MEDIUM),
            Label | Counter => (13., FontWeight::MEDIUM),
            Body => (15., FontWeight::NORMAL),
            Secondary => (13., FontWeight::NORMAL),
            Caption => (12., FontWeight::NORMAL),
            Status => (11., FontWeight::NORMAL),
            Indicator => (9., FontWeight::NORMAL),
            Disclosure => (16., FontWeight::NORMAL),
            Back => (27., FontWeight::NORMAL),
        };
        let style = self.text_size(px(size)).font_weight(weight);
        match role {
            Counter | Status => style.tabular_nums(),
            Body | Secondary | Caption => style.line_height(LineHeight::Multiple(1.35)),
            _ => style,
        }
    }
}

impl<T: Styled> Typography for T {}

#[cfg(target_vendor = "apple")]
const UI_FAMILY: &str = "system-ui, PingFang SC";
#[cfg(not(target_vendor = "apple"))]
const UI_FAMILY: &str = "system-ui, Inter, sans-serif";

// The upstream NL faces omit programming ligatures. NSH Canvas accepts
// family lists, but its CSS shorthand cannot switch off OpenType features.
#[cfg(target_vendor = "apple")]
const TERMINAL_FAMILY: &str = "JetBrains Mono NL, monospace, PingFang SC";
#[cfg(not(target_vendor = "apple"))]
const TERMINAL_FAMILY: &str = "JetBrains Mono NL, monospace";

pub(super) fn root(root: Root, mut tokens: Tokens, tui: bool) -> Root {
    if tui {
        return root.tokens(tokens);
    }
    tokens.set_font(FONT_SANS, UI_FAMILY);
    let root = root.tokens(tokens);
    #[cfg(any(feature = "desktop", target_os = "ios"))]
    let root = root
        .font(include_bytes!("../../assets/fonts/JetBrainsMonoNL-Regular.ttf").as_slice())
        .font(include_bytes!("../../assets/fonts/JetBrainsMonoNL-Italic.ttf").as_slice())
        .font(include_bytes!("../../assets/fonts/JetBrainsMonoNL-Bold.ttf").as_slice())
        .font(include_bytes!("../../assets/fonts/JetBrainsMonoNL-BoldItalic.ttf").as_slice());
    root
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TerminalFont {
    pub family: Option<String>,
    pub size: u8,
}

impl TerminalFont {
    pub fn from_preferences(prefs: &DesktopPreferences) -> Self {
        Self {
            family: prefs.font_family.clone(),
            size: prefs.terminal_font_size(),
        }
    }

    pub fn zoom(&mut self, delta: i8) {
        self.size = if delta == 0 {
            DesktopPreferences::DEFAULT_FONT_SIZE
        } else {
            self.size.saturating_add_signed(delta).clamp(
                DesktopPreferences::MIN_FONT_SIZE,
                DesktopPreferences::MAX_FONT_SIZE,
            )
        };
    }

    pub fn stack(&self) -> SharedString {
        // A missing font on this machine must not erase the saved preference.
        match self.family.as_deref().map(str::trim) {
            Some(name) if !is_default(name) && is_monospace(name) => {
                format!("{name}, {TERMINAL_FAMILY}").into()
            }
            _ => TERMINAL_FAMILY.into(),
        }
    }
}

const DEFAULT_NAME: &str = "JetBrains Mono";

fn is_default(name: &str) -> bool {
    name.eq_ignore_ascii_case(DEFAULT_NAME) || name.eq_ignore_ascii_case("JetBrains Mono NL")
}

fn valid_family(name: &str) -> bool {
    !name.is_empty()
        && !name.contains([',', '"', '\'', '\\'])
        && !name.chars().any(char::is_control)
}

fn is_monospace(name: &str) -> bool {
    if !valid_family(name) {
        return false;
    }
    // Probe the requested face alone. With the fallback list, a missing
    // family would appear to be monospaced even in the font dialog.
    let font = format!("16px {name}");
    let narrow = measure_text(&font, "iiiiiiii").0;
    let wide = measure_text(&font, "WWWWWWWW").0;
    narrow > 0. && (wide - narrow).abs() < 0.1
}

fn parse_font(value: &str) -> Option<TerminalFont> {
    let (name, size) = value.trim().rsplit_once(char::is_whitespace)?;
    let name = name.trim();
    let size = size.parse().ok()?;
    if !valid_family(name)
        || !(DesktopPreferences::MIN_FONT_SIZE..=DesktopPreferences::MAX_FONT_SIZE).contains(&size)
    {
        return None;
    }
    Some(TerminalFont {
        family: (!is_default(name)).then(|| name.to_owned()),
        size,
    })
}

pub(super) async fn edit_terminal_font(font: Signal<TerminalFont>) {
    use nsh_base::{AlertDialogInput, alert_dialog};

    let current = font.get_untracked();
    let name = current.family.as_deref().unwrap_or(DEFAULT_NAME);
    let mut value = format!("{name} {}", current.size);
    let mut message = "Enter a monospaced font and size (8–32), for example Menlo 16.";
    loop {
        let Ok(answer) = alert_dialog()
            .title("Terminal Font")
            .description(message)
            .input(
                AlertDialogInput::new()
                    .default_value(value)
                    .select_text_on_focus(true),
            )
            .cancel("cancel", "Cancel")
            .action("reset", "Reset")
            .action("apply", "Apply")
            .show()
            .await
        else {
            return;
        };
        match (answer.action.as_deref(), answer.value) {
            (Some("reset"), _) => {
                font.set(TerminalFont::from_preferences(
                    &DesktopPreferences::default(),
                ));
                return;
            }
            (Some("apply"), Some(input)) => {
                value = input.to_string();
                if let Some(next) = parse_font(&value)
                    && next.family.as_deref().is_none_or(is_monospace)
                {
                    font.set(next);
                    return;
                }
                message =
                    "Choose an installed monospaced font and a size from 8 to 32, e.g. Menlo 16.";
            }
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_terminal_has_no_ui_family_or_embedded_fonts() {
        let tui = root(Root::of::<crate::ui::App>(), Tokens::default(), true);
        assert!(tui.fonts().is_empty());
        assert!(tui.tokens_ref().unwrap().font(FONT_SANS).is_none());
    }

    #[cfg(any(feature = "desktop", target_os = "ios"))]
    #[test]
    fn native_fonts_use_the_system_ui_and_register_only_the_four_nl_faces() {
        let gui = root(Root::of::<crate::ui::App>(), Tokens::default(), false);
        let family = gui.tokens_ref().unwrap().font(FONT_SANS).unwrap();
        assert!(family.starts_with("system-ui"));
        assert_eq!(gui.fonts().len(), 4);
        for face in gui.fonts() {
            assert_eq!(nsh_core::font_family(face).unwrap(), "JetBrains Mono NL");
        }
        assert!(TERMINAL_FAMILY.starts_with("JetBrains Mono NL,"));
        #[cfg(target_vendor = "apple")]
        assert!(family.contains("PingFang SC") && TERMINAL_FAMILY.contains("PingFang SC"));
    }

    #[test]
    fn zoom_reset_keeps_the_explicit_family_and_limits_only_the_saved_size() {
        let mut font = parse_font("  Source Code Pro  13 ").unwrap();
        for (delta, size) in [(-9, 8), (1, 9), (40, 32), (0, 14)] {
            font.zoom(delta);
            assert_eq!(font.size, size);
            assert_eq!(font.family.as_deref(), Some("Source Code Pro"));
        }
    }

    #[test]
    fn settings_accept_one_family_and_a_bounded_size() {
        for name in ["JetBrains Mono", "JetBrains Mono NL", "jetbrains mono"] {
            let font = parse_font(&format!("{name} 14")).unwrap();
            assert_eq!(font, TerminalFont::from_preferences(&Default::default()));
            assert_eq!(font.stack(), TERMINAL_FAMILY);
        }
        for bad in [
            "", "14", " 14", "A 7", "A 33", "A 14.5", "A,B 12", "A\nB 13", "'A' 17",
        ] {
            assert!(parse_font(bad).is_none(), "{bad:?}");
        }
    }
}
