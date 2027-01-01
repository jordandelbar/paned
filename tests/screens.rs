use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn paned_binary() -> PathBuf {
    std::env::var_os("BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_paned")))
}

fn run_screen_group(group: &str) {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let script_path = manifest_dir.join("tests").join("screens.sh");
    let output = Command::new("bash")
        .arg(&script_path)
        .args(["compare", group])
        .env("BINARY", paned_binary())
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
        "screens.sh compare {group} failed with {}",
        output.status
    );
}

macro_rules! screen_tests {
    ($( $name:ident => $group:literal ),* $(,)?) => {
        const REGISTERED: &[&str] = &[$( $group ),*];

        $(
            #[test]
            fn $name() {
                run_screen_group($group);
            }
        )*
    };
}

screen_tests! {
    boxes_narrow => "boxes-narrow",
    boxes_wide => "boxes-wide",
    edit => "edit",
    follow => "follow",
    lists_narrow => "lists-narrow",
    lists_wide => "lists-wide",
    lsp => "lsp",
    vim => "vim",
    welcome => "welcome",
}

#[test]
fn all_reference_screens_covered() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let script =
        fs::read_to_string(manifest_dir.join("tests/screens.sh")).expect("read tests/screens.sh");
    let mut expected = BTreeSet::new();
    let mut current_group = "";
    for line in script.lines() {
        let trimmed = line.trim();
        if let Some(group) = trimmed.strip_suffix(')')
            && !group.contains(' ')
            && !group.starts_with('*')
            && !group.starts_with('$')
        {
            current_group = group;
        }
        let mut rest = trimmed;
        while let Some(idx) = rest.find("shot ") {
            let after = &rest[idx + 5..];
            let name = after.split_whitespace().next().unwrap_or("");
            if !name.is_empty() && !name.starts_with('$') && !name.starts_with('<') {
                // Only groups that run count, so a screen of any other is reported.
                for group in REGISTERED {
                    if *group == current_group {
                        expected.insert(format!("{name}.ansi"));
                    } else if let Some(prefix) = current_group.strip_suffix('*')
                        && let Some(size) = group.strip_prefix(prefix)
                    {
                        expected.insert(format!("{name}-{size}.ansi"));
                    }
                }
            }
            rest = after;
        }
    }

    let on_disk: BTreeSet<String> = fs::read_dir(manifest_dir.join("tests/screens"))
        .expect("read tests/screens/")
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            name.ends_with(".ansi").then_some(name)
        })
        .collect();
    assert_eq!(
        on_disk, expected,
        "tests/screens/*.ansi files, tests/screens.sh shot calls and the groups in tests/screens.rs are out of sync"
    );
}
