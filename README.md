<div align="center">

![](docs/icon.svg)

# Paned

</div>

If you like Zed like I do but you think the IDE is not the main vehicle for software
engineering anymore, and you use herdr then it might make sense for you to try this.

Paned is Zed's editor in a terminal, and only the editor. I run it in a herdr pane next to a coding
agent, to follow what it does, review it and send comments back.

![Paned next to pi in herdr: following its changes, reviewing them on one page, sending a comment back and seeing the fix arrive](docs/demo.gif)

## Features

- **Follow the agent**: `space F` jumps to each change as it lands on disk.
- **Review everything on one page**: `space G` shows all the changes since the last commit, whatever
  file they are in, and keeps up when files change or you go to another commit. You can edit them there,
  and `:w` saves every file you touched.
- **Review what is already committed**: `space L` lists the commits and shows everything that changed
  since the one you pick, on a page like that one. It starts at the point where the branch left main.
- **Skip what you need not review**: on those pages `:only src/ *.rs !*.lock` shows only some of the
  files, and `:only` shows them all again. The tab says how many there are.
  `space g` lists the files on the page and goes to the one you pick.
- **Inspect any commit or patch**: pipe a unified diff into `paned --diff` for a read-only view with
  syntax highlighting and word-level diffs, or `paned --send-diff` to update a `[diff]` tab in an
  already-running `paned` in the same herdr tab, space or project.
- **Comment for the agent**: `space m` comments on the selected lines, also on removed ones, and
  `space M` sends all your comments to the agent in herdr.
- **Search while you type**: `space /` searches the whole project and puts the results on a page like
  that one. `:%s//new/g` then replaces them in all the files.
- **Read markdown**: `space v` shows the markdown file in [mddog](https://mddog.dev), and `q` there brings
  you back.
- **Your Zed setup**: it uses Zed's real editor with its vim and helix modes, and reads your settings,
  theme, keymap and language servers.
- **Picks up where you left**: your open files and unsent comments come back, and so do unsaved edits
  if the terminal was closed.

![Searching the project while typing, then replacing in every file](docs/search.gif)

If you use neither vim nor helix mode in Zed, you get a plain editor here too. Then it's `alt`
instead of `space` (`alt-m` to comment, `alt-M` to send), `ctrl-s` to save and `ctrl-q` to quit.

`paned --help` has all the keys.

## Discuss the code with an agent

Run `cargo run --locked -- src/features/ipc.rs` next to a local agent. Select some code and press
`space q` (`alt-q` in plain mode). Try "Why should a matching tab outrank a matching project?"
Press Enter to ask.

With Claude Code, Codex, pi, Antigravity (`agy`) or Mistral Vibe, a new chat answers. It gets your
question and the selected lines, and can read the project but not change it. Antigravity and Vibe can
open files but not search in them, as they only search with commands. It has not seen why the code
was written, so it says when it is guessing. To ask about that, press `tab` after `space q`: the
answer then comes from a copy of the chat that is open in the agent's terminal, which itself stays
untouched. This sends the whole chat along, so it can use a lot of tokens in a long one. A follow-up
gets the earlier answers, and goes to a new chat again unless you press `tab`. The box says which
chat each answer is from.

Antigravity saves every chat, so Paned removes the one that answered from its list again. Pi does not
say which chat it has open, so `tab` needs the end of the chat on its screen, or a chat with a name
(`/name`).

On failure, `space q` opens the question for retry, and an empty one removes it.

Other agents are labeled `visible in terminal` in the picker. Selecting one sends the prompt
and reply command to its pane. Outside herdr, Paned copies that prompt to the clipboard.
Use `space M` to send queued review comments to the interactive agent as usual.

A selection inside a discussion follows up on it. A larger one starts a new discussion. Comments
work the same way: a selection inside one edits it, and a larger one starts a new comment.

For a second opinion on the same lines, press `tab` after `space q` until it says another agent,
such as a reviewer next to the one that wrote the code. It does not see the first answer. The box then shows
both discussions, `tab` chooses which one to follow up on, and `space Q` resolves them all.

The answer appears below the last of the selected lines, so that the code stays in view. `] q` and
`[ q` go to the next and the previous discussion in the file (vim and helix mode only).
Use `ctrl-d` and `ctrl-u` to scroll. Press `space q` there to follow up. Press `space Q` (`alt-Q` in
plain mode) or use `:resolve` to resolve the discussion. The light blue highlight changes to slate
with a checkmark. The conversation remains visible while the cursor is on the last of those lines.
Sending a follow-up reopens it.

Once you are done with a discussion, `space A` (`alt-A` in plain mode) archives it: no box opens on
those lines any more, and only a small marker is left. Press it again to bring the discussion back.

`space t` (`alt-t` in plain mode) shows the code of all your discussions on one page, where you can
read them, follow up and resolve them. Press it again there to bring the page up to date. `:archived`
does the same for the archived ones.

The bottom bar shows 💬 for unsent comments and 💭 for open discussions. Each discussion counts
once, even after multiple follow-ups. Resolving it removes it from the count.

Discussions stay in memory until you quit, so `:q` warns while some are open. They remain separate
from comments queued for `space M`.

## Install

On Linux (x86_64 or ARM) and on a Mac with Apple silicon:

    curl -fsSL https://raw.githubusercontent.com/jordandelbar/paned/main/install.sh | sh

It puts the [latest release](https://github.com/jordandelbar/paned/releases/latest) in `~/.local/bin`,
which has to be on your `PATH`. Run it again to update. On Linux you need glibc 2.35 or later, so Ubuntu
22.04, Debian 12 or anything more recent. On a Mac you need macOS 12. Then run `paned` in your project.

### With Nix

To try it without installing anything:

    nix run github:jordandelbar/paned

To keep it:

    nix profile install github:jordandelbar/paned

Or in a flake, add `paned.url = "github:jordandelbar/paned"` to your inputs, and
`inputs.paned.packages.${system}.default` to your packages. It's the same binary as in the
release, so nothing gets compiled.

### From source

You need Rust and git:

    git clone https://github.com/jordandelbar/paned
    cd paned
    cargo install --path . --locked

Cargo downloads Zed's source by itself, so the first build is long. If a system library is missing,
[Zed's script](https://github.com/zed-industries/zed/blob/653d9b9fb1201edc55902db5996e190e260f720c/script/linux)
installs what it needs.

## Settings

Paned has one setting of its own, in Zed's `settings.json` or in the `.zed/settings.json` of a project
that you trust: the program for `space v`. It gets the path of the file as its last argument, and is
`mdd` (mddog) if you leave it out:

    "paned": { "markdown_viewer": ["glow", "-p"] }

## Good to know

- I only use it on Linux. The macOS build is only tested in CI.
- Projects open in restricted mode (no `.zed/settings.json` or language servers) until you run
  `:trust`, pass `--trust` for one session, or set `"session": { "trust_all_worktrees": true }` in
  Zed's `settings.json`.
- It doesn't download language servers. Zed has to have them already, or they are on your `PATH`.
- I can't promise support for this project. If something is missing for you, fork it and make it
  yours.

## License

[GPL-3.0-or-later](LICENSE), like Zed. This is not an official Zed project.
