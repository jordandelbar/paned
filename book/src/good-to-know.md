# Good to know

`paned --help` has all the keys. This page is about the rest.

## Your Zed setup

Paned uses Zed's real editor with its vim and helix modes. It reads your settings, theme and keymap from
Zed's own config, also when you change them while it runs. If you use neither vim nor helix mode, you get
a plain editor.

It doesn't download language servers. Zed has to have them already, or they are on your `PATH`.

## herdr or tmux

Paned finds the agents next to it through herdr or tmux. I use herdr, and tmux works too, with a few
differences:

- You need tmux 3.7 or later to send comments. Questions that are answered
  [next to the code](ask.md) also work with an older one.
- It only finds Claude Code, Codex, pi, Antigravity and Mistral Vibe, because tmux doesn't know what an agent
  is and Paned goes by the name of the program.
- If you run tmux inside herdr, Paned only looks in tmux.

## Trust

Projects open in restricted mode until you trust them: no `.zed/settings.json`, language servers or git.
There are three ways to do it:

- `:trust` trusts this project from now on, and `:untrust` takes it back.
- `paned --trust` is for one session.
- `"session": { "trust_all_worktrees": true }` in Zed's `settings.json` trusts everything.

## Search and replace

`space /` searches the whole project while you type, and `enter` puts the results on one page. You can edit
them there like the changes. `:%s//new/g` replaces what you searched for in all the files, and `:w` saves
them.

[![Searching the project while typing, then replacing in every file](search.gif)](search.gif)

## Read markdown

`space v` shows the markdown file in [mddog](https://mddog.dev), and `q` there brings you back. To use
another program, name it in Zed's `settings.json`, or in the `.zed/settings.json` of a project that you
trust. It gets the path of the file as its last argument:

```json
"paned": { "markdown_viewer": ["glow", "-p"] }
```

This is the only setting that Paned has of its own.

## When you close it

Your open files and unsent comments come back the next time. So do unsaved edits if the terminal was
closed. Discussions don't.
