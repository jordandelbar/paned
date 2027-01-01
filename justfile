install:
    cargo install --path . --locked

test *args:
    cargo nextest run {{ args }}

test-fast *args:
    cargo nextest run -E 'not binary(screens) and not test(/^lsp$/)' {{ args }}

smoke *args:
    cargo nextest run --test smoke {{ args }}

screens *args:
    cargo nextest run --test screens {{ args }}
