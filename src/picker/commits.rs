use std::{
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context as _, Result, bail};
use gpui::{App, AppContext as _, Context, Entity, SharedString};
use project::git_store::Repository;

use super::{Kind, Match, Picker, Target};
use crate::{
    app::Root,
    features::overview::Since,
    render::popup::{self, Look},
};

const LIMIT: usize = 10_000;

struct Commit {
    id: String,
    short: String,
    subject: String,
}

fn git(folder: &Path, arguments: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .current_dir(folder)
        // A project that is not trusted must not get to run programs of its own.
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "log.showSignature=false",
        ])
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .context("running git")?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        bail!("{}", error.lines().next().unwrap_or("git failed"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn log(folder: &Path, count: usize, from: &str) -> Result<Vec<Commit>> {
    let count = format!("--max-count={count}");
    let format = "--format=%H%x00%h%x00%s";
    let listed = git(
        folder,
        &["log", "--first-parent", &count, format, from, "--"],
    )?;
    let commits = listed.lines().filter_map(|line| {
        let mut fields = line.splitn(3, '\0').map(str::to_string);
        Some(Commit {
            id: fields.next()?,
            short: fields.next()?,
            subject: fields.next()?,
        })
    });
    Ok(commits.collect())
}

struct Listed {
    /// The latest ones, newest first.
    commits: Vec<Commit>,
    /// Where among them the branch left `main`.
    fork: Option<usize>,
    limited: bool,
}

fn list(folder: &Path, main: Option<&str>) -> Result<Listed> {
    let mut commits = log(folder, LIMIT + 1, "HEAD")?;
    let limited = commits.len() > LIMIT;
    commits.truncate(LIMIT);
    // There is none if the two have nothing in common.
    let fork =
        main.and_then(|main| git(folder, &["merge-base", "--end-of-options", main, "HEAD"]).ok());
    let Some(fork) = fork else {
        return Ok(Listed {
            commits,
            fork: None,
            limited,
        });
    };
    let fork = fork.trim();
    if !commits.iter().any(|commit| commit.id == fork) {
        commits.extend(log(folder, 1, fork)?);
    }
    let fork = commits.iter().position(|commit| commit.id == fork);
    Ok(Listed {
        commits,
        fork,
        limited,
    })
}

fn describe(
    repository: &Entity<Repository>,
    commits: Vec<Commit>,
    fork: Option<(usize, SharedString)>,
) -> Vec<Match> {
    let labels = (0..commits.len()).map(|index| match &fork {
        Some((fork, main)) if *fork == index => main.to_string(),
        _ if index == 0 => "last".into(),
        _ => format!("{} back", index + 1),
    });
    let labels = labels.collect::<Vec<_>>();
    let width = labels.iter().map(|label| label.chars().count()).max();
    let width = width.unwrap_or(0);
    let commits = commits.into_iter().zip(labels).enumerate();
    let entries = commits.map(|(index, (commit, label))| {
        let main = fork.as_ref().filter(|(fork, _)| *fork == index);
        let since = Since {
            repository: repository.clone(),
            // By name, so that it is still right after a rebase.
            base: main.map_or_else(|| commit.id.into(), |(_, main)| main.clone()),
            from_fork: main.is_some(),
            name: main.map_or_else(|| commit.short.clone(), |(_, main)| main.to_string()),
        };
        let name = format!("{label:<width$}  {}", commit.short);
        Match::new(name, Target::Since(since))
            .with_details(popup::text(&commit.subject, Look::default()))
    });
    entries.collect()
}

impl Root {
    /// Of the file that is looked at, as a project can have several.
    fn repository(&self, cx: &App) -> Option<Entity<Repository>> {
        let store = self.project.read(cx).git_store().read(cx);
        let here = self.cursor(cx).and_then(|(buffer, _)| {
            store.repository_and_path_for_buffer_id(buffer.read(cx).remote_id(), cx)
        });
        here.map(|(repository, _)| repository)
            .or_else(|| store.active_repository())
    }

    pub fn pick_commit(&mut self, cx: &mut Context<Self>) {
        let Some(repository) = self.repository(cx) else {
            self.notice = "no git repository here".into();
            cx.notify();
            return;
        };
        let folder = repository.read(cx).work_directory_abs_path.clone();
        let main = repository.update(cx, |repository, _| repository.default_branch(true));
        cx.spawn(async move |this, cx| {
            let main = main.await.ok().and_then(Result::ok).flatten();
            let name = main.clone();
            let listed = cx
                .background_spawn(async move { list(&folder, name.as_deref()) })
                .await;
            this.update(cx, |this, cx| {
                cx.notify();
                // Someone went on to something else in the meantime.
                if this.picker.is_some() || this.prompt.is_some() {
                    return;
                }
                match listed {
                    Ok(Listed {
                        commits,
                        fork,
                        limited,
                    }) => {
                        let entries = describe(&repository, commits, fork.zip(main));
                        let mut picker = Picker::new(Kind::Commits, entries);
                        picker.selected = fork.unwrap_or(0);
                        picker.limited = limited;
                        this.picker = Some(picker);
                    }
                    Err(error) => this.notice = format!("cannot list the commits: {error:#}"),
                }
            })
            .ok();
        })
        .detach();
    }
}
