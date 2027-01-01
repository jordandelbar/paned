# Send comments back

`space m` comments on the selected lines. Nothing is sent yet: the comment stays next to the code, and
the 💬 in the bottom bar counts them. Press `space m` there again to change it, or empty it to remove it.
A larger selection starts a new comment.

`space M` sends them all to the agent in the same herdr tab or space. If there are several, you pick one.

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

So you don't have to say where it is, and "this" is clear. You do have to say what you want. It did
not see your discussions, so a good comment has the decision in it, and the reason if it's not obvious.

## After sending

The comments disappear from Paned once they are sent, so they can't be sent twice. If sending fails,
they come back. If Paned says it's waiting, there is probably a draft in the agent's prompt.

Then you are back at the start of [the loop](loop.md): `space F` to watch the fixes, or `space G` once
it's done.

Comments you did not send are still there when you open Paned again, except the ones on a page from
`paned --diff`.
