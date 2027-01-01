# The loop

![You see what changed, ask about it and write comments in Paned. Then space M sends the comments to the agent, it edits the code, and you look again.](loop.svg)

You go around until you have nothing left to say. Then you commit.

The keys depend on the mode you use in Zed: helix, vim or neither. The book has a switch for it at the
top. <span class="no-switch">You are reading it without that switch, so these are helix's keys. Vim mode
has `] c` and `[ c` to go through the changes and `g r r` for references. With neither, it's mostly `alt`
instead of `space`, so `alt-q` to ask, and `paned --help` has the rest.</span>

## One round, as an example

Open the agent in one pane and `paned` in another one of the same herdr tab or tmux window, both in your
project. The first time, run `:trust` in Paned. Until then the project is restricted, without language
servers or git.

1. You are writing a Tetris. You ask the agent to add the T piece, and a function that tells if a piece fits
   on the board. You press `space F` in Paned, and it jumps to each change as it lands on disk. Any key
   stops it.

   ![The agent edits src/piece.rs, and Paned shows the new lines](round-1.png)

2. The agent is done. `space G` puts all the changes on one page. In `src/piece.rs` the board and the piece
   are both a `Vec<Vec<u8>>`, which looks a bit off to you.

   <img src="round-2.png" width="568" alt="The changes in src/main.rs and src/piece.rs on one page">

3. You select the two lines, press `space q` and ask if this isn't primitive obsession. The answer appears next
   to the code: yes, mildly. You could swap the board and the piece and it would still compile, so they could
   each get a type.

   <img src="round-3.png" width="568" alt="The question and the answer in a box above the two lines">

4. You agree, but you'd rather call the piece a shape. On the same lines, you press `space m` and type "yes, do
   that, but call it Shape". The discussion goes along, so the agent knows what "that" is.

   <img src="round-4.png" width="568" alt="Typing the comment at the bottom, with the discussion still shown">

5. You keep reading. `t` is a bit short for a function name, so you comment on that too.

   <img src="round-5.png" width="568" alt="Both comments next to their lines, and 2 comments to send in the bottom bar">

6. `space M` sends both comments to the agent in one message. The page updates as the fixes arrive, or you
   press `space F` again to follow them.

   ![The agent added Board and Shape and renamed the function, and the page shows it](round-6.png)

Step 4 is the one to remember. The agent doesn't see your questions or their answers, unless you comment
on them. So you can ask as much as you want, and it only hears about what has to change.
