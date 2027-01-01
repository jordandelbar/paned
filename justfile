# Passes arguments on as they are, so that filters can have spaces.
set positional-arguments

install:
    cargo install --path . --locked

test *args:
    cargo nextest run "$@"

test-fast *args:
    cargo nextest run -E 'not binary(screens) and not test(/^lsp$/)' "$@"

smoke *args:
    cargo nextest run --test smoke "$@"

screens *args:
    cargo nextest run --test screens "$@"

book:
    mdbook serve book --open
