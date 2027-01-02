# Install

On Linux (x86_64 or ARM) and on a Mac with Apple silicon:

```sh
curl -fsSL https://raw.githubusercontent.com/jordandelbar/paned/main/install.sh | sh
```

It puts the [latest release](https://github.com/jordandelbar/paned/releases/latest) in `~/.local/bin`,
which has to be on your `PATH`. Run it again to update.

On Linux you need glibc 2.35 or later, so Ubuntu 22.04, Debian 12 or anything more recent. On a Mac you
need macOS 12. I only use it on Linux, and the macOS build is only tested in CI.

Then run `paned` in your project.

## With Nix

This needs [flakes](https://wiki.nixos.org/wiki/Flakes). If they are off, add
`experimental-features = nix-command flakes` to `~/.config/nix/nix.conf`.

To try it without installing anything:

```sh
nix run github:jordandelbar/paned
```

To keep it:

```sh
nix profile install github:jordandelbar/paned
```

Or in a flake, add `paned.url = "github:jordandelbar/paned"` to your inputs, and
`inputs.paned.packages.${system}.default` to your packages. It's the same binary as in the release, so
nothing gets compiled.

## From source

You need Rust and git:

```sh
git clone https://github.com/jordandelbar/paned
cd paned
cargo install --path . --locked
```

Cargo downloads Zed's source by itself, so the first build is long. If a system library is missing,
[Zed's script](https://github.com/zed-industries/zed/blob/653d9b9fb1201edc55902db5996e190e260f720c/script/linux)
installs what it needs.
