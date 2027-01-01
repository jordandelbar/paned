# Ask about it

Select some lines, press `space q`, type your question and press `enter`. The answer appears below the
code, and you can keep reading other things while you wait.

[![Asking about a line next to Claude Code, and the answer appearing below it](ask.gif)](ask.gif)

With Claude Code, Codex, pi, Antigravity and Mistral Vibe, the one who answers can read the project but not
change it. So it's safe to ask anything, even while the implementer is still working.

## Who answers

By default it's a new chat. It only has your question, the lines and the project. To me that's
the right default: it's cheap, and it reads the code like a colleague would, without knowing the
story. If it can't tell what the code does, that's useful to know too.

But it can't know why the agent chose something. For that, press `tab` after `space q`. The question then goes
to a copy of the agent's own chat, and the original stays untouched. It sends the whole chat
along, so it costs more when the chat is long.

| Your question | Ask |
| --- | --- |
| What does this do? Can this be null? What breaks if I remove it? | a new chat |
| Why this and not that? Did you try the other way? | the agent's chat (`tab`) |
| Is the first answer right? | another agent (`tab` until it says so) |

Another agent doesn't see the first answer, so you get a real second opinion.

An agent that is not one of the five above gets the question in its own terminal. It is asked not to edit
anything, but Paned can't enforce it, and the question does end up in its chat.

## Until you are done

Press `space q` on the same lines to follow up. Then there are two ways out:

- The answer is fine. `space Q` resolves the discussion, and there is nothing to send.
- Something has to change. `space m` there [writes a comment](comment.md) with what you decided. `space M`
  sends the discussion along with it and resolves it.

`space t` puts all the discussions on one page. <span class="not-plain">In a file, `] q` and `[ q` go to
the next and the previous one.</span> The
💭 in the bottom bar counts the open ones. When it's gone, you have dealt with all your questions.

Discussions are still there when you open Paned again, except the ones on a page from `paned --diff`. If an
answer is worth keeping for others, put it in a code comment or in the commit message.

## The details

**Which lines.** A selection inside a discussion follows up on it, and a larger one starts a new one.

**Several answers.** After a second opinion the box shows both discussions. `tab` chooses which one to follow
up on, and `space Q` resolves them all. The box says which chat each answer is from.

**Follow-ups.** A follow-up gets the earlier answers, but it goes to a new chat again unless you press
`tab`. It also reopens a resolved discussion.

**Long answers.** `ctrl-d` and `ctrl-u` scroll the box.

**Resolved or archived.** A resolved discussion gets a checkmark, and you can still read it when the cursor is on its
last line. `space A` archives it: no box opens there any more, and only a small marker is left. Press it
again to bring it back. `:archived` shows the archived ones on one page.

**Deleting.** `:forget` deletes the discussions under the cursor for good. If one is still open, it takes
`:forget!`.

**Antigravity and Vibe.** They can open files but not search in them, because they only search with commands.
Antigravity saves every chat, so Paned removes the one that answered from its list again.

**The chat of pi.** Pi doesn't say which chat it has open. So `tab` needs the end of the chat on its screen, or
a chat that you named with `/name`.

**Quitting too early.** If an answer is still on its way, `:q` says so and doesn't quit. `:q!` quits anyway and
keeps the question, so you can ask it again next time.

**When it fails.** `space q` opens the question again so you can retry. Empty it to remove it.

**Outside herdr and tmux.** The question is copied to the clipboard, with the command that the agent has to
run to reply.
