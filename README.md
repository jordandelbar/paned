# paned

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
- **Inspect any commit or patch**: pipe a unified diff into `paned --diff` for a read-only view with
  syntax highlighting and word-level diffs, or `paned --send-diff` to update a `[diff]` tab in an
  already-running `paned` in the same herdr tab, space or project.
- **Comment for the agent**: `space m` comments on the selected lines, also on removed ones, and
  `space M` sends all your comments to the agent in herdr.
- **Search while you type**: `space /` searches the whole project and puts the results on a page like
  that one. `:%s//new/g` then replaces them in all the files.
- **Your Zed setup**: it uses Zed's real editor with its vim and helix modes, and reads your settings,
  theme, keymap and language servers.
- **Picks up where you left**: your open files and unsent comments come back, and so do unsaved edits
  if the terminal was closed.

![Searching the project while typing, then replacing in every file](docs/search.gif)

If you use neither vim nor helix mode in Zed, you get a plain editor here too. Then it's `alt`
instead of `space` (`alt-m` to comment, `alt-M` to send), `ctrl-s` to save and `ctrl-q` to quit.

`paned --help` has all the keys.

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
