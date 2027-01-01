use std::thread;
use std::time::Duration;

use regex::bytes::Regex;

use crate::pty::{Key, TestEnv, contains_bytes};

const SMOKE_THEME: &str = r##"{
  "name": "Smoke",
  "author": "t",
  "themes": [
    {
      "name": "DarkSmoke",
      "appearance": "dark",
      "style": { "editor.background": "#101112", "text": "#ddeeff" }
    },
    {
      "name": "LightSmoke",
      "appearance": "light",
      "style": { "editor.background": "#f1f2f3", "text": "#111213" }
    }
  ]
}"##;

const SYSTEM_SETTINGS: &str = r#"{
  "helix_mode": true,
  "enable_language_server": false,
  "theme": { "mode": "system", "light": "LightSmoke", "dark": "DarkSmoke" }
}"#;

const LIGHT_BG: (u8, u8, u8) = (0xf1, 0xf2, 0xf3);
const DARK_BG: (u8, u8, u8) = (0x10, 0x11, 0x12);
const ONE_LIGHT_BG: (u8, u8, u8) = (0xfa, 0xfa, 0xfa);

fn setup_light_env(settings: &str) -> TestEnv {
    let env = TestEnv::new();
    env.write_theme("smoke", SMOKE_THEME);
    env.write_settings(settings);
    env.write_file("main.rs", "fn main() {}\n");
    env.git_init();
    env
}

#[test]
fn colorfgbg_selects_light_and_dark_themes() {
    let env = setup_light_env(SYSTEM_SETTINGS);

    // Light terminal via COLORFGBG picks the light system theme.
    {
        let app = env.app().env("COLORFGBG", "0;15").arg("main.rs").spawn();
        app.expect("NORMAL | main.rs", "opens with COLORFGBG light");
        app.expect_bg_color(LIGHT_BG, "picks light theme on light terminal");
    }

    // Dark terminal via COLORFGBG picks the dark system theme.
    {
        let app = env.app().env("COLORFGBG", "15;0").arg("main.rs").spawn();
        app.expect("NORMAL | main.rs", "opens with COLORFGBG dark");
        app.expect_bg_color(DARK_BG, "picks dark theme on dark terminal");
    }

    // Omitted "theme" (Zed default mode=system) uses One Light on light terminals.
    env.write_settings(r#"{ "helix_mode": true, "enable_language_server": false }"#);
    {
        let app = env.app().env("COLORFGBG", "0;15").arg("main.rs").spawn();
        app.expect(
            "NORMAL | main.rs",
            "opens with default theme on light terminal",
        );
        app.expect_bg_color(
            ONE_LIGHT_BG,
            "default system theme uses One Light on light terminal",
        );
    }

    // Explicit dark theme stays dark even on a light terminal.
    env.write_settings(
        r#"{ "helix_mode": true, "enable_language_server": false, "theme": "DarkSmoke" }"#,
    );
    {
        let app = env.app().env("COLORFGBG", "0;15").arg("main.rs").spawn();
        app.expect("NORMAL | main.rs", "opens with explicit dark theme");
        app.expect_bg_color(
            DARK_BG,
            "explicit dark theme is respected on light terminal",
        );
    }
}

fn check_osc11_reply(delay: Duration, reply: &[u8], expected_bg: (u8, u8, u8), label: &str) {
    let env = setup_light_env(SYSTEM_SETTINGS);
    env.write_file("hello.txt", "hello world\n");

    let mut app = env.app().arg("hello.txt").spawn();
    app.expect_raw(b"\x1b]11;?", "paned sends OSC 11 query");
    if !delay.is_zero() {
        thread::sleep(delay);
    }
    app.send_bytes(reply);

    app.expect_bg_color(expected_bg, label);
    // Give any stray keystrokes a moment to render before verifying nothing leaked.
    thread::sleep(Duration::from_millis(250));

    let raw = app.raw_output();
    assert!(
        !contains_bytes(&raw, b"\x1b[?996n"),
        "FAILED ({label}): paned must not send CSI ? 996 n"
    );

    // In everything that was drawn, as a leaked key can be gone again by now.
    let escapes =
        Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap();
    let drawn = String::from_utf8_lossy(&escapes.replace_all(&raw, &b""[..])).into_owned();
    for leaked in ["gello world", "/3434", ":fdfd", ":fcfc", "11;rgb", "INSERT"] {
        assert!(
            !drawn.contains(leaked),
            "FAILED ({label}): late OSC 11 reply leaked ({leaked:?})\n{}",
            app.screen_text()
        );
    }
    let screen = app.screen_text();
    assert!(
        screen.contains("hello world"),
        "FAILED ({label}): expected untouched 'hello world'\n{screen}"
    );

    app.send_keys(&[Key::Char(':'), Key::Char('q'), Key::Char('!'), Key::Enter]);
    app.wait_exit(Duration::from_secs(3));
}

#[test]
fn osc11_immediate_light_reply() {
    check_osc11_reply(
        Duration::ZERO,
        b"\x1b]11;rgb:fdfd/f6f6/e3e3\x07\x1b[?62;c",
        LIGHT_BG,
        "OSC 11 light response selects light theme",
    );
}

#[test]
fn osc11_late_light_reply_filtered() {
    check_osc11_reply(
        Duration::from_millis(300),
        b"\x1b]11;rgb:fcfc/f6f6/e3e3\x07\x1b[?62;c",
        LIGHT_BG,
        "late OSC 11 light reply with hex c (300ms) is filtered and applies light theme",
    );
}

#[test]
fn osc11_late_dark_reply_filtered() {
    check_osc11_reply(
        Duration::from_millis(300),
        b"\x1b]11;rgb:2828/2c2c/3434\x07\x1b[?62;c",
        DARK_BG,
        "late OSC 11 dark reply with hex c (300ms) is filtered without editing",
    );
}
