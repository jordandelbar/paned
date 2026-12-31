use anyhow::Result;
use editor::code_context_menus::{CodeActionsItem, CodeContextMenu};
use gpui::{Context, Task};
use project::ProjectTransaction;

use super::navigation::path_of;
use crate::{
    app::{
        Root,
        prompt::{Prompt, PromptKind},
        tabs::Tab,
    },
    zed::mode::Keys,
};

impl Root {
    pub fn start_rename(&mut self, cx: &mut Context<Self>) {
        let Some((buffer, point)) = self.cursor(cx) else {
            self.notice = "nothing to rename here".into();
            cx.notify();
            return;
        };
        let snapshot = buffer.read(cx).snapshot();
        let (word, _) = snapshot.surrounding_word(point, None);
        let word = snapshot.text_for_range(word).collect::<String>();
        self.prompt = Some(Prompt::new(PromptKind::Rename, word.trim().to_string()));
        cx.notify();
    }

    pub fn rename(&mut self, name: String, cx: &mut Context<Self>) {
        if name.trim().is_empty() {
            return;
        }
        let Some((buffer, point)) = self.cursor(cx) else {
            return;
        };
        let renamed = self.project.update(cx, |project, cx| {
            project.perform_rename(buffer, point, name.trim().to_string(), None, cx)
        });
        self.apply(renamed, cx);
    }

    pub fn confirm_code_action(&mut self, item: Option<usize>, cx: &mut Context<Self>) {
        let editor = self.tab().editor.clone();
        let menu = editor.read(cx).context_menu().borrow_mut().take();
        editor.update(cx, |_, cx| cx.notify());
        let Some(CodeContextMenu::CodeActions(menu)) = menu else {
            return;
        };
        match menu.actions.get(item.unwrap_or(menu.selected_item)) {
            Some(CodeActionsItem::CodeAction { action, .. }) => {
                let applied = self.project.update(cx, |project, cx| {
                    project.apply_code_action(menu.buffer, action, true, cx)
                });
                self.apply(applied, cx);
            }
            Some(_) => self.notice = "paned cannot run tasks".into(),
            None => {}
        }
        cx.notify();
    }

    /// Opens every file an edit touched, so that its changes can be seen, undone and saved.
    fn apply(&mut self, edit: Task<Result<ProjectTransaction>>, cx: &mut Context<Self>) {
        self.after(edit, cx, |this, edit, window, cx| {
            match edit {
                Ok(transaction) => {
                    let changed = transaction.0.len();
                    for buffer in transaction.0.into_keys() {
                        if this.tabs.with_buffer(&buffer).is_none() {
                            let path = path_of(&buffer, cx);
                            let project = this.project.clone();
                            this.tabs.add(Tab::new(project, buffer, path, window, cx));
                        }
                    }
                    this.notice = match changed {
                        0 => "no changes".into(),
                        1 => "changed 1 file".into(),
                        _ => {
                            let save = Keys::name(":wa", cx);
                            format!("changed {changed} files ({save} saves them all)")
                        }
                    };
                }
                Err(error) => this.notice = format!("{error:#}"),
            }
            cx.notify();
        })
        .detach();
    }
}
