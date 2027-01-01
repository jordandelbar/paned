use std::process::Command;

use anyhow::{Context as _, Result, ensure};
use gpui::Context;

use crate::{
    app::Root,
    zed::{config, mode::Keys},
};

/// The ones that Zed takes for markdown.
const EXTENSIONS: &[&str] = &["md", "mdx", "mdwn", "mdc", "markdown"];

impl Root {
    /// Another program shows it, which gets the terminal before the next frame.
    pub fn preview(&mut self, cx: &mut Context<Self>) {
        match self.viewer_command(cx) {
            Ok(command) => self.viewer = Some(command),
            Err(error) => self.notice = format!("{error:#}"),
        }
        cx.notify();
    }

    fn viewer_command(&self, cx: &mut Context<Self>) -> Result<Command> {
        let file = self.tab().file_under_cursor(cx);
        let (buffer, path) = file.context("no file to preview")?;
        // The language of the buffer is not known until a moment after it opens.
        let extension = path.extension().unwrap_or_default().to_ascii_lowercase();
        ensure!(
            EXTENSIONS.iter().any(|known| extension == *known),
            "only markdown has a preview"
        );
        ensure!(
            !buffer.read(cx).is_dirty() && path.exists(),
            "the preview shows the saved file, so save it first ({})",
            Keys::name(":w", cx)
        );
        // The setting names a program to run, which is not for a project to choose by itself.
        let project = self.trusts_project(cx).then_some(&*self.search_root);
        let (program, arguments) = config::markdown_viewer(project)?;
        let mut command = Command::new(program);
        command.args(arguments).arg(path);
        Ok(command)
    }
}
