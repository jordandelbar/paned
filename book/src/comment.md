# Send comments back

`space m` comments on the selected lines. Nothing is sent yet: the comment stays next to the code, and
the 💬 in the bottom bar counts them. Press `space m` there again to change it, or empty it to remove it.
A larger selection starts a new comment.

[![Commenting on a discussion and on another line, sending both to Claude Code and watching the fixes](comment.gif)](comment.gif)

`space M` sends them all to the agent in the same herdr tab or tmux window. If there is none, it looks in
the rest of the herdr space or tmux session. If there are several, or they are all somewhere else, you pick
one.
Outside herdr and tmux, the comments are copied to the clipboard.

I'd finish reading before sending. The last file often changes what you think of the first one. And the
agent does better with five comments at once than with five messages that each make it start over.

## What the agent gets

For each comment it gets the file, the lines, the code if it's 12 lines or less, and the errors that the
language server has there:

````text
Comments on the code:

src/retry.rs:14-15
```
    sleep(Duration::from_millis(100));
    attempt += 1;
```
Comment: double the wait after each attempt, up to 5 s, and add some jitter

src/retry.rs:42
```
fn test_2() {
```
Comment: name this after what it checks
````

So you don't have to say where it is, and "this" is clear. You do have to say what you want.

## Comment on a discussion

If you press `space m` on a discussion that has an answer, the agent gets the whole discussion too, as
background. So "do that, but up to 5 s" is enough. `space M` also resolves it, so you don't need `space Q`.

If the discussion went in circles, press `tab` after `space m` to leave it out. Then the comment has to stand
on its own, with the decision in it, and the reason if it's not obvious.

A follow-up that you ask after writing the comment doesn't go along. Press `space m` and `enter` there again to
include it.

## After sending

The comments disappear from Paned once they are sent, so they can't be sent twice. If sending fails,
they come back. That's also what happens when the agent is asking you something, like a permission. Answer
it first, then send them again.

Check that you left no draft in the agent's prompt. In herdr, Paned waits until it's gone. In tmux it can't
see it, so your draft gets sent along with the comments.

Then you are back at the start of [the loop](loop.md): `space F` to watch the fixes, or `space G` once
it's done.

Comments you did not send are still there when you open Paned again, except the ones on a page from
`paned --diff`.
