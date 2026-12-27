# paned

If you like Zed like I do but you think the IDE is not the main vehicle for software
engineering anymore, and you use herdr then it might make sense for you to try this.

Paned is Zed's editor in a terminal, and only the editor. I run it in a herdr pane next to a coding
agent, to follow what it does, review it and send comments back.

![Following an agent's changes, reviewing them on one page, commenting, then search and replace](docs/demo.gif)

## Features

- **Follow the agent**: `space F` jumps to each change as it lands on disk.
- **Review everything on one page**: `space G` shows all the changes since the last commit, whatever
  file they are in. You can edit them there, and `:w` saves every file you touched.
- **Comment for the agent**: `space m` comments on the selected lines, also on removed ones, and
  `space M` sends all your comments to the agent in herdr.
- **Search while you type**: `space /` searches the whole project and puts the results on a page like
  that one. `:%s//new/g` then replaces them in all the files.
- **Your Zed setup**: it uses Zed's real editor with its vim and helix modes, and reads your settings,
  theme, keymap and language servers.
- **Picks up where you left**: your open files and unsent comments come back, and so do unsaved edits
  if the terminal was closed.

If you use neither vim nor helix mode in Zed, you get a plain editor here too. Then it's `alt`
instead of `space` (`alt-m` to comment, `alt-M` to send), `ctrl-s` to save and `ctrl-q` to quit.

`paned --help` has all the keys.

## Install

On Linux with an x86_64 processor, download the binary:

    curl -LO https://github.com/jordandelbar/paned/releases/download/v0.1.0/paned-v0.1.0-x86_64-linux.tar.xz
    tar -xf paned-v0.1.0-x86_64-linux.tar.xz
    install -Dm755 paned-v0.1.0-x86_64-linux/paned ~/.local/bin/paned

`~/.local/bin` has to be on your `PATH`. It needs glibc 2.35 or later, so Ubuntu 22.04, Debian 12 or
anything more recent. Then run `paned` in your project.

### From source

You need Rust and git:

    git clone https://github.com/jordandelbar/paned
    cd paned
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
