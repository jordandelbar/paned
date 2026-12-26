# Refactoring plan

Smells are named after Martin Fowler's catalog. Line numbers are from commit `9333df42`.
Nothing here changes what zedlib does, except for the bug marked below.

## Steps

Each step is one or more small commits. All suites and reference screens must pass after each one.

- [x] 0. Characterization tests
- [x] 1. Small types: prompt, vim mode, positions, problem kind
- [x] 2. Picker: one enum for its kinds, and real fields for its entries
- [x] 3. Split `render::frame`: first work out what to show, then draw it
- [x] 4. Take `Root` apart, one feature at a time
- [x] 5. Move files into the target shape

## 0. Characterization tests

`./test.sh` runs everything at once: the unit tests, the 8 suites, and `./screens.sh`.

`screens.sh` compares whole screens, with their colors and cursor, to the ones in `screens/`:
every list, box, prompt and mode, the lists and boxes also in a narrow pane. They were recorded
from the version before refactoring and must stay identical. After a change that is meant to be
seen, `./screens.sh record` replaces them, and `jj diff` shows what changed.

The suites share their helpers in `smoke-lib.sh`. `BINARY=<path>` tests another build.

## Worst smells

### Long Method: `render::frame` (`src/render.rs:186`, 591 lines)

Nearly every feature goes through it. It gathers the editor's state, scans the errors, paints each
cell, places comments, builds the bottom bar and chooses which box to show. It also has side
effects: it scrolls the code to the selected symbol, and stores where the box was drawn.

Fix: Extract Function, Split Phase.

Step 3 did this in `src/render/`. `view.rs` works out what to show, and `rows.rs`, `status.rs`,
`boxes.rs`, `lists.rs` and `welcome.rs` each draw one part of the screen on a `Canvas`. The side
effects are still there: `boxes.rs` scrolls the code to the selected symbol, and boxes store where
they were drawn, for the mouse.

### Large Class: `Root` (`src/main.rs:153`, 25 fields)

11 of the 15 files add methods to it, and most of them use its fields directly. The files are
split, but the code is not modular. These fields only make sense together:

- `tabs`, `active`
- `search`, `origin`
- `show_hints`, `hint_timer`
- `session`, `whole_session`, `restoring`

Fix: Extract Class.

Step 4 did this with `Tabs`, `Changes`, `Search`, `Hints` and `Session`, each with private fields
in the file of its feature. `Root` now has 19 fields. It still holds what many features share: the
project, the open list, the prompt and the message in the status line. Features are still written
as methods on `Root`, as they need those.

### Flags instead of kinds: `Picker` (`src/picker.rs`)

One struct serves eight lists, told apart by `changes`, `problems`, `project_symbols`, or whether
`symbols` or `agents` is empty. Nothing stops two from being set at once, and a new list needs
edits in four or five places (Shotgun Surgery).

Fix: one enum, where each kind holds its own data.

Step 2 did this with `Kind`. An entry now has a name, details with their colors, and a `Target`
that says what Enter does with it.

## Primitive Obsession

| Where | Now | Should be |
|---|---|---|
| Prompt, `src/main.rs:172` | `(char, String)`: `'c'` comment, `'r'` rename, `'p'` project search | `enum PromptKind` |
| Vim mode, 5 files | text such as `"helix_normal"`, checked with `starts_with` | `enum Mode` with `is_normal()`, `is_selecting()` |
| Positions | number pairs: `(x, y)`, `(row, column)`, `(columns, rows)` | `Cell`, `TextPosition`, `Size` |
| List entries, `src/picker.rs` | one string, split on two spaces to find the path again | path, place and detail |
| Chosen agent, `src/comments.rs` | its address stored as a file path | an entry type of its own |
| Notices, about 40 places | plain text | `info` and `error` helpers |

Step 1 did the first three rows. Positions use types that Zed already has: `DisplayPoint` in the
text, and gpui's `Point` and `Size` for cells. Notices stay plain text, as nothing treats an error
differently from other messages. Step 2 did the list entries and the chosen agent.

Bug, fixed in its own commit: `space e` cut off the name of a file that has two spaces in it,
because list entries were split on them.

## Other smells

- Long Method: `open` (`src/main.rs:928`, 185 lines), `picker_frame` (124), `draw_popup` (121),
  `popup::markdown` (114), `handle_event` (107). All split up. The longest function left is
  `render` in `src/app/keys.rs` (93), a list of actions.
- Duplicated Code: waiting and then updating the window (done, `Root::after`), names and colors of
  errors and warnings (done), the "bad pattern" message (done), box borders in `draw_popup` and
  `draw_symbols` (done).
- Data Clumps: `out`, `colors`, `columns`, `text_rows` and `bar_rows` go through the drawing code
  together. Introduce a `Canvas` (done).
- Flag Arguments: `save(all, force, quit)`, `set_search`, `search_selection` (done: `Save`, `Case`,
  and one function each for `*` in Vim and in Helix).
- Temporary Field: `seen`, `news` and `fresh` are on every tab, only follow mode uses them (done,
  `follow::News` owns them).
- Feature Envy: substitute, search and mouse mostly work on the active tab's editor. `Tab` should
  offer `cursor()`, `go_to()` and so on (done for these two).

## Leave alone

- `clipboard.rs` looks like a Middle Man, but gpui requires those methods.
- `substitute.rs` has the best shape of all files.
- The keymap and action tables are long, but only lists.

## Shape

    main.rs     arguments, the terminal and the event loop
    app.rs      Root
    app/        start-up, keys, input, mouse, commands, prompt, tabs
    features/   changes, comments, edits, follow, hints, navigation, problems, search, session,
                substitute
    picker.rs   the list itself
    picker/     what fills it: files, changes, problems, symbols
    render.rs   one frame
    render/     canvas, text rows, bottom bar, lists, boxes, docs, welcome
    zed/        clipboard, config, extensions, vim mode

Each feature owns its state, and others reach it through a few functions instead of through
`Root`'s fields.
