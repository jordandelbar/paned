use std::path::{Path, PathBuf};

use anyhow::Result;
use gpui::{App, AppContext as _, Context, Entity, Task, Window};
use language::{Bias, Buffer, Point, ToPoint as _};
use project::{Location, LocationLink};

use crate::{
    app::{
        Root,
        tabs::{Tab, TabId},
    },
    picker::{Kind, Match, Picker, Target},
    render::popup::{self, Look},
};

/// Where `Root::go_back` goes.
pub enum Jump {
    File(Entity<Buffer>, language::Anchor),
    /// A page keeps its own cursor.
    Page(TabId),
}

impl Jump {
    pub fn is_to(&self, tab: &Tab) -> bool {
        match self {
            Self::File(buffer, _) => tab.buffer() == Some(buffer),
            Self::Page(id) => tab.id() == *id,
        }
    }
}

pub enum Goto {
    Definition,
    Declaration,
    TypeDefinition,
    Implementation,
    References,
}

pub fn path_of(buffer: &Entity<Buffer>, cx: &gpui::App) -> Option<PathBuf> {
    project::File::from_dyn(buffer.read(cx).file())
        .map(|file| language::LocalFile::abs_path(file, cx))
}

fn targets(links: Result<Option<Vec<LocationLink>>>) -> Result<Vec<Location>> {
    let links = links?.unwrap_or_default();
    Ok(links.into_iter().map(|link| link.target).collect())
}

impl Root {
    pub fn go_to(&mut self, kind: Goto, cx: &mut Context<Self>) {
        let Some((buffer, point)) = self.cursor(cx) else {
            self.notice = "nothing found".into();
            cx.notify();
            return;
        };
        let references = matches!(kind, Goto::References);
        let locations: Task<Result<Vec<Location>>> = self.project.update(cx, |project, cx| {
            let links = match kind {
                Goto::Definition => project.definitions(&buffer, point, cx),
                Goto::Declaration => project.declarations(&buffer, point, cx),
                Goto::TypeDefinition => project.type_definitions(&buffer, point, cx),
                Goto::Implementation => project.implementations(&buffer, point, cx),
                Goto::References => {
                    let references = project.references(&buffer, point, cx);
                    return cx.background_spawn(async move {
                        Ok(references.await?.unwrap_or_default())
                    });
                }
            };
            cx.background_spawn(async move { targets(links.await) })
        });
        self.after(locations, cx, move |this, locations, window, cx| {
            match locations {
                Ok(locations) => this.show_locations(locations, references, window, cx),
                Err(error) => this.notice = format!("{error:#}"),
            }
            cx.notify();
        })
        .detach();
    }

    pub fn place(&self, path: &Path, row: u32) -> String {
        let shown = path.strip_prefix(&self.search_root).unwrap_or(path);
        format!("{}:{}", shown.display(), row + 1)
    }

    pub fn location(&self, buffer: Entity<Buffer>, point: Point, cx: &App) -> Option<Match> {
        let path = path_of(&buffer, cx)?;
        let text = buffer.read(cx);
        let line = Point::new(point.row, 0)..Point::new(point.row, text.line_len(point.row));
        let line = text.text_for_range(line).collect::<String>();
        let place = self.place(&path, point.row);
        let target = Target::Buffer {
            buffer,
            path,
            point: Some(point),
        };
        Some(Match::new(place, target).with_details(popup::text(line.trim(), Look::default())))
    }

    fn show_locations(
        &mut self,
        locations: Vec<Location>,
        references: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut places = locations
            .iter()
            .filter_map(|location| {
                let point = location.range.start.to_point(location.buffer.read(cx));
                Some((
                    path_of(&location.buffer, cx)?,
                    point,
                    location.buffer.clone(),
                ))
            })
            .collect::<Vec<_>>();
        places.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
        let mut matches = places
            .into_iter()
            .filter_map(|(_, point, buffer)| self.location(buffer, point, cx))
            .collect::<Vec<_>>();
        matches.dedup_by(|a, b| a.is_same(b));
        match matches.len() {
            0 => self.notice = "nothing found".into(),
            1 => {
                if let Some(Match {
                    target:
                        Target::Buffer {
                            buffer,
                            path,
                            point,
                        },
                    ..
                }) = matches.pop()
                {
                    self.jump(buffer, path, point, window, cx);
                }
            }
            _ if references => self.show_references(locations, window, cx),
            _ => self.picker = Some(Picker::new(Kind::Results, matches)),
        }
    }

    pub fn jump(
        &mut self,
        buffer: Entity<Buffer>,
        path: PathBuf,
        point: Option<Point>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_position(cx);
        self.show(buffer, Some(path), window, cx);
        if let Some(point) = point {
            self.tab().go_to(point, window, cx);
        }
    }

    pub fn jump_to_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_position(cx);
        self.tabs.activate(tab);
        self.focus_active(window, cx);
    }

    pub fn remember_position(&mut self, cx: &mut Context<Self>) {
        // The first file takes its place, so there is nothing to go back to.
        if self.tab().is_blank(cx) {
            return;
        }
        let tab = self.tab();
        let jump = match tab.buffer() {
            None => Jump::Page(tab.id()),
            Some(buffer) => {
                let text = buffer.read(cx);
                let point = text.clip_point(tab.cursor(cx), Bias::Left);
                Jump::File(buffer.clone(), text.anchor_before(point))
            }
        };
        self.jumps.push(jump);
    }

    pub fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.jumps.pop() {
            None => self.notice = "no earlier position".into(),
            Some(Jump::Page(tab)) => {
                self.tabs.activate(tab);
                self.focus_active(window, cx);
            }
            Some(Jump::File(buffer, anchor)) => {
                let point = anchor.to_point(buffer.read(cx));
                let path = path_of(&buffer, cx);
                self.show(buffer, path, window, cx);
                self.tab().go_to(point, window, cx);
            }
        }
        cx.notify();
    }
}
