//! zedlib's own actions and keys, and what Zed's actions do here.

use anyhow::Result;
use editor::{
    Direction,
    actions::{
        ConfirmCodeAction, FindAllReferences, GoToDeclaration, GoToDefinition, GoToDiagnostic,
        GoToHunk, GoToImplementation, GoToPreviousDiagnostic, GoToPreviousHunk, GoToTypeDefinition,
        Rename, ToggleAllDiffHunks, ToggleSelectedDiffHunks,
    },
};
use gpui::{
    App, Context, InteractiveElement as _, IntoElement, KeyBinding, NoAction, ParentElement as _,
    Render, Styled as _, Window, div,
};
use settings::{KeybindSource, KeymapFile};
use workspace::{
    ActivateNextItem, ActivatePreviousItem, CloseActiveItem, DeploySearch, ToggleFileFinder,
};

use super::{
    Root,
    commands::Save,
    prompt::{Prompt, PromptKind},
};
use crate::{features::navigation::Goto, zed::config};

gpui::actions!(
    zedlib,
    [
        /// Picks one of the open buffers.
        PickBuffer,
        /// Picks one of the files with uncommitted changes.
        PickChange,
        /// Picks one of the project's errors and warnings.
        PickProblem,
        /// Picks one of the active file's functions, types and so on.
        PickSymbol,
        /// Picks one of the whole project's functions, types and so on.
        PickProjectSymbol,
        /// Shows the errors and warnings on the cursor's line in full, or goes to the next ones.
        ShowProblem,
        /// Writes a comment for the agent on the selected lines.
        Comment,
        /// Sends the comments to the agent in the same herdr tab or space.
        SendComments,
        /// Shows changes on disk as they happen, until a key is pressed.
        Follow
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
                this.next_problem(true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &GoToPreviousDiagnostic, window, cx| {
                cx.stop_propagation();
                this.next_problem(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowProblem, window, cx| {
                this.show_problem(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PickSymbol, _, cx| this.pick_symbol(cx)))
            .on_action(cx.listener(|this, _: &PickProjectSymbol, _, cx| {
                this.pick_project_symbol(cx);
            }))
            .on_action(cx.listener(|this, _: &CloseActiveItem, window, cx| {
                this.close_buffer(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PickProblem, _, cx| this.pick_problem(cx)))
            .on_action(cx.listener(|this, action: &ActivateNextItem, window, cx| {
                this.cycle(true, action.wrap_around, window, cx);
            }))
            .on_action(
                cx.listener(|this, action: &ActivatePreviousItem, window, cx| {
                    this.cycle(false, action.wrap_around, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &DeploySearch, _, cx| {
                this.prompt = Some(Prompt::new(PromptKind::ProjectSearch, String::new()));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Follow, _, cx| this.start_follow(cx)))
            .on_action(cx.listener(|this, _: &Comment, _, cx| this.start_comment(cx)))
            .on_action(cx.listener(|this, _: &SendComments, _, cx| this.send_comments(cx)))
            .on_action(cx.listener(|this, _: &PickChange, _, cx| this.pick_change(cx)))
            .on_action(cx.listener(|this, _: &PickBuffer, _, cx| this.pick_buffer(cx)))
            .on_action(cx.listener(|this, _: &workspace::GoBack, window, cx| {
                this.go_back(window, cx);
            }))
            .child(self.tab().editor.clone())
    }
}

/// Returns what is wrong with the user's own keymap.
pub fn bind(helix: bool, cx: &mut App) -> Result<Option<String>> {
    let mut problem = None;
    let mut keymaps = vec!["keymaps/default-linux.json", "keymaps/vim.json"];
    if helix {
        keymaps.push("keymaps/helix.json");
    }
    for keymap in keymaps {
        let source = if keymap.contains("default") {
            KeybindSource::Default
        } else {
            KeybindSource::Vim
        };
        // Bindings for crates that are not linked in (panels, agents) fail to resolve; skip those.
        let bindings = KeymapFile::load_asset_allow_partial_failure(keymap, cx)?;
        cx.bind_keys(bindings.into_iter().map(|mut binding| {
            binding.set_meta(source.meta());
            binding
        }));
    }
    match config::keymap(cx) {
        Ok(bindings) if helix => {
            let bindings = bindings.into_iter();
            let bindings = bindings.map(|binding| config::after_brackets(binding, cx));
            let bindings = bindings.collect::<Vec<_>>();
            cx.bind_keys(bindings);
        }
        Ok(bindings) => cx.bind_keys(bindings),
        Err(error) => problem = Some(format!("Zed keymap ignored: {error:#}")),
    }
    // These come last, so that they stay what the welcome screen and `--help` say they are.
    let normal = "Editor && (vim_mode == normal || vim_mode == helix_normal)";
    // As Zed also gives space a meaning of its own, `space f` would only work within a second.
    // In Helix space does nothing by itself, so it can wait for the next key.
    let helix = "Editor && (vim_mode == helix_normal || vim_mode == helix_select)";
    cx.bind_keys([KeyBinding::new("space", NoAction, Some(helix))]);
    let selecting = "Editor && (vim_mode == normal || vim_mode == helix_normal || vim_mode == visual || vim_mode == helix_select)";
    cx.bind_keys([
        KeyBinding::new("space m", Comment, Some(selecting)),
        KeyBinding::new("space shift-m", SendComments, Some(selecting)),
        KeyBinding::new("space b", PickBuffer, Some(normal)),
        KeyBinding::new("space g", PickChange, Some(normal)),
        KeyBinding::new("space d", ShowProblem, Some(normal)),
        KeyBinding::new("space f", ToggleFileFinder::default(), Some(normal)),
        KeyBinding::new("space /", DeploySearch::default(), Some(normal)),
        KeyBinding::new("space s", PickSymbol, Some(normal)),
        KeyBinding::new("space shift-s", PickProjectSymbol, Some(normal)),
        KeyBinding::new("space e", PickProblem, Some(normal)),
        KeyBinding::new("space shift-f", Follow, Some(normal)),
        KeyBinding::new("space shift-d", ToggleAllDiffHunks, Some(normal)),
        // Zed binds these in helix mode only.
        KeyBinding::new("shift-l", ActivateNextItem::default(), Some(normal)),
        KeyBinding::new("shift-h", ActivatePreviousItem::default(), Some(normal)),
    ]);
    Ok(problem)
}
