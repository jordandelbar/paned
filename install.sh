#!/bin/sh
# Installs the latest release of paned in ~/.local/bin.
set -eu

fail() {
  echo "paned: $1" >&2
  exit 1
}

# In a function, so that a download that stops halfway runs nothing.
main() {
  [ "$(uname -sm)" = "Linux x86_64" ] || fail "there is only a build for Linux on x86_64, see the README to build it yourself"

  releases=https://github.com/jordandelbar/paned/releases
  latest=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$releases/latest")
  tag=${latest##*/}
  case $tag in v*) ;; *) fail "no release found" ;; esac
  name=paned-$tag-x86_64-linux

  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  cd "$work"
  echo "downloading paned $tag"
  curl -fsSLO "$releases/download/$tag/$name.tar.xz"
  curl -fsSLO "$releases/download/$tag/$name.tar.xz.sha256"
  sha256sum -c "$name.tar.xz.sha256" >/dev/null || fail "the download is damaged, try again"
  tar -xf "$name.tar.xz"
  "$name/paned" --help >/dev/null || fail "it does not run here, it needs glibc 2.35 or later"

  mkdir -p "$HOME/.local/bin"
  # Replacing the file instead of writing into it also works while paned runs.
  cp "$name/paned" "$HOME/.local/bin/.paned-new"
  mv "$HOME/.local/bin/.paned-new" "$HOME/.local/bin/paned"
  echo "installed in ~/.local/bin/paned"
  case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) echo "add ~/.local/bin to your PATH to run it" ;;
  esac
}

main
