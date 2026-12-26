//! Applies the user's Zed settings and themes, with the few overrides a terminal needs.

use std::path::{Path, PathBuf};

use anyhow::Result;
use gpui::{App, UpdateGlobal as _};
use serde_json::{Value, json};
use settings::SettingsStore;
use theme::{ActiveTheme as _, ThemeRegistry};

/// Loads settings and themes, returning whether helix mode is on and any problem worth showing.
pub fn init(cell_height: f32, cx: &mut App) -> Result<(bool, String)> {
    let mut notice = String::new();
    let mut user = match read_settings(paths::settings_file()) {
        Ok(user) => user,
        Err(error) => {
            notice = format!("Zed settings ignored: {error:#}");
            json!({})
        }
    };
    // Vim is the fallback, as quitting and saving need a modal editor's `:` prompt.
    let helix = user["helix_mode"] == json!(true);
    merge(&mut user, overrides(helix, cell_height));
    // ponytail: "system" means dark, as a headless window cannot see the desktop's preference; ask
    // the terminal for its background colour (OSC 11) if light terminals matter.
    if user["theme"]["mode"] == json!("system") {
        user["theme"]["mode"] = json!("dark");
    }

    let store = SettingsStore::new(cx, &settings::default_settings());
    cx.set_global(store);
    let user_text = user.to_string();
    let applied = SettingsStore::update_global(cx, |store, cx| {
        store.set_user_settings(&user_text, cx).result()
    });
    if let Err(error) = applied {
        notice = format!("Zed settings: {error:#}");
    }

    theme_settings::init(theme::LoadThemes::All(Box::new(assets::Assets)), cx);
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
    let wanted = match theme["mode"].as_str() {
        Some(mode) => theme[mode].as_str(),
        None => theme.as_str(),
    };
    if let Some(wanted) = wanted
        && cx.theme().name != wanted
    {
        notice = format!("theme not found: {wanted}");
    }
    Ok((helix, notice))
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

fn overrides(helix: bool, cell_height: f32) -> Value {
    json!({
        "vim_mode": !helix,
        "helix_mode": helix,
        // One terminal cell per glyph.
        "buffer_font_size": cell_height,
        "buffer_line_height": { "custom": 1.0 },
        "cursor_blink": false,
        "telemetry": { "diagnostics": false, "metrics": false },
        // The system clipboard is unreachable from a headless window, so yanks stay in registers.
        "vim": { "use_system_clipboard": "never" }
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
    fn overrides_keep_unrelated_user_settings() {
        let mut user = json!({ "theme": "X", "helix_mode": true, "vim": { "gdefault": true } });
        merge(&mut user, overrides(false, 10.));
        assert_eq!(user["theme"], "X");
        assert_eq!(user["helix_mode"], false);
        assert_eq!(user["vim"]["gdefault"], true);
        assert_eq!(user["vim"]["use_system_clipboard"], "never");
    }
}
