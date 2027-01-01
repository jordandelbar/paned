<div align="center">

![](docs/icon.svg)

# Paned

</div>

If you like Zed like I do but you think the IDE is not the main vehicle for software
engineering anymore, and you use herdr then it might make sense for you to try this.

Paned is Zed's editor in a terminal, and only the editor. You run it in a herdr pane next to a coding
agent, to read what it writes, ask about it and send comments back.

![Paned next to pi in herdr: following its changes, reviewing them on one page, sending a comment back and seeing the fix arrive](docs/demo.gif)

- **See what the agent does**: `space F` jumps to each change as it lands, and `space G` shows all of them
  on one page that you can edit.
- **Ask about any line**: `space q` gets you an answer next to the code. With Claude Code and Codex, the
  agent that writes the code is not disturbed.
- **Send comments back**: `space m` comments on the selected lines, and `space M` sends them all to the agent.
- **Keep your Zed setup**: your theme, keymap and language servers, with vim mode, helix mode or neither.

## Try it

On Linux, or on a Mac with Apple silicon:

    curl -fsSL https://raw.githubusercontent.com/jordandelbar/paned/main/install.sh | sh

Or with Nix, without installing anything:

    nix run github:jordandelbar/paned

Then run `paned` in your project, next to your agent.

## Guide

- [Why paned](book/src/why.md), and when it's not worth it
- [The loop](book/src/loop.md): one round of review, from the first change to the fix
- [Install](book/src/install.md): updating, Nix flakes, building from source
- [Good to know](book/src/good-to-know.md): trust, language servers, what it doesn't do

`paned --help` has all the keys.

## License

[GPL-3.0-or-later](LICENSE), like Zed. This is not an official Zed project.
