use editor::Editor;
use gpui::{App, Global, Window};

/// Which keys Zed's settings ask for.
#[derive(Clone, Copy, PartialEq)]
pub enum Keys {
    Plain,
    Vim,
    Helix,
}

impl Global for Keys {}

impl Keys {
    /// What to press for something that is `space m`, `:q` or enter in vim mode.
    pub fn name(key: &str, cx: &App) -> String {
        if *cx.global::<Self>() != Self::Plain {
            return key.into();
        }
        match key {
            ":w" => "ctrl-s".into(),
            ":q" => "ctrl-q".into(),
            "enter" => "alt-enter".into(),
            // herdr has its own use for alt-k, alt-d and alt-/.
            "space k" => "alt-i".into(),
            "space d" => "f8".into(),
            "space /" => "alt-p".into(),
            _ => match key.strip_prefix("space ") {
                Some(letter) => format!("alt-{letter}"),
                None => key.replacen(':', "ctrl-g ", 1),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Normal,
    Insert,
    Replace,
    Visual,
    HelixNormal,
    HelixSelect,
    Operator,
    Waiting,
    Literal,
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

    pub fn is_typing(self) -> bool {
        matches!(self, Self::Insert | Self::Off)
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
            Self::Off => "",
        }
    }
}
