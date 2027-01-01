use anyhow::{Result, bail};

use crate::features::substitute::{self, Substitute};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Save {
    Current,
    /// Also when it changed on disk.
    Overwrite,
    All,
    CurrentThenQuit,
    AllThenQuit,
}

/// What someone typed after a colon.
#[derive(Debug, PartialEq)]
pub enum Command<'a> {
    Nothing,
    Save(Save),
    Close {
        discard: bool,
    },
    Quit {
        discard: bool,
    },
    Archived,
    Resolve,
    /// Deletes the discussions here.
    Forget {
        /// Also when one is still open.
        open: bool,
    },
    Trust,
    Untrust,
    Edit(&'a str),
    /// The changed files to show on the page, or nothing for all of them.
    Only(&'a str),
    Reload {
        discard: bool,
    },
    GoToLine(u32),
    Substitute(Substitute),
}

/// A command that takes a path, which may still be empty.
pub struct Edit<'a> {
    /// Everything in front of the path.
    pub before: &'a str,
    pub path: &'a str,
    discard: bool,
}

impl<'a> Edit<'a> {
    pub fn parse(text: &'a str) -> Option<Self> {
        let typed = text.trim_start();
        let (word, rest) = typed.split_at(typed.find(char::is_whitespace).unwrap_or(typed.len()));
        let name = word.strip_suffix('!').unwrap_or(word);
        let path = rest.trim_start();
        ["e", "edit", "o", "open"].contains(&name).then(|| Self {
            before: &text[..text.len() - path.len()],
            path,
            discard: name != word,
        })
    }
}

impl<'a> Command<'a> {
    pub fn parse(text: &'a str) -> Result<Self> {
        if let Some(substitute) = substitute::parse(text) {
            return substitute.map(Self::Substitute);
        }
        let text = text.trim();
        if let Some(edit) = Edit::parse(text) {
            return Ok(match edit {
                Edit {
                    path: "", discard, ..
                } => Self::Reload { discard },
                Edit { path, .. } => Self::Edit(path),
            });
        }
        if let Some(only) = text.strip_prefix("only")
            && (only.is_empty() || only.starts_with(char::is_whitespace))
        {
            return Ok(Self::Only(only.trim_start()));
        }
        Ok(match text {
            "" => Self::Nothing,
            "w" => Self::Save(Save::Current),
            "w!" => Self::Save(Save::Overwrite),
            "wa" => Self::Save(Save::All),
            "wq" | "x" => Self::Save(Save::CurrentThenQuit),
            "wqa" | "xa" => Self::Save(Save::AllThenQuit),
            "bc" => Self::Close { discard: false },
            "bc!" => Self::Close { discard: true },
            "q" | "qa" => Self::Quit { discard: false },
            "q!" | "qa!" => Self::Quit { discard: true },
            "archived" => Self::Archived,
            "resolve" => Self::Resolve,
            "forget" => Self::Forget { open: false },
            "forget!" => Self::Forget { open: true },
            "trust" => Self::Trust,
            "untrust" => Self::Untrust,
            _ => match text.parse() {
                Ok(line) => Self::GoToLine(line),
                Err(_) => bail!("not a paned command: {text}"),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commands() {
        for (text, command) in [
            ("  ", Command::Nothing),
            (" w ", Command::Save(Save::Current)),
            ("xa", Command::Save(Save::AllThenQuit)),
            ("q!", Command::Quit { discard: true }),
            ("12", Command::GoToLine(12)),
            ("e", Command::Reload { discard: false }),
            ("open! ", Command::Reload { discard: true }),
            ("o  a file.txt ", Command::Edit("a file.txt")),
            ("e! a", Command::Edit("a")),
            ("only", Command::Only("")),
            ("only  src/ !*.lock ", Command::Only("src/ !*.lock")),
        ] {
            assert_eq!(Command::parse(text).unwrap(), command, "{text}");
        }
        assert!(matches!(
            Command::parse("%s/a/b/g"),
            Ok(Command::Substitute(_))
        ));
        for text in ["edits a", "w a", "e!!", "s/a", "-1", "onlysrc"] {
            assert!(Command::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn splits_what_a_path_can_complete() {
        let split = |text| Edit::parse(text).map(|edit| (edit.before, edit.path));
        assert_eq!(split(" e!  src/a"), Some((" e!  ", "src/a")));
        assert_eq!(split("open "), Some(("open ", "")));
        assert_eq!(split("e"), Some(("e", "")));
        assert_eq!(split("w a"), None);
    }
}
