//! Zed's vim or helix mode, which it only tells by name.

use editor::Editor;
use gpui::{App, Window};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Normal,
    Insert,
    Replace,
    Visual,
    HelixNormal,
    HelixSelect,
    /// A command such as `d` needs a motion.
    Operator,
    /// A command such as `f`, or `]` in Helix, needs one more key.
    Waiting,
    Literal,
    /// Neither vim nor helix mode is on.
    Off,
}

impl Mode {
    pub fn of(editor: &Editor, window: &mut Window, cx: &mut App) -> Self {
        let context = editor.key_context(window, cx);
        match context.get("vim_mode").map(|name| name.as_ref()) {
            Some("normal") => Self::Normal,
            Some("insert") => Self::Insert,
            Some("replace") => Self::Replace,
            Some("visual") => Self::Visual,
            Some("helix_normal") => Self::HelixNormal,
            Some("helix_select") => Self::HelixSelect,
            Some("operator") => Self::Operator,
            Some("waiting") => Self::Waiting,
            Some("literal") => Self::Literal,
            _ => Self::Off,
        }
    }

    pub fn is_normal(self) -> bool {
        matches!(self, Self::Normal | Self::HelixNormal)
    }

    pub fn is_selecting(self) -> bool {
        matches!(self, Self::Visual | Self::HelixSelect)
    }

    pub fn is_helix(self) -> bool {
        matches!(self, Self::HelixNormal | Self::HelixSelect)
    }

    /// For the status line, where vim and helix need no telling apart.
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal | Self::HelixNormal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Replace => "REPLACE",
            Self::Visual => "VISUAL",
            Self::HelixSelect => "SELECT",
            Self::Operator => "OPERATOR",
            Self::Waiting => "WAITING",
            Self::Literal => "LITERAL",
            Self::Off => "NO VIM",
        }
    }
}
