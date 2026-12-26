# zedlib

If you like Zed like I do but you think the IDE is not the main vehicle for software
engineering anymore, and you use herdr then it might make sense for you to try this.

## What it is

Zed's editor in a terminal, and only the editor. I run it in a herdr pane next to a coding agent.
It has Zed's vim and helix modes, and reads your Zed settings, theme, keymap and language servers.

- `space F` follows what the agent changes on disk.
- `space g` lists the changed files, and `] g` goes through the changes (`] c` in vim mode).
- `space m` comments on the selected lines, and `space M` sends the comments to the agent.

`zedlib --help` has all the other keys.

## Install

You need Zed's source in a folder called `zed`, next to this one, at the commit I build with:

    git clone https://github.com/zed-industries/zed
    git -C zed checkout 653d9b9fb1201edc55902db5996e190e260f720c
    cd zedlib
    cargo install --path . --locked

If a system library is missing, run `zed/script/linux`. The first build is long.

## Good to know

- I only use it on Linux.
- It doesn't download language servers. Zed has to have them already, or they are on your `PATH`.
- I can't promise support for this project. If something is missing for you, fork it and make it
  yours.

## License

[GPL-3.0-or-later](LICENSE), like Zed. This is not an official Zed project.
