use anyhow::Result;
use editor::{
    Direction,
    actions::{
        ConfirmCodeAction, FindAllReferences, GoToDeclaration, GoToDefinition, GoToDiagnostic,
        GoToHunk, GoToImplementation, GoToPreviousDiagnostic, GoToPreviousHunk, GoToTypeDefinition,
        Hover, OpenExcerpts, Rename, ToggleAllDiffHunks, ToggleCodeActions, ToggleComments,
        ToggleInlayHints, ToggleSelectedDiffHunks,
    },
};
use gpui::{
    Action, App, Context, InteractiveElement as _, IntoElement, KeyBinding, Keystroke, NoAction,
    ParentElement as _, Render, Styled as _, Window, div,
};
use settings::{KeybindSource, KeymapFile};
use workspace::{
    ActivateNextItem, ActivatePreviousItem, CloseActiveItem, DeploySearch, ToggleFileFinder,
};

use super::{Root, commands::Save};
use crate::{
    features::navigation::Goto,
    zed::{config, mode::Keys},
};

gpui::actions!(
    paned,
    [
        PickBuffer,
        PickChange,
        ShowOverview,
        PickProblem,
        PickSymbol,
        PickProjectSymbol,
        ShowProblem,
        Comment,
        SendComments,
        Follow,
        Quit,
        Find,
        FindNext,
        FindPrevious,
        Replace,
        EnterCommand
    ]
);

impl Render for Root {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .key_context("Workspace")
            .on_action(cx.listener(|this, _: &workspace::Save, window, cx| {
                this.save(Save::default(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleFileFinder, _, cx| this.open_picker(cx)))
            // Captured before the editor sees them: its own handlers need a workspace.
            .capture_action(cx.listener(|this, _: &GoToDefinition, _, cx| {
                cx.stop_propagation();
                this.go_to(Goto::Definition, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToDeclaration, _, cx| {
                cx.stop_propagation();
                this.go_to(Goto::Declaration, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToTypeDefinition, _, cx| {
                cx.stop_propagation();
                this.go_to(Goto::TypeDefinition, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToImplementation, _, cx| {
                cx.stop_propagation();
                this.go_to(Goto::Implementation, cx);
            }))
            .capture_action(cx.listener(|this, _: &FindAllReferences, _, cx| {
                cx.stop_propagation();
                this.go_to(Goto::References, cx);
            }))
            .capture_action(cx.listener(|this, _: &Rename, _, cx| {
                cx.stop_propagation();
                this.start_rename(cx);
            }))
            .capture_action(cx.listener(|this, action: &ConfirmCodeAction, _, cx| {
                cx.stop_propagation();
                this.confirm_code_action(action.item_ix, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToHunk, window, cx| {
                cx.stop_propagation();
                this.go_to_change(Direction::Next, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToPreviousHunk, window, cx| {
                cx.stop_propagation();
                this.go_to_change(Direction::Prev, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &ToggleSelectedDiffHunks, _, _| {
                this.changes.forget_opened();
            }))
            // It hides all changes if one is open, which must be one that someone opened.
            .capture_action(cx.listener(|this, _: &ToggleAllDiffHunks, _, cx| {
                this.close_change(cx);
            }))
            // Zed's own skip warnings about unused code, and stop at hints.
            .capture_action(cx.listener(|this, _: &GoToDiagnostic, window, cx| {
                cx.stop_propagation();
                this.next_problem(Direction::Next, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToPreviousDiagnostic, window, cx| {
                cx.stop_propagation();
                this.next_problem(Direction::Prev, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowProblem, window, cx| {
                this.show_problem(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PickSymbol, _, cx| this.pick_symbol(cx)))
            .on_action(cx.listener(|this, _: &PickProjectSymbol, _, cx| {
                this.pick_project_symbol(cx);
            }))
            .on_action(cx.listener(|this, _: &CloseActiveItem, window, cx| {
                this.close_buffer(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PickProblem, _, cx| this.pick_problem(cx)))
            .on_action(cx.listener(|this, action: &ActivateNextItem, window, cx| {
                this.cycle(Direction::Next, action.wrap_around, window, cx);
            }))
            .on_action(
                cx.listener(|this, action: &ActivatePreviousItem, window, cx| {
                    this.cycle(Direction::Prev, action.wrap_around, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &DeploySearch, window, cx| {
                this.start_project_search(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Follow, _, cx| this.start_follow(cx)))
            .on_action(cx.listener(|this, _: &Comment, _, cx| this.start_comment(cx)))
            .on_action(cx.listener(|this, _: &SendComments, _, cx| this.send_comments(cx)))
            .on_action(cx.listener(|this, _: &PickChange, _, cx| this.pick_change(cx)))
            .on_action(cx.listener(|this, _: &ShowOverview, _, cx| this.show_overview(cx)))
            .capture_action(cx.listener(|this, _: &OpenExcerpts, window, cx| {
                cx.stop_propagation();
                this.open_from_overview(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Quit, _, cx| this.quit(cx)))
            .on_action(cx.listener(|this, _: &Find, _, cx| this.open_search(Direction::Next, cx)))
            .on_action(cx.listener(|this, _: &FindNext, window, cx| {
                this.repeat_search(Direction::Next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FindPrevious, window, cx| {
                this.repeat_search(Direction::Prev, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Replace, _, cx| this.open_command("%s/", cx)))
            .on_action(cx.listener(|this, _: &EnterCommand, _, cx| this.open_command("", cx)))
            .on_action(cx.listener(|this, _: &PickBuffer, _, cx| this.pick_buffer(cx)))
            .on_action(cx.listener(|this, _: &workspace::GoBack, window, cx| {
                this.go_back(window, cx);
            }))
            .child(self.tab().editor.clone())
    }
}

pub fn bind(keys: Keys, user: Vec<KeyBinding>, cx: &mut App) -> Result<()> {
    cx.set_global(keys);
    cx.clear_key_bindings();
    let mut keymaps = vec!["keymaps/default-linux.json"];
    if keys != Keys::Plain {
        keymaps.push("keymaps/vim.json");
    }
    if keys == Keys::Helix {
        keymaps.push("keymaps/helix.json");
    }
    for keymap in keymaps {
        let source = if keymap.contains("default") {
            KeybindSource::Default
        } else {
            KeybindSource::Vim
        };
        // Bindings for crates that are not linked in (panels, agents) fail to resolve; skip those.
        let mut bindings = KeymapFile::load_asset_allow_partial_failure(keymap, cx)?;
        // Zed's `alt-g b` and others would make alt-g wait for a second key.
        let alt_g = Keystroke::parse("alt-g")?;
        bindings.retain(|binding| {
            keys != Keys::Plain
                || !matches!(binding.keystrokes(), [first, _, ..] if *first.inner() == alt_g)
        });
        cx.bind_keys(bindings.into_iter().map(|mut binding| {
            binding.set_meta(source.meta());
            binding
        }));
    }
    if keys == Keys::Helix {
        let user = user.into_iter();
        let user = user.map(|binding| config::after_brackets(binding, cx));
        let user = user.collect::<Vec<_>>();
        cx.bind_keys(user);
    } else {
        cx.bind_keys(user);
    }
    // These come last, so that they stay what the welcome screen and `--help` say they are.
    let normal = "Editor && (vim_mode == normal || vim_mode == helix_normal)";
    // As Zed also gives space a meaning of its own, `space f` would only work within a second.
    // In Helix space does nothing by itself, so it can wait for the next key.
    let helix = "Editor && (vim_mode == helix_normal || vim_mode == helix_select)";
    cx.bind_keys([KeyBinding::new("space", NoAction, Some(helix))]);
    let selecting = "Editor && (vim_mode == normal || vim_mode == helix_normal || vim_mode == visual || vim_mode == helix_select)";
    bind_both(["space m", "alt-m"], Comment, selecting, cx);
    bind_both(
        ["space shift-m", "alt-shift-m"],
        SendComments,
        selecting,
        cx,
    );
    bind_both(["space b", "alt-b"], PickBuffer, normal, cx);
    bind_both(["space g", "alt-g"], PickChange, normal, cx);
    bind_both(["space shift-g", "alt-shift-g"], ShowOverview, normal, cx);
    bind_both(["space d", "alt-d"], ShowProblem, normal, cx);
    bind_both(
        ["space f", "alt-f"],
        ToggleFileFinder::default(),
        normal,
        cx,
    );
    bind_both(["space /", "alt-/"], DeploySearch::default(), normal, cx);
    bind_both(["space s", "alt-s"], PickSymbol, normal, cx);
    bind_both(
        ["space shift-s", "alt-shift-s"],
        PickProjectSymbol,
        normal,
        cx,
    );
    bind_both(["space e", "alt-e"], PickProblem, normal, cx);
    bind_both(["space shift-f", "alt-shift-f"], Follow, normal, cx);
    bind_both(
        ["space shift-d", "alt-shift-d"],
        ToggleAllDiffHunks,
        normal,
        cx,
    );
    cx.bind_keys([
        // Without `alt-i` for plain mode, as that shows docs there.
        KeyBinding::new("space i", ToggleInlayHints, Some(normal)),
        // Zed binds these in helix mode only.
        KeyBinding::new("shift-l", ActivateNextItem::default(), Some(normal)),
        KeyBinding::new("shift-h", ActivatePreviousItem::default(), Some(normal)),
    ]);
    // Terminals send ctrl-shift-f as ctrl-f, ctrl-/ as ctrl-7, and nothing usable for shift-f3 or
    // ctrl-tab, so some of Zed's own keys need another one.
    cx.bind_keys([
        KeyBinding::new("ctrl-q", Quit, Some(PLAIN)),
        KeyBinding::new("ctrl-w", CloseActiveItem::default(), Some(PLAIN)),
        KeyBinding::new("ctrl-f", Find, Some(PLAIN)),
        KeyBinding::new("f3", FindNext, Some(PLAIN)),
        KeyBinding::new("shift-f3", FindPrevious, Some(PLAIN)),
        KeyBinding::new("f4", FindPrevious, Some(PLAIN)),
        KeyBinding::new("ctrl-h", Replace, Some(PLAIN)),
        KeyBinding::new("ctrl-g", EnterCommand, Some(PLAIN)),
        KeyBinding::new("ctrl-o", workspace::GoBack, Some(PLAIN)),
        KeyBinding::new("ctrl-pagedown", ActivateNextItem::default(), Some(PLAIN)),
        KeyBinding::new("ctrl-pageup", ActivatePreviousItem::default(), Some(PLAIN)),
        KeyBinding::new("ctrl-7", ToggleComments::default(), Some(PLAIN)),
        KeyBinding::new("alt-enter", OpenExcerpts, Some(PLAIN)),
        KeyBinding::new("alt-i", Hover, Some(PLAIN)),
        KeyBinding::new("alt-a", ToggleCodeActions::default(), Some(PLAIN)),
        KeyBinding::new("alt-p", DeploySearch::default(), Some(PLAIN)),
        KeyBinding::new("alt-r", Rename, Some(PLAIN)),
    ]);
    Ok(())
}

const PLAIN: &str = "Editor && !vim_mode";

/// After space in vim and helix mode, and with alt in plain mode, where space is just text.
fn bind_both(
    [space, alt]: [&'static str; 2],
    action: impl Action + Clone,
    context: &'static str,
    cx: &mut App,
) {
    cx.bind_keys([
        KeyBinding::new(space, action.clone(), Some(context)),
        KeyBinding::new(alt, action, Some(PLAIN)),
    ]);
}
