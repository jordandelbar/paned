use editor::actions::ToggleAllDiffHunks;
use gpui::KeyBinding;
use workspace::{DeploySearch, ToggleFileFinder};

use super::keys::{
    ArchiveDiscussion, Ask, Comment, Follow, PLAIN, PickBuffer, PickChange, PickCommit,
    PickProblem, PickProjectSymbol, PickSymbol, Preview, ResolveDiscussion, SendComments,
    ShowDiscussions, ShowOverview, ShowProblem,
};

const NORMAL: &str = "Editor && (vim_mode == normal || vim_mode == helix_normal)";
const SELECTING: &str = "Editor && (vim_mode == normal || vim_mode == helix_normal || vim_mode == visual || vim_mode == helix_select)";

/// Something of paned's own: after space in vim and helix mode, and with alt in plain mode, where
/// space is just text.
pub struct Shortcut {
    keystroke: &'static str,
    /// Another key for plain mode, where herdr has its own use for the one with alt.
    pub plain: &'static [&'static str],
    pub hint: &'static str,
    bindings: fn() -> Vec<KeyBinding>,
}

macro_rules! shortcut {
    ($keystroke:literal, $context:ident, $hint:literal, $action:expr $(, $plain:literal)?) => {
        Shortcut {
            keystroke: $keystroke,
            plain: &[$($plain)?],
            hint: $hint,
            bindings: || {
                vec![
                    KeyBinding::new(concat!("space ", $keystroke), $action, Some($context)),
                    KeyBinding::new(concat!("alt-", $keystroke), $action, Some(PLAIN)),
                    $(KeyBinding::new($plain, $action, Some(PLAIN)),)?
                ]
            },
        }
    };
}

/// `--help` describes these too, which a test checks.
#[rustfmt::skip]
pub const SHORTCUTS: &[Shortcut] = &[
    shortcut!("q", SELECTING, "ask or follow up", Ask),
    shortcut!("shift-q", SELECTING, "resolve discussion", ResolveDiscussion),
    shortcut!("shift-a", SELECTING, "archive discussion", ArchiveDiscussion),
    shortcut!("t", NORMAL, "discussions on one page", ShowDiscussions),
    shortcut!("m", SELECTING, "comment for the agent", Comment),
    shortcut!("shift-m", SELECTING, "send the comments", SendComments),
    shortcut!("b", NORMAL, "switch file", PickBuffer),
    shortcut!("g", NORMAL, "changed files", PickChange),
    shortcut!("shift-g", NORMAL, "all changes on one page", ShowOverview),
    shortcut!("shift-l", NORMAL, "changes since a commit", PickCommit),
    shortcut!("d", NORMAL, "the full error", ShowProblem),
    shortcut!("f", NORMAL, "find a file", ToggleFileFinder::default()),
    shortcut!("/", NORMAL, "search the project", DeploySearch::default(), "alt-p"),
    shortcut!("s", NORMAL, "symbols in the file", PickSymbol),
    shortcut!("shift-s", NORMAL, "symbols in the project", PickProjectSymbol),
    shortcut!("e", NORMAL, "errors and warnings", PickProblem),
    shortcut!("v", NORMAL, "preview markdown", Preview),
    shortcut!("shift-f", NORMAL, "follow changes on disk", Follow),
    shortcut!("shift-d", NORMAL, "show or hide changes", ToggleAllDiffHunks),
];

impl Shortcut {
    pub fn bindings(&self) -> Vec<KeyBinding> {
        (self.bindings)()
    }

    /// As people write it: `M` instead of `shift-m`.
    pub fn key(&self) -> String {
        let shifted = self.keystroke.strip_prefix("shift-");
        shifted.map_or_else(|| self.keystroke.into(), str::to_uppercase)
    }

    pub fn is_for(&self, action: &str) -> bool {
        let bindings = self.bindings();
        bindings.iter().any(|it| it.action().name() == action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_has_every_shortcut() {
        let keys = SHORTCUTS.iter().map(Shortcut::key).collect::<Vec<_>>();
        for (index, key) in keys.iter().enumerate() {
            assert!(crate::USAGE.contains(&format!("space {key}")), "{key}");
            let mut plain = SHORTCUTS[index].plain.iter();
            assert!(plain.all(|key| crate::USAGE.contains(key)));
            assert!(!keys[..index].contains(key), "{key} has two meanings");
        }
    }
}
