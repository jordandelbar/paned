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

1. You ask the agent to retry failed requests. You press `space F` in Paned, and it jumps to each
   change as it lands on disk. Any key stops it.
2. The agent is done. `space G` puts all the changes on one page. In `src/retry.rs` you see that it waits
   100 ms between attempts, always the same.
3. You select those lines, press `space q` and type "what happens if the server is down for a minute?"
   The answer appears under the code: all the clients come back at the same time, every 100 ms.
4. That settles it. On the same lines, you press `space m` and type "double the wait after each attempt, up
   to 5 s, and add some jitter". The discussion goes along with the comment.
5. You keep reading. Further down a test has a bad name, so you comment on that too.
6. `space M` sends both comments to the agent in one message. You press `space F` again and watch the
   fixes arrive.

Step 4 is the one to remember. **The agent doesn't see your questions or their answers, unless you comment
on them.** So you can ask as much as you want, and it only hears about what has to change.
