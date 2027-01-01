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

1. You ask the agent to wait only 100 ms between retries, and to print each one. You press `space F` in
   Paned, and it jumps to each change as it lands on disk. Any key stops it.

   ![The agent edits src/retry.rs, and Paned shows the old and the new line](round-1.png)

2. The agent is done. `space G` puts all the changes on one page. In `src/retry.rs` you see that it waits
   100 ms every time.

   <img src="round-2.png" width="568" alt="The changes in src/client.rs and src/retry.rs on one page">

3. You select that line, press `space q` and ask what happens if the server is down for a minute. The answer
   appears under the code: the request fails, because all the retries are used up long before that.

   <img src="round-3.png" width="568" alt="The question and the answer in a box below the line">

4. That settles it. On the same line, you press `space m` and type "double the wait each time, up to 10 s".
   The discussion goes along with the comment.

   <img src="round-4.png" width="568" alt="Typing the comment at the bottom, with the discussion still shown">

5. You keep reading. In `src/client.rs` it only prints "retry", so you comment on that too.

   <img src="round-5.png" width="568" alt="Both comments next to their lines, and 2 comments to send in the bottom bar">

6. `space M` sends both comments to the agent in one message. The page updates as the fixes arrive, or you
   press `space F` again to follow them.

   ![The agent has made both changes, and the page shows them](round-6.png)

Step 4 is the one to remember. The agent doesn't see your questions or their answers, unless you comment
on them. So you can ask as much as you want, and it only hears about what has to change.
