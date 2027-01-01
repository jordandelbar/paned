use std::{
    cmp::Reverse,
    ops::Range,
    path::Path,
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use buffer_diff::BufferDiff;
use editor::{Direction, SelectionEffects, scroll::Autoscroll};
use gpui::{App, AppContext as _, ClipboardItem, Context, Entity, Task, Window};
use language::{Buffer, BufferId, Point};
use markdown::Markdown;
use multi_buffer::{MultiBufferRow, PathKey};
use project::Project;
use serde::{Deserialize, Serialize};

use super::{Agent, Comment, Comments, Discussion, ShownComment, fork, send};
use crate::{
    app::{
        Root,
        prompt::{Prompt, PromptKind},
    },
    features::{
        overview::{Listed, Page},
        session::SavedComment,
    },
    multiplexer,
    zed::mode::Keys,
};

const RULES: &str = "Do not edit files. You may ask a clarifying question.";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub speaker: String,
    pub text: String,
    /// Only for an answer.
    #[serde(skip)]
    pub parsed: Option<Entity<Markdown>>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
enum State {
    Draft,
    Waiting,
    Answered(Message),
    /// All turns, including the last one, are in history. An archived one only has a marker.
    Resolved {
        archived: bool,
    },
}

/// Where the question that is being typed goes.
#[derive(Clone, Default, PartialEq)]
pub(super) enum To {
    /// A new discussion about the selection.
    #[default]
    New,
    Thread(String),
    /// A new discussion with another agent, about the lines of this one.
    Other(String),
}

/// The line anchors survive edits. Only the current turn accepts a reply.
pub(super) struct Thread {
    pub(super) question: Comment,
    /// Has the deleted lines.
    diff: Option<Entity<BufferDiff>>,
    id: String,
    agent: Option<Agent>,
    /// Whether that is still the agent from before a restart.
    restored: bool,
    /// Whether the last question is for a copy of the agent's chat, instead of a new one.
    with_chat: bool,
    state: State,
    // Dropping the task also stops the agent that answers in the background.
    task: Option<Task<()>>,
    history: Vec<Message>,
    /// If the last question was asked when this was resolved, whether it was archived.
    closed: Option<bool>,
    /// The id of the last question that was answered, for when a follow-up is taken back.
    answered: Option<String>,
}

/// A discussion in the session file.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedThread {
    pub question: SavedComment,
    id: String,
    agent: Option<Agent>,
    with_chat: bool,
    /// Never `Waiting`, as no answer can arrive after a restart.
    state: State,
    history: Vec<Message>,
    closed: Option<bool>,
    answered: Option<String>,
}

impl SavedThread {
    /// Whether nothing was asked, sent, answered or resolved in between. The lines can have moved.
    pub fn is_same_turn(&self, other: &Self) -> bool {
        self.id == other.id
            && self.state == other.state
            && self.agent == other.agent
            && self.with_chat == other.with_chat
    }
}

fn parse(text: &str, project: &Entity<Project>, cx: &mut Context<Root>) -> Entity<Markdown> {
    let languages = project.read(cx).languages().clone();
    let text = text.to_string().into();
    let parsed = cx.new(|cx| Markdown::new(text, Some(languages), None, cx));
    // It is parsed in the background.
    cx.observe(&parsed, |_, _, cx| cx.notify()).detach();
    parsed
}

impl Comments {
    /// Those on a diff with something older are not saved, like comments there.
    pub fn saved_discussions(&self, cx: &App) -> Vec<SavedThread> {
        let threads = self.threads.iter();
        let threads = threads.filter(|thread| thread.question.context.is_none());
        let saved = threads.map(|thread| thread.saved(cx));
        self.gone.iter().cloned().chain(saved).collect()
    }

    /// The open ones that are not in the session file.
    pub fn unsaved_discussions(&self) -> usize {
        let threads = self.threads.iter().filter(|thread| {
            let open = !matches!(thread.state, State::Resolved { .. });
            open && thread.question.context.is_some()
        });
        threads.count()
    }

    pub fn awaited_answers(&self) -> usize {
        let threads = self.threads.iter();
        threads
            .filter(|thread| matches!(thread.state, State::Waiting))
            .count()
    }

    pub fn open_discussions(&self) -> usize {
        self.threads
            .iter()
            .filter(|thread| !matches!(thread.state, State::Resolved { .. }))
            .count()
    }

    /// The discussions about the fewest lines around all of these, the latest one last. One that
    /// only overlaps them is about other lines, so a question there starts a new one.
    fn around(&self, file: BufferId, rows: &Range<u32>, cx: &App) -> Vec<usize> {
        let threads = self.threads.iter().enumerate();
        let around = threads.filter_map(|(i, t)| {
            let (id, at) = t.location(cx);
            (id == file && at.start <= rows.start && rows.end <= at.end).then_some((at.len(), i))
        });
        let around = around.collect::<Vec<_>>();
        let Some(&(_, last)) = around.iter().min_by_key(|(len, i)| (*len, Reverse(*i))) else {
            return Vec::new();
        };
        let lines = self.threads[last].location(cx);
        let same = |i: &usize| self.threads[*i].location(cx) == lines;
        around.into_iter().map(|(_, i)| i).filter(same).collect()
    }

    /// Where the box of a discussion opens: on its last line, to keep the code in view, or before
    /// that if a discussion about fewer lines has its own box there.
    pub fn box_line(&self, thread: usize, cx: &App) -> (BufferId, u32) {
        let (file, rows) = self.threads[thread].location(cx);
        let mut free = rows.clone().rev();
        let free = free.find(|row| self.around(file, &(*row..row + 1), cx).contains(&thread));
        (file, free.unwrap_or(rows.end.saturating_sub(1)))
    }

    pub(super) fn shown_threads(&self, cx: &App) -> Vec<ShownComment> {
        // The ones with the same place and icon share a marker, which the first one has.
        let groups = self.threads.iter().map(|thread| {
            let (file, rows) = thread.location(cx);
            let icon = match thread.state {
                State::Answered(_) | State::Draft => 0,
                State::Waiting => 1,
                State::Resolved { archived: false } => 2,
                State::Resolved { archived: true } => 3,
            };
            (file, rows.end, icon)
        });
        let groups = groups.collect::<Vec<_>>();
        let threads = self.threads.iter().enumerate();
        threads
            .map(|(i, thread)| {
                let text = if groups[..i].contains(&groups[i]) {
                    String::new()
                } else {
                    let same = self.threads.iter().zip(&groups);
                    let same = same.filter(|(_, group)| **group == groups[i]);
                    let (file, end, icon) = groups[i];
                    let alone = groups
                        .iter()
                        .all(|other| (other.0, other.1) != (file, end) || other.2 == icon);
                    marker(&same.map(|(thread, _)| thread).collect::<Vec<_>>(), alone)
                };
                thread.shown(text, cx)
            })
            .collect()
    }
}

/// What is beside the code for discussions that end on the same line and have the same icon.
/// `alone` is whether there are no others on that line.
fn marker(threads: &[&Thread], alone: bool) -> String {
    let names = |wanted: fn(&State) -> bool| {
        let threads = threads.iter().filter(|thread| wanted(&thread.state));
        listed(threads.map(|thread| thread.agent_name()))
    };
    let waiting = names(|state| matches!(state, State::Waiting));
    if !waiting.is_empty() {
        return format!("◷ waiting for {waiting}");
    }
    let answered = names(|state| matches!(state, State::Answered(_)));
    let drafts = threads.iter();
    let drafts = drafts.filter(|thread| matches!(thread.state, State::Draft));
    let done = if threads.iter().all(|thread| thread.is_archived()) {
        "archived"
    } else {
        "resolved"
    };
    match (answered.is_empty(), drafts.count()) {
        (true, 0) if alone => format!("✓ {done}"),
        // Otherwise it looks as if the whole line was resolved.
        (true, 0) => format!("✓ {} {done}", names(|_| true)),
        (true, _) => "💭 unsent".into(),
        (false, 0) => format!("💭 {answered} answered"),
        (false, unsent) => format!("💭 {answered} answered, {unsent} unsent"),
    }
}

/// "Claude", "Claude & Codex" or "Claude ×2, Codex & Pi".
fn listed(names: impl Iterator<Item = String>) -> String {
    let mut counted = Vec::<(String, usize)>::new();
    for name in names {
        match counted.iter_mut().find(|(known, _)| *known == name) {
            Some((_, count)) => *count += 1,
            None => counted.push((name, 1)),
        }
    }
    let names = counted.into_iter().map(|(name, count)| match count {
        1 => name,
        _ => format!("{name} ×{count}"),
    });
    let mut names = names.collect::<Vec<_>>();
    let last = names.pop().unwrap_or_default();
    if names.is_empty() {
        last
    } else {
        format!("{} & {last}", names.join(", "))
    }
}

impl Thread {
    fn saved(&self, cx: &App) -> SavedThread {
        let without_parsed = |message: &Message| Message {
            parsed: None,
            ..message.clone()
        };
        let (mut agent, mut state) = (self.agent.clone(), self.state.clone());
        match &mut state {
            // Like a question that could not be sent, but a follow-up can still be taken back.
            State::Waiting => {
                agent = agent.filter(|a| a.in_background() || !self.history.is_empty());
                state = State::Draft;
            }
            State::Answered(answer) => answer.parsed = None,
            State::Draft | State::Resolved { .. } => {}
        }
        SavedThread {
            question: self.question.saved(cx),
            id: self.id.clone(),
            agent,
            with_chat: self.with_chat,
            state,
            history: self.history.iter().map(without_parsed).collect(),
            closed: self.closed,
            answered: self.answered.clone(),
        }
    }

    fn location(&self, cx: &App) -> (BufferId, Range<u32>) {
        self.question.location(cx)
    }

    fn is_archived(&self) -> bool {
        matches!(self.state, State::Resolved { archived: true })
    }

    /// Whether another agent can have its address by now, without anyone noticing.
    fn may_be_other_agent(&self) -> bool {
        let agent = self.agent.as_ref().filter(|_| self.restored);
        agent.is_some_and(|agent| {
            let checked = agent.process.is_some()
                && multiplexer::current().is_some_and(|multiplexer| multiplexer.checks_process());
            !agent.in_background() && !checked
        })
    }

    fn agent_name(&self) -> String {
        self.agent
            .as_ref()
            .map_or_else(|| "Agent".into(), Agent::title)
    }

    fn full_name(&self) -> String {
        self.agent
            .as_ref()
            .map_or_else(|| "Agent".into(), |agent| agent.full_title(self.with_chat))
    }

    fn messages(&self) -> Vec<Message> {
        let mut messages = self.history.clone();
        if matches!(self.state, State::Resolved { .. }) {
            return messages;
        }
        messages.push(Message {
            speaker: "You".into(),
            text: self.question.text.clone(),
            parsed: None,
        });
        if let State::Answered(answer) = &self.state {
            messages.push(answer.clone());
        }
        messages
    }

    fn shown(&self, text: String, cx: &App) -> ShownComment {
        let (file, rows) = self.location(cx);
        ShownComment {
            file,
            rows,
            text,
            discussion: self.messages(),
            waiting: matches!(self.state, State::Waiting)
                .then(|| format!("◷ {} is thinking…", self.full_name())),
            resolved: matches!(self.state, State::Resolved { .. }),
            archived: self.is_archived(),
        }
    }

    fn resolve(&mut self, archived: bool) {
        if !matches!(self.state, State::Resolved { .. }) {
            self.task = None;
            self.history = self.messages();
        }
        self.state = State::Resolved { archived };
    }

    /// Takes back a question that was never sent. Returns false if nothing is left.
    fn discard_draft(&mut self) -> bool {
        if self.history.is_empty() {
            return false;
        }
        if let Some(archived) = self.closed {
            self.state = State::Resolved { archived };
        } else if let Some(answer) = self.history.pop() {
            if let Some(question) = self.history.pop() {
                self.question.text = question.text;
            }
            // So that a comment that has this answer still resolves it.
            if let Some(id) = self.answered.take() {
                self.id = id;
            }
            self.state = State::Answered(answer);
        }
        true
    }

    fn message(&self, folder: &Path, background: bool, cx: &App) -> String {
        let question = self.question.describe(folder, "Question", cx);
        let history: String = self
            .history
            .iter()
            .map(|message| format!("{}: {}\n", message.speaker, message.text))
            .collect();
        if background {
            let why = if self.with_chat {
                "answer from our conversation. When it does not say, tell them that you are \
                 inferring it from the code"
            } else {
                "say that you are inferring it, as you have not seen the conversation in which it \
                 was written. Only an earlier answer below can know more"
            };
            return format!(
                "A side question from the human, who reads your answer next to the code. Answer \
                 the final question briefly, in Markdown without headings or tables, and return the \
                 answer directly. {RULES} \
                 If this is about why the code is this way, {why}.\n\
                 Paths are relative to {}.\n\n{history}{question}",
                folder.display()
            );
        }
        // During development the installed paned may not support replies.
        let exe = std::env::current_exe().unwrap_or_else(|_| "paned".into());
        let exe = exe.to_string_lossy().replace('\'', "'\\''");
        format!(
            "[Paned question {}]\n{}{}\n\nExplain your reasoning briefly. {RULES} \
             Reply by running:\n\
             '{exe}' reply {} '<your answer>'",
            self.id, history, question, self.id
        )
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
    }
}

impl Comments {
    /// Whether this question is for a copy of an agent's chat, and the agents that were asked about
    /// the same lines in the same way.
    pub(super) fn asked_already(&self, id: &str, cx: &App) -> (bool, Vec<Agent>) {
        let Some(question) = self.threads.iter().find(|thread| thread.id == id) else {
            return (false, Vec::new());
        };
        let lines = question.location(cx);
        let same = self.threads.iter().filter(|thread| {
            let alike = thread.with_chat == question.with_chat
                || thread.agent.as_ref().is_some_and(|a| !a.in_background());
            alike && !thread.may_be_other_agent() && thread.location(cx) == lines
        });
        let agents = same.filter_map(|thread| thread.agent.clone());
        (question.with_chat, agents.collect())
    }

    /// What was said in these threads, for a comment.
    pub(super) fn discussion(&self, threads: &[usize]) -> Option<Discussion> {
        let threads = threads.iter().map(|i| &self.threads[*i]);
        let (ids, texts): (Vec<_>, Vec<_>) = threads
            .map(|thread| {
                let mut text = "Earlier discussion, for background only:".to_string();
                for message in thread.messages() {
                    text += &format!("\n{}: {}", message.speaker, message.text);
                }
                (thread.id.clone(), text)
            })
            .unzip();
        let text = texts.join("\n");
        (!ids.is_empty()).then_some(Discussion { ids, text })
    }

    /// A comment on all the lines of these threads, which are about the same ones.
    pub(super) fn about_discussion(&self, threads: &[usize], text: String) -> Option<Comment> {
        Some(Comment {
            text,
            discussion: self.discussion(threads),
            ..self.threads[*threads.last()?].question.clone()
        })
    }

    /// A discussion that went on since the comment was written stays open.
    pub(super) fn resolve_sent(&mut self, comments: &[Comment]) {
        for thread in &mut self.threads {
            let mut sent = comments.iter().filter_map(|c| c.discussion.as_ref());
            if matches!(thread.state, State::Answered(_))
                && sent.any(|d| d.ids.contains(&thread.id))
            {
                thread.resolve(false);
            }
        }
    }
}

impl Root {
    pub fn restore_discussions(
        &mut self,
        saved: impl Iterator<Item = (SavedThread, Option<Entity<Buffer>>)>,
        cx: &mut Context<Self>,
    ) {
        let mut threads = Vec::new();
        let mut hidden = 0;
        for (mut saved, buffer) in saved {
            let Some(buffer) = buffer else {
                hidden += usize::from(!matches!(saved.state, State::Resolved { .. }));
                self.comments.gone.push(saved);
                continue;
            };
            let answers = saved.history.iter_mut().filter(|m| m.speaker != "You");
            let last = match &mut saved.state {
                State::Answered(answer) => Some(answer),
                _ => None,
            };
            for answer in answers.chain(last) {
                answer.parsed = Some(parse(&answer.text, &self.project, cx));
            }
            let waits = self.session.has_unsaved(&saved.question.path);
            threads.push(Thread {
                question: Comment::restored(&saved.question, buffer, waits, cx),
                // See `find_deleted_lines`.
                diff: None,
                id: saved.id,
                agent: saved.agent,
                restored: true,
                with_chat: saved.with_chat,
                state: saved.state,
                task: None,
                history: saved.history,
                closed: saved.closed,
                answered: saved.answered,
            });
        }
        // Someone may have asked something already, and the latest one comes last.
        self.comments.threads.splice(0..0, threads);
        if hidden > 0 {
            self.notice = format!(
                "{hidden} open discussion{} not shown, as the file is gone",
                if hidden == 1 { "" } else { "s" }
            );
        }
    }

    /// A discussion about deleted lines is beside what replaced them, unless this page shows the old
    /// text.
    pub fn find_deleted_lines(&mut self, cx: &App) {
        let threads = self.comments.threads.iter_mut();
        let mut threads = threads.filter(|t| t.question.deleted.is_some()).peekable();
        if threads.peek().is_none() {
            return;
        }
        let page = self.tabs.current().editor.read(cx).buffer().read(cx);
        let snapshot = page.snapshot(cx);
        for thread in threads {
            let old = thread
                .question
                .removed_on(&snapshot, cx)
                .map(|(old, _)| old);
            if old.is_some() {
                thread.diff = page.diff_for(thread.question.buffer.read(cx).remote_id());
            }
            if let Some((shown, _)) = &mut thread.question.deleted {
                *shown = old;
            }
        }
    }

    pub(super) fn selected_deletion(&self, cx: &App) -> Option<(BufferId, Range<u32>)> {
        let tab = self.tab();
        let selection = tab.all_selected_rows(cx);
        let count = selection.end.0 - selection.start.0;
        let snapshot = tab.editor.read(cx).buffer().read(cx).snapshot(cx);
        let mut infos = snapshot.row_infos(selection.start).take(count as usize);
        let first = infos.next()?;
        if !first.diff_status?.is_deleted()
            || !infos.all(|row| row.diff_status.is_some_and(|s| s.is_deleted()))
        {
            return None;
        }
        let start = first.buffer_row?;
        Some((first.buffer_id?, start..start + count))
    }

    /// The discussions that the selection is about.
    fn threads_here(&self, cx: &App) -> Vec<usize> {
        let Some((buffer, rows)) = self.tab().selected_lines(cx) else {
            return Vec::new();
        };
        let (file, rows) = self
            .selected_deletion(cx)
            .unwrap_or_else(|| (buffer.read(cx).remote_id(), rows));
        self.comments.around(file, &rows, cx)
    }

    /// The ones that a comment can take along: an existing one those about its own lines, as the
    /// cursor can be on another discussion inside them, and a new one those about the selection.
    pub(super) fn answered_for(&self, existing: Option<usize>, cx: &App) -> Vec<usize> {
        // That page only shows the archived ones.
        if self.in_archive() {
            return Vec::new();
        }
        let mut here = match existing.map(|i| &self.comments.drafts[i]) {
            Some(comment) => {
                let page = self.tab().editor.read(cx).buffer().read(cx).snapshot(cx);
                let place = match comment.removed {
                    // Not the lines that replaced them, which have discussions of their own.
                    Some(_) => comment.removed_on(&page, cx),
                    None => Some(comment.location(cx)),
                };
                place.map_or_else(Vec::new, |(file, rows)| {
                    self.comments.around(file, &rows, cx)
                })
            }
            None => self.threads_here(cx),
        };
        here.retain(|i| matches!(self.comments.threads[*i].state, State::Answered(_)));
        here
    }

    /// Goes to where the box of a discussion opens, in this file or on this page.
    pub fn next_discussion(&mut self, to: Direction, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let archived = self.in_archive();
        let threads = self.comments.threads.iter().enumerate();
        let threads = threads.filter(|(_, thread)| thread.is_archived() == archived);
        let places = threads.map(|(i, _)| self.comments.box_line(i, cx));
        let places = places.collect::<Vec<_>>();
        let tab = self.tab();
        let page = tab.editor.read(cx).buffer().read(cx).snapshot(cx);
        let rows = page.row_infos(MultiBufferRow(0)).zip(0..);
        let rows = rows.filter(|(info, _)| {
            let place = info.buffer_id.zip(info.buffer_row);
            place.is_some_and(|place| places.contains(&place))
        });
        let rows = rows.map(|(_, row)| row).collect::<Vec<u32>>();
        let at = tab.selected_rows(cx).end.0.saturating_sub(1);
        let mut all = rows.iter();
        let next = match to {
            Direction::Next => all.find(|row| **row > at).or(rows.first()),
            Direction::Prev => all.rfind(|row| **row < at).or(rows.last()),
        };
        let Some(row) = next else {
            let place = if tab.page().is_some() {
                "on this page"
            } else {
                "in this file"
            };
            self.notice = format!(
                "no discussions {place} ({} shows all)",
                Keys::name("space t", cx)
            );
            return;
        };
        let start = Point::new(*row, 0);
        // Leaves room for the code above and the box below.
        let effects = SelectionEffects::scroll(Autoscroll::center());
        tab.editor.clone().update(cx, |editor, cx| {
            editor.change_selections(effects, window, cx, |selections| {
                selections.select_ranges([start..start])
            });
        });
    }

    /// Their own page is where the archived ones can be read.
    fn in_archive(&self) -> bool {
        let archive = Page::Discussions { archived: true };
        self.tab().page().is_some_and(|page| page.kind == archive)
    }

    /// The discussions in the box for these lines: while typing only the one that is followed up on.
    pub fn threads_shown(&self, asking: bool, cx: &App) -> Vec<usize> {
        let mut here = self.threads_here(cx);
        if asking {
            here.retain(|i| self.comments.to == To::Thread(self.comments.threads[*i].id.clone()));
        } else {
            let archived = self.in_archive();
            here.retain(|i| self.comments.threads[*i].is_archived() == archived);
        }
        here
    }

    /// What the keys are for: the discussions in the box or, without one, all of them here.
    fn threads_at_hand(&self, cx: &App) -> Vec<usize> {
        let shown = self.threads_shown(false, cx);
        if shown.is_empty() {
            self.threads_here(cx)
        } else {
            shown
        }
    }

    /// Where a question from here can go, most likely first, and whether with the agent's chat.
    /// That costs as much as the chat is long, so it is never the first choice by itself.
    fn destinations(&self, cx: &App) -> Vec<(To, bool)> {
        let in_multiplexer = multiplexer::current().is_some();
        let all = self.threads_to_ask(cx).into_iter().flat_map(|to| {
            let thread = self
                .comments
                .threads
                .iter()
                .find(|t| to == To::Thread(t.id.clone()));
            let known = thread.filter(|thread| !thread.may_be_other_agent());
            let agent = known.and_then(|thread| thread.agent.as_ref());
            // The others answer in their own chat anyway.
            let choice = agent.map_or(in_multiplexer, Agent::in_background);
            let unsent = thread.filter(|thread| matches!(thread.state, State::Draft));
            let first = choice && unsent.is_some_and(|thread| thread.with_chat);
            let other = choice.then(|| (to.clone(), !first));
            [Some((to, first)), other].into_iter().flatten()
        });
        all.collect()
    }

    fn threads_to_ask(&self, cx: &App) -> Vec<To> {
        let here = self.threads_here(cx);
        let Some(last) = here.last().map(|i| &self.comments.threads[*i]) else {
            return vec![To::New];
        };
        let at_hand = self.threads_at_hand(cx);
        let (first, others) = here
            .iter()
            .rev()
            .partition::<Vec<usize>, _>(|i| at_hand.contains(i));
        let threads = first.into_iter().chain(others);
        let threads = threads.map(|i| &self.comments.threads[i]);
        let mut to = threads
            .filter(|thread| !matches!(thread.state, State::Waiting))
            .map(|thread| To::Thread(thread.id.clone()))
            .collect::<Vec<_>>();
        if last.agent.is_some() {
            to.push(To::Other(last.id.clone()));
        }
        to
    }

    fn destination_name(&self, to: &To, full: bool) -> String {
        let id = match to {
            To::New | To::Other(_) => return "another agent".into(),
            To::Thread(id) => id,
        };
        let thread = self.comments.threads.iter().find(|t| t.id == *id);
        thread.map_or_else(String::new, |thread| {
            if thread.agent.is_none() {
                "another agent".into()
            } else if full {
                thread.full_name()
            } else {
                thread.agent_name()
            }
        })
    }

    /// Changes where the question goes, and says so in the prompt.
    fn direct_question(&mut self, all: &[(To, bool)], index: usize) {
        // Nobody has been asked about these lines yet.
        let first = all.iter().all(|(to, _)| match to {
            To::New => true,
            To::Other(_) => false,
            To::Thread(id) => {
                let mut threads = self.comments.threads.iter();
                threads.any(|thread| thread.id == *id && thread.agent.is_none())
            }
        });
        let (to, with_chat) = all[index % all.len()].clone();
        let (next, next_with_chat) = &all[(index + 1) % all.len()];
        let named = (all.len() > 1).then(|| {
            let name = |to: &To| {
                let short = self.destination_name(to, false);
                let alike = all
                    .iter()
                    .any(|(other, _)| other != to && self.destination_name(other, false) == short);
                if alike {
                    self.destination_name(to, true)
                } else {
                    short
                }
            };
            let chat = |to: &To, with_chat| match (first, with_chat) {
                (true, true) => "the agent's chat".into(),
                (true, false) => "new chat".into(),
                (false, true) => format!("{} with its chat", name(to)),
                (false, false) => name(to),
            };
            let other = match (!first && to == *next, next_with_chat) {
                (true, true) => "with its chat".into(),
                (true, false) => "new chat".into(),
                _ => chat(next, *next_with_chat),
            };
            let name = chat(&to, with_chat);
            [
                format!("💭 {name} (tab: {other}): "),
                format!("💭 {name}: "),
            ]
        });
        let draft = self.comments.threads.iter().find(|thread| {
            to == To::Thread(thread.id.clone()) && matches!(thread.state, State::Draft)
        });
        if let Some(prompt) = &mut self.prompt {
            prompt.label = named;
            if let Some(draft) = draft
                && prompt.text.is_empty()
            {
                prompt.text = draft.question.text.clone();
            }
        }
        self.comments.to = to;
        self.comments.with_chat = with_chat;
    }

    pub fn next_destination(&mut self, cx: &App) {
        let all = self.destinations(cx);
        let now = (self.comments.to.clone(), self.comments.with_chat);
        let current = all.iter().position(|to| *to == now);
        if !all.is_empty() {
            self.direct_question(&all, current.map_or(0, |index| index + 1));
        }
    }

    pub fn start_question(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.tab().selected_lines(cx).is_none()
            || (self.tab().page().is_none() && self.tab().path().is_none())
        {
            self.notice = "select lines of one file to ask about".into();
            return;
        }
        let all = self.destinations(cx);
        if all.is_empty() {
            self.notice = format!(
                "waiting for a reply ({} resolves)",
                Keys::name("space Q", cx)
            );
            return;
        }
        self.popup.scrolled = usize::MAX;
        self.prompt = Some(Prompt::new(PromptKind::Question, String::new()));
        self.direct_question(&all, 0);
    }

    pub fn ask(&mut self, text: String, cx: &mut Context<Self>) {
        let text = text.trim();
        let to = std::mem::take(&mut self.comments.to);
        let with_chat = std::mem::take(&mut self.comments.with_chat);
        let threads = &mut self.comments.threads;
        let existing = match &to {
            To::New => None,
            To::Thread(id) | To::Other(id) => threads.iter().position(|thread| thread.id == *id),
        };
        if text.is_empty() {
            if let (To::Thread(_), Some(i)) = (&to, existing)
                && matches!(threads[i].state, State::Draft)
            {
                if !threads[i].discard_draft() {
                    threads.remove(i);
                }
                self.notice = "unsent question removed".into();
                cx.notify();
            }
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let id = format!("{}-{:x}", process::id(), now.as_nanos());
        let mut target = None;
        if let (To::Thread(_), Some(i)) = (&to, existing) {
            let mut thread = threads.remove(i);
            match thread.state {
                State::Resolved { archived } => thread.closed = Some(archived),
                State::Answered(_) => {
                    thread.history = thread.messages();
                    thread.closed = None;
                    thread.answered = Some(std::mem::take(&mut thread.id));
                }
                // Still the same turn.
                State::Draft | State::Waiting => {}
            }
            thread.question.text = text.into();
            thread.with_chat = with_chat;
            thread.id = id.clone();
            thread.state = State::Draft;
            // It keeps the old one until it is sent, for when it is taken back.
            let known = !thread.may_be_other_agent();
            target = thread.agent.clone().filter(|_| known);
            // The latest one comes last.
            threads.push(thread);
        } else {
            let about = if let (To::Other(_), Some(i)) = (&to, existing) {
                // Without the other answer, so that this one does not follow it.
                let other = &threads[i];
                let question = Comment {
                    text: text.into(),
                    ..other.question.clone()
                };
                Some((question, other.diff.clone()))
            } else {
                self.tab()
                    .selected_lines(cx)
                    .and_then(|(buffer, rows)| self.new_comment(buffer, rows, text.into(), cx))
                    .map(|question| {
                        let page = self.tab().editor.read(cx).buffer().read(cx);
                        let file = question.buffer.read(cx).remote_id();
                        let diff = question.deleted.as_ref().and_then(|_| page.diff_for(file));
                        (question, diff)
                    })
            };
            let Some((question, diff)) = about else {
                self.notice = "no file to ask about".into();
                return;
            };
            self.comments.threads.push(Thread {
                diff,
                question,
                id: id.clone(),
                agent: None,
                restored: false,
                with_chat,
                state: State::Draft,
                task: None,
                history: Vec::new(),
                closed: None,
                answered: None,
            });
        }
        match (target, multiplexer::current()) {
            (None, Some(multiplexer)) => self.choose_agent(multiplexer, Some(id), cx),
            (agent, _) => self.send_question(id, agent, cx),
        }
        cx.notify();
    }

    pub(super) fn send_question(
        &mut self,
        id: String,
        agent: Option<Agent>,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self
            .comments
            .threads
            .iter_mut()
            .find(|t| t.id == id && matches!(t.state, State::Draft))
        else {
            return;
        };
        let background = agent.as_ref().is_some_and(Agent::in_background);
        let folder = if background {
            self.search_root.as_path()
        } else {
            agent.as_ref().map_or(Path::new(""), |a| a.folder.as_path())
        };
        let message = thread.message(folder, background, cx);
        thread.state = State::Waiting;
        thread.agent = agent.clone();
        thread.restored = false;
        let Some(agent) = agent else {
            cx.write_to_clipboard(ClipboardItem::new_string(message));
            self.notice = format!("question copied, paste into agent ({id})");
            return;
        };
        let with_chat = thread.with_chat;
        self.notice = match (background, with_chat) {
            (true, true) => format!("asking a copy of {}'s chat", thread.agent_name()),
            (true, false) => format!("asking {} in a new chat", thread.agent_name()),
            (false, _) => format!("asking {}", thread.agent_name()),
        };
        let root = self.search_root.clone();
        let sent = cx.background_spawn(async move {
            if background {
                let answer = fork::ask(agent, with_chat, &root, &message).await;
                answer.map(Some)
            } else {
                send(&agent, &message).map(|_| None)
            }
        });
        thread.task = Some(cx.spawn(async move |this, cx| {
            let sent = sent.await;
            this.update(cx, |this, cx| {
                let Some(thread) = this
                    .comments
                    .threads
                    .iter_mut()
                    .find(|t| t.id == id && matches!(t.state, State::Waiting))
                else {
                    return;
                };
                match sent {
                    Ok(Some(answer)) => {
                        this.receive_reply(&id, answer, cx);
                    }
                    Ok(None) => this.notice = format!("asked {}", thread.agent_name()),
                    Err(error) => {
                        thread.state = State::Draft;
                        if !background {
                            thread.agent = None;
                        }
                        this.notice = format!("question failed: {error:#}");
                    }
                };
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn receive_reply(&mut self, id: &str, text: String, cx: &mut Context<Self>) -> bool {
        let here = self.threads_here(cx);
        let here = here.iter().any(|i| self.comments.threads[*i].id == id);
        let threads = &mut self.comments.threads;
        let waiting = |t: &Thread| t.id == id && matches!(t.state, State::Waiting);
        let Some(index) = threads.iter().position(waiting) else {
            return false;
        };
        // The latest one comes last.
        threads[index..].rotate_left(1);
        let Some(thread) = threads.last_mut() else {
            return false;
        };
        let parsed = parse(&text, &self.project, cx);
        thread.state = State::Answered(Message {
            speaker: thread.full_name(),
            text,
            parsed: Some(parsed),
        });
        let path = &thread.question.path;
        let path = path.strip_prefix(&self.search_root).unwrap_or(path);
        let line = thread.location(cx).1.end;

        self.notice = format!(
            "{} replied at {}:{} ({} follow up, {} resolve)",
            thread.agent_name(),
            path.display(),
            line,
            Keys::name("space q", cx),
            Keys::name("space Q", cx)
        );
        if here {
            self.popup.scrolled = usize::MAX;
        }
        cx.notify();
        true
    }

    /// All of them on one page, where they can be read and followed up on. The archived ones are on
    /// a page of their own.
    pub fn show_discussions(
        &mut self,
        mut archived: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let threads = &self.comments.threads;
        let in_archive = threads.iter().filter(|thread| thread.is_archived()).count();
        if threads.is_empty() || (archived && in_archive == 0) {
            self.notice = if archived {
                "no archived discussions".into()
            } else {
                format!(
                    "no discussions yet ({} starts one)",
                    Keys::name("space q", cx)
                )
            };
            return;
        }
        archived |= in_archive == threads.len();
        // Unsaved edits move the lines, so they have to be back before those are looked up.
        // Only in files that the page shows, as those get a tab. Without one, the edits are lost.
        let waiting = threads
            .iter()
            .filter(|t| t.is_archived() == archived && t.question.place.is_some());
        let waiting = waiting.map(|t| (t.question.buffer.clone(), t.question.path.to_path_buf()));
        for (buffer, path) in waiting.collect::<Vec<_>>() {
            self.restore_unsaved(&buffer, &path, cx);
        }
        let threads = &self.comments.threads;
        let mut files = Vec::<Listed>::new();
        let mut first = None;
        for thread in threads.iter().filter(|t| t.is_archived() == archived) {
            let buffer = &thread.question.buffer;
            let text = buffer.read(cx);
            let rows = thread.question.rows(cx);
            let last = rows.end - 1;
            let range = Point::new(rows.start, 0)..Point::new(last, text.line_len(last));
            let order = (
                matches!(thread.state, State::Resolved { .. }),
                PathKey::for_buffer(buffer, cx),
                last,
            );
            if first.as_ref().is_none_or(|(known, _)| order < *known) {
                first = Some((order, text.anchor_before(Point::new(last, 0))));
            }
            let at = files.iter().position(|file| file.buffer == *buffer);
            let at = at.unwrap_or_else(|| {
                files.push(Listed {
                    buffer: buffer.clone(),
                    ranges: Vec::new(),
                    diff: None,
                });
                files.len() - 1
            });
            files[at].ranges.push(range);
            if thread.diff.is_some() {
                files[at].diff = thread.diff.clone();
            }
        }
        for file in &mut files {
            file.ranges.sort_by_key(|range| (range.start, range.end));
        }
        let kind = Page::Discussions { archived };
        let open = self.page_of(&kind);
        let refreshed = open == Some(self.tab().id());
        if !refreshed {
            self.remember_position(cx);
        }
        self.fill_page(open, kind, files, window, cx);
        // Someone who is on the page already keeps their place.
        if let Some((_, first)) = first
            && !refreshed
        {
            self.go_to_on_page(first, window, cx);
        }
        self.start_page(self.tab().id(), window, cx);
        if in_archive > 0 && !archived {
            self.notice = format!("{in_archive} archived not shown (:archived lists them)");
        }
    }

    /// Resolves all the discussions about the lines at the cursor.
    pub fn resolve_question(&mut self, cx: &mut Context<Self>) {
        self.close_discussions(false, cx);
    }

    /// Resolves them and keeps them out of the way, or shows them again.
    pub fn archive_question(&mut self, cx: &mut Context<Self>) {
        let here = self.threads_at_hand(cx);
        let threads = &mut self.comments.threads;
        if here.is_empty() || here.iter().any(|i| !threads[*i].is_archived()) {
            self.close_discussions(true, cx);
            return;
        }
        for i in here {
            threads[i].state = State::Resolved { archived: false };
        }
        self.notice = "back from the archive".into();
        cx.notify();
    }

    /// Deletes them, also from the session file. Nothing brings them back, so open ones need `open`.
    pub fn forget_discussions(&mut self, open: bool, cx: &mut Context<Self>) {
        cx.notify();
        let here = self.threads_at_hand(cx);
        let threads = &mut self.comments.threads;
        let is_open = |i: &usize| !matches!(threads[*i].state, State::Resolved { .. });
        if !open && here.iter().any(is_open) {
            self.notice = format!(
                "the discussion here is still open ({} deletes it anyway)",
                Keys::name(":forget!", cx)
            );
            return;
        }
        // From the end, as removing one moves the ones after it.
        for &i in here.iter().rev() {
            threads.remove(i);
        }
        self.notice = match here.len() {
            0 => "no discussion here".into(),
            1 => "discussion deleted".into(),
            count => format!("{count} discussions deleted"),
        };
    }

    fn close_discussions(&mut self, archive: bool, cx: &mut Context<Self>) {
        cx.notify();
        let here = self.threads_at_hand(cx);
        let threads = &mut self.comments.threads;
        let (mut kept, mut closed) = (0, 0);
        // From the end, as removing one moves the ones after it.
        for &i in here.iter().rev() {
            let thread = &mut threads[i];
            if matches!(thread.state, State::Draft) && !thread.discard_draft() {
                threads.remove(i);
                continue;
            }
            kept += 1;
            let resolved = matches!(thread.state, State::Resolved { .. });
            if !resolved || (archive && !thread.is_archived()) {
                thread.resolve(archive);
                closed += 1;
            }
        }
        let (done, next) = if archive {
            (
                "archived",
                format!("{} shows it again", Keys::name("space A", cx)),
            )
        } else {
            (
                "resolved",
                format!("{} to follow up", Keys::name("space q", cx)),
            )
        };
        self.notice = match (here.len(), kept, closed) {
            (0, ..) => "no discussion here".into(),
            (_, 0, _) => "unsent question removed".into(),
            (_, _, 0 | 1) => format!("discussion {done} ({next})"),
            _ => format!("{closed} discussions {done} ({next})"),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_names_once() {
        let list = |names: &[&str]| listed(names.iter().map(|name| name.to_string()));
        assert_eq!(list(&[]), "");
        assert_eq!(list(&["Claude"]), "Claude");
        assert_eq!(list(&["Claude", "Codex"]), "Claude & Codex");
        assert_eq!(list(&["Claude", "Codex", "Pi"]), "Claude, Codex & Pi");
        assert_eq!(list(&["Claude", "Codex", "Claude"]), "Claude ×2 & Codex");
    }
}
