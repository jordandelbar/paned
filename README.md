# paned

If you like Zed like I do but you think the IDE is not the main vehicle for software
engineering anymore, and you use herdr then it might make sense for you to try this.

## What it is

Zed's editor in a terminal, and only the editor. I run it in a herdr pane next to a coding agent.
It has Zed's vim and helix modes, and reads your Zed settings, theme, keymap and language servers.

- `space F` follows what the agent changes on disk.
- `space g` lists the changed files, and `] g` goes through the changes (`] c` in vim mode).
- `space G` shows all the changes on one page, whatever file they are in. You can edit them there, and `:w` saves every file you touched on it. `g space` (or enter) opens the file on that line.
- `space /` searches the whole project while you type, and puts the results on a page like that one. `:%s//new/g` then replaces them in all the files.
- `space m` comments on the selected lines, also on these pages and on removed lines, and `space M` sends the comments to the agent.

If you use neither vim nor helix mode in Zed, you get a plain editor here too. Then it's `alt`
instead of `space` (`alt-m` to comment, `alt-M` to send), `ctrl-s` to save and `ctrl-q` to quit.

`paned --help` has all the other keys.

## Install

You need Rust and git. In this folder, run:

    cargo install --path . --locked

Cargo downloads Zed's source by itself, so the first build is long. If a system library is missing,
[Zed's script](https://github.com/zed-industries/zed/blob/653d9b9fb1201edc55902db5996e190e260f720c/script/linux)
installs what it needs.

## Good to know

- I only use it on Linux.
- It doesn't download language servers. Zed has to have them already, or they are on your `PATH`.
- I can't promise support for this project. If something is missing for you, fork it and make it
  yours.

## License

[GPL-3.0-or-later](LICENSE), like Zed. This is not an official Zed project.
