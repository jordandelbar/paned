use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::{Context as _, Result};
use gpui::{
    App, KeyBinding, KeyBindingContextPredicate, KeyContext, UpdateGlobal as _, WindowAppearance,
};
use serde_json::{Value, json};
use settings::{KeymapFile, KeymapFileLoadResult, SettingsStore};
use theme::{ActiveTheme as _, ThemeRegistry};

use super::mode::Keys;

#[derive(PartialEq)]
pub struct Files([Option<String>; 2]);

impl Files {
    pub fn read() -> Self {
        Self(
            [paths::settings_file(), paths::keymap_file()]
                .map(|path| std::fs::read_to_string(path).ok()),
        )
    }
}

pub fn init(cx: &mut App) {
    let store = SettingsStore::new(cx, &settings::default_settings());
    cx.set_global(store);
    theme_settings::init(theme::LoadThemes::All(Box::new(assets::Assets)), cx);
}

pub fn apply(mut user: Value, cell_height: f32, cx: &mut App) -> (Keys, String) {
    let mut notice = String::new();
    let keys = if user["helix_mode"] == json!(true) {
        Keys::Helix
    } else if user["vim_mode"] == json!(true) {
        Keys::Vim
    } else {
        Keys::Plain
    };
    merge(&mut user, overrides(keys, cell_height));
    let mut with_defaults = defaults();
    merge(&mut with_defaults, user);
    let user = with_defaults;

    let user_text = user.to_string();
    let applied = SettingsStore::update_global(cx, |store, cx| {
        store.set_user_settings(&user_text, cx).result()
    });
    if let Err(error) = applied {
        notice = format!("Zed settings: {error:#}");
    }

    let registry = ThemeRegistry::global(cx);
    for path in theme_files() {
        let loaded = std::fs::read(&path)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| theme_settings::load_user_theme(&registry, &bytes));
        if let Err(error) = loaded {
            notice = format!("theme {}: {error:#}", path.display());
        }
    }
    theme_settings::reload_theme(cx);
    let theme = &user["theme"];
    let mode = match theme["mode"].as_str() {
        Some("system") => match cx.window_appearance() {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Some("light"),
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Some("dark"),
        },
        other => other,
    };
    let wanted = match mode {
        Some(mode) => theme[mode].as_str(),
        None => theme.as_str(),
    };
    if let Some(wanted) = wanted
        && cx.theme().name != wanted
    {
        notice = format!("theme not found: {wanted}");
    }
    (keys, notice)
}

pub fn settings() -> Result<Value> {
    read_settings(paths::settings_file())
}

fn read_settings(path: &Path) -> Result<Value> {
    if !path.exists() {
        return Ok(json!({}));
    }
    let text = std::fs::read_to_string(path)?;
    let value: Value = settings::parse_json_with_comments(&text)?;
    anyhow::ensure!(value.is_object(), "not a JSON object");
    Ok(value)
}

/// The program that shows markdown and its arguments, from `paned.markdown_viewer` in the settings of
/// the project, if there is one to look at, or else in the user's own.
pub fn markdown_viewer(project: Option<&Path>) -> Result<(String, Vec<String>)> {
    let project = project.map(|root| root.join(".zed/settings.json"));
    for path in project
        .as_deref()
        .into_iter()
        .chain([&**paths::settings_file()])
    {
        let settings = read_settings(path).with_context(|| path.display().to_string())?;
        let viewer = &settings["paned"]["markdown_viewer"];
        if !viewer.is_null() {
            return parse_command(viewer).with_context(|| {
                format!(
                    r#"paned.markdown_viewer has to be a list such as ["glow", "-p"], not {viewer}"#
                )
            });
        }
    }
    Ok(("mdd".into(), Vec::new()))
}

fn parse_command(value: &Value) -> Option<(String, Vec<String>)> {
    let words = value.as_array()?.iter();
    let mut words = words.map(|word| word.as_str().map(String::from));
    let program = words.next()??;
    Some((program, words.collect::<Option<_>>()?))
}

fn defaults() -> Value {
    // On its own, rust-analyzer only looks for functions where no type matches.
    let options = json!({ "workspace": { "symbol": { "search": { "kind": "all_symbols" } } } });
    json!({ "lsp": { "rust-analyzer": { "initialization_options": options } } })
}

/// Some are for parts of Zed that are not in here, and are left out.
pub fn keymap(cx: &App) -> Result<Vec<KeyBinding>> {
    let path = paths::keymap_file();
    if !path.exists() {
        return Ok(Vec::new());
    }
    match KeymapFile::load(&std::fs::read_to_string(path)?, cx) {
        KeymapFileLoadResult::Success { key_bindings }
        | KeymapFileLoadResult::SomeFailedToLoad { key_bindings, .. } => Ok(key_bindings),
        KeymapFileLoadResult::JsonParseFailure { error } => Err(error),
    }
}

/// In Helix mode `]` and `[` are commands that wait for one more key, and Zed has contexts for that
/// key. A binding such as `] d` would make them wait for a longer shortcut instead, and so break
/// `] g` and all the others.
pub fn after_brackets(binding: KeyBinding, cx: &App) -> KeyBinding {
    let os = cx.platform_info().os;
    let keys = binding.keystrokes();
    let (Some(first), rest @ [_, ..]) = (keys.first(), keys.get(1..).unwrap_or_default()) else {
        return binding;
    };
    let context = match first.inner().unparse(os).as_str() {
        "]" => "vim_operator == helix_next",
        "[" => "vim_operator == helix_previous",
        _ => return binding,
    };
    let applies = ["helix_normal", "helix_select"].iter().any(|mode| {
        let mut editor = KeyContext::new_with_defaults(os);
        editor.add("Editor");
        editor.set("mode", "full");
        editor.set("vim_mode", *mode);
        let predicate = binding.predicate();
        predicate.is_none_or(|predicate| predicate.depth_of(&[editor]).is_some())
    });
    if !applies {
        return binding;
    }
    let rest = rest.iter().map(|key| key.inner().unparse(os));
    let rest = rest.collect::<Vec<_>>().join(" ");
    let action = binding.action().boxed_clone();
    let predicate = KeyBindingContextPredicate::parse(context).ok().map(Rc::new);
    KeyBinding::load(&rest, action, predicate, false, binding.action_input(), cx).unwrap_or(binding)
}

fn overrides(keys: Keys, cell_height: f32) -> Value {
    json!({
        "vim_mode": keys == Keys::Vim,
        "helix_mode": keys == Keys::Helix,
        // One terminal cell per glyph.
        "buffer_font_size": cell_height,
        "buffer_line_height": { "custom": 1.0 },
        "cursor_blink": false,
        "telemetry": { "diagnostics": false, "metrics": false }
    })
}

fn merge(base: &mut Value, overrides: Value) {
    match (base, overrides) {
        (Value::Object(base), Value::Object(overrides)) => {
            for (key, value) in overrides {
                merge(base.entry(key).or_insert(Value::Null), value);
            }
        }
        (base, value) => *base = value,
    }
}

/// Themes from installed extensions, then the user's own, which win when names collide.
fn theme_files() -> Vec<PathBuf> {
    let list = |dir: &Path| -> Vec<PathBuf> {
        let mut paths = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .collect::<Vec<_>>();
        paths.sort();
        paths
    };
    list(&paths::extensions_dir().join("installed"))
        .iter()
        .flat_map(|extension| list(&extension.join("themes")))
        .chain(list(paths::themes_dir()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_command() {
        let parsed = parse_command(&json!(["glow", "-p"]));
        assert_eq!(parsed, Some(("glow".into(), vec!["-p".into()])));
        for wrong in [json!("glow -p"), json!([]), json!(["glow", 1])] {
            assert_eq!(parse_command(&wrong), None, "{wrong}");
        }
    }

    #[test]
    fn overrides_keep_unrelated_user_settings() {
        let mut user = json!({ "theme": "X", "helix_mode": true, "vim": { "gdefault": true } });
        merge(&mut user, overrides(Keys::Vim, 10.));
        assert_eq!(user["theme"], "X");
        assert_eq!(user["helix_mode"], false);
        assert_eq!(user["vim"]["gdefault"], true);
    }
}
