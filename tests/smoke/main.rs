mod light;
mod preview;
mod pty;
mod wide;
mod word_diff;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

fn run_smoke(script: &str) {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let script_path = manifest_dir.join("tests").join(script);
    let output = Command::new("bash")
        .arg(&script_path)
        .env("BINARY", pty::paned_binary())
        .output()
        .unwrap_or_else(|err| panic!("failed to run {}: {err}", script_path.display()));

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stdout.is_empty() {
        print!("{stdout}");
    }
    if !stderr.is_empty() {
        eprint!("{stderr}");
    }
    assert!(
        output.status.success(),
        "{script} failed with {}",
        output.status
    );
}

macro_rules! smoke_tests {
    ($( $name:ident => $script:literal ),* $(,)?) => {
        const REGISTERED: &[&str] = &[$( $script ),*];

        $(
            #[test]
            fn $name() {
                run_smoke($script);
            }
        )*
    };
}

smoke_tests! {
    agents => "smoke-agents.sh",
    close => "smoke-close.sh",
    commands => "smoke-commands.sh",
    comment_discussion => "smoke-comment-discussion.sh",
    comments => "smoke-comments.sh",
    comments_layout => "smoke-comments-layout.sh",
    comments_selection => "smoke-comments-selection.sh",
    config => "smoke-config.sh",
    diff_viewer => "smoke-diff-viewer.sh",
    discussion_restart => "smoke-discussion-restart.sh",
    discussion_restart_edits => "smoke-discussion-restart-edits.sh",
    discussions => "smoke-discussions.sh",
    edit => "smoke-edit.sh",
    ext => "smoke-ext.sh",
    follow => "smoke-follow.sh",
    follow_stop => "smoke-follow-stop.sh",
    git => "smoke-git.sh",
    helix => "smoke-helix.sh",
    hints => "smoke-hints.sh",
    hunks => "smoke-hunks.sh",
    identity => "smoke-identity.sh",
    identity_edits => "smoke-identity-edits.sh",
    keymap => "smoke-keymap.sh",
    lsp => "smoke-lsp.sh",
    mouse => "smoke-mouse.sh",
    overview => "smoke-overview.sh",
    overview_comments => "smoke-overview-comments.sh",
    overview_edit => "smoke-overview-edit.sh",
    overview_live => "smoke-overview-live.sh",
    plain => "smoke-plain.sh",
    project_replace => "smoke-project-replace.sh",
    project_replace_edge => "smoke-project-replace-edge.sh",
    project_search => "smoke-project-search.sh",
    project_search_vim => "smoke-project-search-vim.sh",
    questions => "smoke-questions.sh",
    retarget => "smoke-retarget.sh",
    search_case => "smoke-search-case.sh",
    session => "smoke-session.sh",
    session_migration => "smoke-session-migration.sh",
    session_storage => "smoke-session-storage.sh",
    shared_file => "smoke-shared-file.sh",
    since => "smoke-since.sh",
    tmux => "smoke-tmux.sh",
    trust => "smoke-trust.sh",
    trust_boundaries => "smoke-trust-boundaries.sh",
    unsaved => "smoke-unsaved.sh",
    vim => "smoke-vim.sh",
    wrap => "smoke-wrap.sh",
}

#[test]
fn all_smoke_scripts_registered() {
    let tests_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let on_disk: BTreeSet<String> = fs::read_dir(&tests_dir)
        .expect("read tests/")
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let is_smoke =
                (name == "smoke.sh" || name.starts_with("smoke-")) && name.ends_with(".sh");
            (is_smoke && name != "smoke-lib.sh").then_some(name)
        })
        .collect();
    let registered: BTreeSet<String> = REGISTERED.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(
        on_disk, registered,
        "tests/smoke*.sh scripts and tests/smoke/main.rs registrations are out of sync"
    );
}
