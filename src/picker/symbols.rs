use std::{collections::BTreeMap, ops::Range, path::PathBuf};

use editor::display_map::ToDisplayPoint as _;
use fuzzy_nucleo::{MaxResults, StringMatchCandidate, StringMatchOptions};
use gpui::{App, Context, Window};
use language::{Bias, Point, ToPoint as _};
use project::lsp_store::SymbolLocation;
use theme::ActiveTheme as _;

use super::{Kind, LIMIT, Match, Picker, Target};
use crate::{
    app::{Root, mouse::window_rows},
    render::{
        self,
        popup::{self, Look},
    },
};

pub struct Symbol {
    pub text: popup::Text,
    pub rows: Range<u32>,
}

pub struct Outline {
    pub symbols: BTreeMap<Point, Symbol>,
    previewed: Option<Point>,
    pub origin: gpui::Point<f64>,
    pub area: render::PopupArea,
}

impl Outline {
    /// The code below has to stay in view.
    pub fn rows(&self, text_rows: usize) -> usize {
        let room = (text_rows / 2).saturating_sub(render::SYMBOL_LIST_TOP);
        self.symbols.len().min(12).min(room.max(1))
    }
}

impl Root {
    pub fn pick_symbol(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let row = self.tab().cursor(cx).row;
        let tab = self.tab();
        let Some(file) = tab.file() else {
            self.notice = "no symbols in this file".into();
            return;
        };
        let buffer = file.buffer.read(cx).snapshot();
        let path = file.path.clone().map(PathBuf::from).unwrap_or_default();
        let mut texts = BTreeMap::new();
        let symbols = buffer
            .outline(Some(cx.theme().syntax()))
            .items
            .iter()
            .map(|item| {
                let point = item.selection_range.start.to_point(&buffer);
                let start = item.range.start.to_point(&buffer).row;
                let end = item.range.end.to_point(&buffer).row;
                let mut text = popup::text(&"  ".repeat(item.depth), Look::default());
                text.extend(item.text.char_indices().map(|(at, character)| {
                    let mut styles = item.highlight_ranges.iter();
                    let style = styles.find(|(range, _)| range.contains(&at));
                    let look = style.map_or_else(Look::default, |(_, style)| (*style).into());
                    (character, look)
                }));
                let symbol = Symbol {
                    text,
                    rows: start..end + 1,
                };
                texts.insert(point, symbol);
                let target = Target::Buffer {
                    buffer: file.buffer.clone(),
                    path: path.clone(),
                    point: Some(point),
                };
                Match::new(item.text.to_string(), target)
            })
            .collect::<Vec<_>>();
        if symbols.is_empty() {
            self.notice = "no symbols in this file".into();
            return;
        }
        let before = |found: &Match| found.point().is_some_and(|point| point.row <= row);
        let selected = symbols.iter().rposition(before).unwrap_or(0);
        let editor = tab.editor.clone();
        let outline = Outline {
            symbols: texts,
            previewed: None,
            origin: editor.update(cx, |editor, cx| editor.scroll_position(cx)),
            area: render::PopupArea::default(),
        };
        let mut picker = Picker::new(Kind::Outline(outline), symbols);
        picker.selected = selected;
        self.picker = Some(picker);
    }

    pub fn preview_symbol(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text_rows = usize::from(window_rows(window));
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        let Some((point, symbol)) = picker.symbol() else {
            return;
        };
        let row = symbol.rows.start;
        let Kind::Outline(outline) = &mut picker.kind else {
            return;
        };
        if outline.previewed.replace(point) == Some(point) {
            return;
        }
        let covered = outline.rows(text_rows) + render::SYMBOL_LIST_TOP + 1;
        self.tab().editor.clone().update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let multibuffer = snapshot.buffer_snapshot();
            let anchor = multibuffer.as_singleton().and_then(|buffer| {
                multibuffer.anchor_in_buffer(buffer.anchor_before(Point::new(row, 0)))
            });
            let Some(anchor) = anchor else { return };
            let row = anchor.to_display_point(&snapshot).row().0 as f64;
            let mut scroll = editor.scroll_position(cx);
            let on_screen = row - scroll.y;
            // Stays in place while the symbol starts in view.
            if on_screen < covered as f64 || on_screen > text_rows as f64 * 0.8 {
                scroll.y = (row - covered as f64).max(0.);
                editor.set_scroll_position(scroll, window, cx);
            }
        });
    }

    pub fn pick_project_symbol(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let project = self.project.read(cx);
        if project.language_server_statuses(cx).next().is_none() {
            self.notice = "no language server yet: open a file of the project first".into();
            return;
        }
        self.picker = Some(Picker::new(Kind::ProjectSymbols, Vec::new()));
        self.refresh_picker(cx);
    }

    pub fn find_symbols(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        let query = picker.query.clone();
        let symbols = self
            .project
            .update(cx, |project, cx| project.symbols(&query, cx));
        picker.search = Some(cx.spawn(async move |this, cx| {
            let symbols = symbols.await;
            this.update(cx, |this, cx| {
                let symbols = symbols.unwrap_or_else(|error| {
                    this.notice = format!("{error:#}");
                    Vec::new()
                });
                let matches = this.symbol_matches(symbols, &query, cx);
                this.found(matches, cx);
            })
            .ok();
        }));
    }

    /// The best matches first, as in Zed. Servers have an order of their own.
    fn symbol_matches(&self, symbols: Vec<project::Symbol>, query: &str, cx: &App) -> Vec<Match> {
        let project = self.project.read(cx);
        let symbols = symbols
            .into_iter()
            .filter_map(|symbol| {
                let SymbolLocation::InProject(path) = &symbol.path else {
                    return None;
                };
                let entry = project.entry_for_path(path, cx)?;
                let path = project.absolute_path(path, cx)?;
                (!entry.is_ignored).then_some((symbol, path))
            })
            .collect::<Vec<_>>();
        let candidates = symbols
            .iter()
            .enumerate()
            .map(|(id, (symbol, _))| StringMatchCandidate::new(id, symbol.label.filter_text()))
            .collect::<Vec<_>>();
        // rust-analyzer takes paths, such as `stock::Item`, and returns names.
        let name = query.rsplit("::").next().unwrap_or(query);
        let options = StringMatchOptions {
            max_results: MaxResults::limit::<LIMIT>(),
            ..Default::default()
        };
        let muted = Look::colored(cx.theme().colors().text_muted);
        fuzzy_nucleo::match_strings(&candidates, name, options)
            .into_iter()
            .filter_map(|found| {
                let (symbol, path) = symbols.get(found.candidate_id)?;
                let start = symbol.label.filter_range.start;
                let positions = found.positions.iter().map(|at| at + start);
                let mut text = popup::label(&symbol.label, &positions.collect::<Vec<_>>(), cx);
                let place = self.place(path, symbol.range.start.0.row);
                text.extend(popup::text(&format!("  {place}"), muted));
                let target = Target::Symbol {
                    symbol: Box::new(symbol.clone()),
                    path: path.clone(),
                };
                Some(Match::new(String::new(), target).with_details(text))
            })
            .collect()
    }

    pub fn open_symbol(&mut self, symbol: project::Symbol, path: PathBuf, cx: &mut Context<Self>) {
        let buffer = self.project.update(cx, |project, cx| {
            project.open_buffer_for_symbol(&symbol, cx)
        });
        self.after(buffer, cx, move |this, buffer, window, cx| {
            match buffer {
                Ok(buffer) => {
                    let text = buffer.read(cx);
                    let start = text.clip_point_utf16(symbol.range.start, Bias::Left);
                    let point = text.point_utf16_to_point(start);
                    this.jump(buffer, path, Some(point), window, cx);
                }
                Err(error) => this.notice = format!("{error:#}"),
            }
            cx.notify();
        })
        .detach();
    }
}
