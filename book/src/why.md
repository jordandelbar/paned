# Why Paned

When coding agents write most of the code, our job is mostly to read it. You have to understand what
changed, decide if you agree, and say what should be different.

An IDE is built around one person who types code in one window. To me that's less and less how it goes.
You have several agents running in parallel, each in its own terminal, and you go from one to the other.
The editor is only one of the things you need, and not the one in the middle anymore.

You can run agents in an IDE, but either it's in the built-in terminal, which is a side panel there, or
you depend on how good the plugin for your agent is. In a multiplexer every pane is a terminal, so any
agent with a CLI just runs.

What's missing there is a good way to read the code. The agent's chat is probably not the best UX for
that. The diffs scroll away, and you only see the code around a change if you go and open the file. To say
something about a line, you have to describe where it is, or point the agent to the whole file with
`@filename`.

Paned is Zed's editor in a terminal pane, next to the agent. You see its changes in the real files, with
your theme, your keys and your language servers. You can select any lines and do two things with them:

- **ask a question**, when you don't understand or don't agree yet. Nothing gets edited.
- **write a comment**, when you know what you want. The agent that writes the code gets it, with the
  file, the line numbers and the code.

I think keeping these two apart is what makes it useful. If you ask the implementer "why is this a
loop?" in its chat, it may take it as a complaint and rewrite the loop. And the question stays in its
context for the rest of the session. In Paned you can ask ten naive questions, and the
implementer only hears about the two things you want changed.

## It's an editor first

There are a lot of review tools for agents coming out right now. I don't find them the best fit for how I work,
because they show you a diff and let you comment on it, and for anything else you have to open your editor
anyway.

Paned is an editor first, and the review is built into it. You can write code in it all day without any agent.
And when you review, you are already in the file: you can go to a definition, search the project, or fix a
typo yourself because that's faster than a comment.

## When it's not worth it

If you don't plan to read the code, you don't need this.
