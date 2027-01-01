use std::path::Path;

use anyhow::{Result, bail};
use util::paths::{PathMatcher, PathStyle};

/// Which changed files someone wants on a page, such as `src/ !*.lock`.
#[derive(Clone, Default)]
pub struct Only {
    pub text: String,
    /// None for all of them.
    shown: Option<PathMatcher>,
    hidden: PathMatcher,
}

impl Only {
    pub fn parse(text: &str) -> Result<Self> {
        let words = text.split_whitespace().collect::<Vec<_>>();
        let (hidden, shown) = words
            .iter()
            .partition::<Vec<&str>, _>(|word| word.starts_with('!'));
        let hidden = hidden.iter().map(|word| &word[1..]).collect::<Vec<_>>();
        if hidden.contains(&"") {
            bail!("no path after the !");
        }
        let matcher = |globs: Vec<&str>| PathMatcher::new(globs, PathStyle::local());
        Ok(Self {
            text: words.join(" "),
            shown: (!shown.is_empty()).then(|| matcher(shown)).transpose()?,
            hidden: matcher(hidden)?,
        })
    }

    pub fn shows(&self, path: &Path) -> bool {
        let wanted = |shown: &PathMatcher| shown.is_match_std_path(path);
        self.shown.as_ref().is_none_or(wanted) && !self.hidden.is_match_std_path(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_paths() {
        for (only, path, shows) in [
            ("", "src/a.rs", true),
            ("src/", "src/app/a.rs", true),
            ("src", "src/app/a.rs", true),
            ("src/", "src2/a.rs", false),
            ("*.rs", "src/app/a.rs", true),
            ("*.rs", "a.txt", false),
            ("a.rs docs/", "docs/b.md", true),
            ("Cargo.lock", "crates/a/Cargo.lock", true),
            ("!*.lock", "crates/a/Cargo.lock", false),
            ("!*.lock  !tests/", "src/a.rs", true),
            ("!*.lock !tests/", "tests/a.rs", false),
            ("src/ !*.md", "src/a.md", false),
            ("src/ !*.md", "README.txt", false),
        ] {
            let filter = Only::parse(only).unwrap();
            assert_eq!(filter.shows(Path::new(path)), shows, "{only}: {path}");
        }
        for only in ["!", "src/ !", "[a", "!{a"] {
            assert!(Only::parse(only).is_err(), "{only}");
        }
    }
}
