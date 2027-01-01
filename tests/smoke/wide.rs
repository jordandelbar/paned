use crate::pty::TestEnv;

/// Wide characters take two cells, while Zed's editor scrolls as if they took one.
#[test]
fn wide_chars_scrolling_and_clicks() {
    let env = TestEnv::new();
    env.write_settings(r#"{ "vim_mode": true, "enable_language_server": false }"#);
    let wide_100 = "日".repeat(100);
    let wide_21 = "日".repeat(21);
    let narrow_230 = "x".repeat(230);
    let content = format!(
        "let a = \"{wide_100}\"; // end\nlet b = \"{narrow_230}\"; // tail\nshort\n{wide_21}abc\n"
    );
    env.write_file("wide.rs", &content);
    env.git_init();

    let mut app = env.app().size(50, 12).arg("wide.rs").spawn();
    app.expect("wide.rs | 1:1", "opens");
    app.expect_cursor(6, 0, "the cursor starts after the line numbers");

    // The text has 44 cells: 21 wide characters fill 42 of them, and a narrow one still fits.
    app.expect(&format!("{wide_21}ab"), "a line ends at the edge");
    app.expect_not("abc", "and not after it");

    app.type_text("$");
    app.expect("日\"; // end", "the end of a long wide line shows");
    app.expect_cursor(49, 0, "with the cursor on it");

    app.type_text("F日");
    app.expect_cursor(48, 0, "moving back keeps the cursor in view");

    app.click(40, 0);
    app.expect_cursor(48, 0, "a click goes to a character");

    app.type_text("rX");
    app.expect("日X", "which is the one that changes");
    assert!(
        app.row_text(0).contains("日X"),
        "expected '日X' on first row, got: {:?}",
        app.row_text(0)
    );

    app.type_text("u");
    app.type_text("0");
    app.expect_cursor(6, 0, "back at the start");
    app.expect("let a = \"日", "which shows again");

    app.type_text("$");
    app.expect_cursor(49, 0, "and at the end");

    app.click(30, 1);
    app.type_text("rY");
    app.expect("xYx", "a click on a narrow line below works too");
    app.expect_cursor(30, 1, "in the cell that was clicked");

    app.type_text("u");
    app.type_text("gg0");
    app.expect_cursor(6, 0, "back at the start");

    app.type_text("j$");
    app.expect("x\"; // tail", "a long narrow line shows its end");
    app.expect_cursor(48, 1, "with the cursor on it");
}
