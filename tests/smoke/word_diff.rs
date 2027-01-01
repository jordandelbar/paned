use std::time::Duration;

use vt100::Color;

use crate::pty::{Key, TestEnv};

const WORD_THEME: &str = r##"{
  "name": "WordDiff",
  "author": "t",
  "themes": [{
    "name": "WordDiff",
    "appearance": "dark",
    "style": {
      "editor.background": "#101112",
      "text": "#ddeeff",
      "created": "#00aa00",
      "deleted": "#aa0000",
      "version_control.word_added": "#00ff00ff",
      "version_control.word_deleted": "#ff0000ff"
    }
  }]
}"##;

const WORD_ADDED: Color = Color::Rgb(0, 255, 0);
const WORD_DELETED: Color = Color::Rgb(255, 0, 0);

fn setup_word_diff_env(word_diff_enabled: Option<bool>) -> TestEnv {
    let env = TestEnv::new();
    env.write_theme("word", WORD_THEME);
    let extra = match word_diff_enabled {
        Some(false) => r#", "word_diff_enabled": false"#,
        _ => "",
    };
    env.write_settings(&format!(
        r#"{{ "helix_mode": true, "theme": "WordDiff", "enable_language_server": false{extra} }}"#
    ));
    env.write_file(
        "main.rs",
        "fn main() {\n    let answer = old_value + 1;\n}\n",
    );
    env.git_init();
    env.git_commit_all();
    env.write_file(
        "main.rs",
        "fn main() {\n    let answer = new_value + 1;\n}\n",
    );
    env
}

#[test]
fn inline_and_overview_word_highlights() {
    let env = setup_word_diff_env(None);
    let mut app = env.app().arg("main.rs").spawn();

    app.expect("NORMAL | main.rs", "opens modified file");
    app.expect("▎", "loads git diff");
    app.send_keys(&[Key::Space, Key::Char('D')]);
    app.expect("old_value", "expands modified hunk inline");

    // Changed words get word_deleted / word_added backgrounds; unchanged text keeps row tint.
    let old_bgs = app.token_bgs("old_value", "old");
    assert!(
        old_bgs.iter().all(|&c| c == WORD_DELETED),
        "deleted word should have word_deleted bg, got {old_bgs:?}"
    );
    let unchanged_del_bgs = app.token_bgs("old_value", "answer");
    assert!(
        unchanged_del_bgs.iter().all(|&c| c != WORD_DELETED),
        "unchanged deleted text should keep row tint, got {unchanged_del_bgs:?}"
    );

    let new_bgs = app.token_bgs("new_value", "new");
    assert!(
        new_bgs.iter().all(|&c| c == WORD_ADDED),
        "added word should have word_added bg, got {new_bgs:?}"
    );
    let unchanged_add_bgs = app.token_bgs("new_value", "answer");
    assert!(
        unchanged_add_bgs.iter().all(|&c| c != WORD_ADDED),
        "unchanged added text should keep row tint, got {unchanged_add_bgs:?}"
    );

    // Overview page (`space G`) also highlights changed words.
    app.send_keys(&[Key::Space, Key::Char('G')]);
    app.expect("main.rs ─", "opens overview");
    app.expect("old_value", "overview shows deleted line");

    let ov_del = app.token_bgs("old_value", "old");
    assert!(
        ov_del.iter().all(|&c| c == WORD_DELETED),
        "overview should highlight deleted word, got {ov_del:?}"
    );
    let ov_add = app.token_bgs("new_value", "new");
    assert!(
        ov_add.iter().all(|&c| c == WORD_ADDED),
        "overview should highlight added word, got {ov_add:?}"
    );

    app.send_keys(&[Key::Char(':'), Key::Char('q'), Key::Char('!'), Key::Enter]);
    app.wait_exit(Duration::from_secs(3));
}

#[test]
fn word_diff_disabled_in_settings() {
    let env = setup_word_diff_env(Some(false));
    env.clear_state();
    let mut app = env.app().arg("main.rs").spawn();

    app.expect("NORMAL | main.rs", "opens with word_diff_enabled=false");
    app.expect("▎", "loads git diff with word diff off");
    app.send_keys(&[Key::Space, Key::Char('D')]);
    app.expect("old_value", "expands modified hunk with word diff off");

    let off_del = app.token_bgs("old_value", "old");
    assert!(
        off_del.iter().all(|&c| c != WORD_DELETED),
        "word_diff_enabled=false should disable deleted word highlight, got {off_del:?}"
    );
    let off_add = app.token_bgs("new_value", "new");
    assert!(
        off_add.iter().all(|&c| c != WORD_ADDED),
        "word_diff_enabled=false should disable added word highlight, got {off_add:?}"
    );

    app.send_keys(&[Key::Char(':'), Key::Char('q'), Key::Char('!'), Key::Enter]);
    app.wait_exit(Duration::from_secs(3));
}
