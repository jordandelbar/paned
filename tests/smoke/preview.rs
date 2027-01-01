use crate::pty::{Key, PtySession, TestEnv};

/// Shows its name, its arguments and each key it gets, in the terminal mode that it finds.
const VIEWER: &str = r#"#!/usr/bin/env bash
trap 'echo interrupted' INT
echo "$@"
while true; do
  IFS= read -rsn1 key || continue
  [[ $key == q ]] && exit "${CODE:-0}"
  echo "key <$key>"
done
"#;

fn env() -> TestEnv {
    let env = TestEnv::new();
    env.write_settings(
        r#"{ "vim_mode": true, "enable_language_server": false,
             "paned": { "markdown_viewer": ["bash", "viewer.sh", "from-user"] } }"#,
    );
    env.write_file("viewer.sh", VIEWER);
    env.write_file("notes.md", "# Notes\n\nsecond\n");
    env.write_file("main.rs", "fn main() {}\n");
    env.git_init();
    env
}

fn preview(app: &mut PtySession) {
    app.send_keys(&[Key::Space, Key::Char('v')]);
}

#[test]
fn preview_gets_the_terminal_and_gives_it_back() {
    let env = env();
    let mut app = env.app().arg("notes.md").spawn();
    app.expect("NORMAL | notes.md | 1:1", "opens");
    app.send_keys(&[Key::Char('j'), Key::Char('j')]);
    app.expect("notes.md | 3:1", "moves");
    for _ in 0..2 {
        preview(&mut app);
        app.expect("from-user /", "starts the viewer from the settings");
        app.expect("/project/notes.md", "passes the file");
        for key in ['d', 'd', 'x', 'i', 'k'] {
            app.send_keys(&[Key::Char(key)]);
            app.expect(&format!("key <{key}>"), "the viewer gets every key");
        }
        app.send_keys(&[Key::Ctrl('c')]);
        app.expect("interrupted", "ctrl-c is for the viewer");
        app.send_keys(&[Key::Char('q')]);
        app.expect("NORMAL | notes.md | 3:1", "comes back to the same place");
        app.expect("# Notes", "with the text as it was");
    }
    app.send_keys(&[Key::Char('k')]);
    app.expect("notes.md | 2:1", "keys work again");
}

#[test]
fn preview_says_why_it_cannot_start() {
    let env = env();
    let mut app = env.app().arg("notes.md").spawn();
    app.expect("NORMAL | notes.md | 1:1", "opens");
    app.send_keys(&[Key::Char('x')]);
    preview(&mut app);
    app.expect("save it first (:w)", "does not show an old version");
    app.type_text(":w\r");
    app.expect("| saved", "saves");
    env.write_settings(
        r#"{ "vim_mode": true, "enable_language_server": false,
             "paned": { "markdown_viewer": ["no-such-viewer"] } }"#,
    );
    app.expect("new settings are in use", "reads the settings again");
    preview(&mut app);
    app.expect("no-such-viewer is not installed", "names what is missing");

    env.write_settings(
        r#"{ "vim_mode": true, "enable_language_server": false,
             "paned": { "markdown_viewer": ["sh", "-c", "echo no graphics >&2; exit 1"] } }"#,
    );
    app.expect("new settings are in use", "reads the settings once more");
    preview(&mut app);
    app.expect("| no graphics", "passes on what the viewer says");

    let mut app = env.app().arg("main.rs").spawn();
    app.expect("NORMAL | main.rs", "opens code");
    preview(&mut app);
    app.expect("only markdown has a preview", "leaves code alone");
}

#[test]
fn project_names_a_viewer_only_when_trusted() {
    let env = env();
    env.write_file(
        ".zed/settings.json",
        r#"{ "paned": { "markdown_viewer": ["bash", "viewer.sh", "from-project"] } }"#,
    );
    let mut app = env.app().restricted().arg("notes.md").spawn();
    app.expect("restricted (:trust)", "opens restricted");
    preview(&mut app);
    app.expect("from-user /", "ignores the project's viewer");
    app.send_keys(&[Key::Char('q')]);
    app.expect("NORMAL | notes.md", "comes back");
    app.type_text(":trust\r");
    app.expect("project trusted", "trusts");
    preview(&mut app);
    app.expect("from-project /", "uses the project's viewer");
}

#[test]
fn preview_without_modes_is_on_alt() {
    let env = env();
    env.write_settings(
        r#"{ "enable_language_server": false,
             "paned": { "markdown_viewer": ["bash", "viewer.sh", "from-user"] } }"#,
    );
    let mut app = env.app().arg("notes.md").spawn();
    app.expect("notes.md | 1:1", "opens");
    app.send_bytes(b"\x1bv");
    app.expect("from-user /", "starts the viewer");
    app.send_keys(&[Key::Char('q')]);
    app.expect("notes.md | 1:1", "comes back");
    app.expect("# Notes", "with the text as it was");
    app.type_text("x");
    app.expect("x# Notes", "typing works again");
    app.send_bytes(b"\x1bv");
    app.expect("save it first (ctrl-s)", "names the key for this mode");
}
