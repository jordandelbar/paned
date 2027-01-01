# See what changed

Which view to use depends on how far back you want to look.

| You want to see | Press |
| --- | --- |
| what the agent is changing right now | `space F` |
| everything since the last commit, on one page | `space G` |
| the same, as a list of files to pick from | `space g` |
| everything since the branch left main, or since any commit | `space L` |
| one commit, or any patch | `git show <commit> \| paned --diff` |

[![Following pi's changes as they land, then going through all of them on one page](see.gif)](see.gif)

## While the agent works

`space F` follows the changes on disk, with the old lines shown next to the new ones. It's good for
catching an agent that goes in the wrong direction. I wouldn't review like this though, because half of
what you see gets rewritten a minute later.

## When it's done

`space G` is where most of the review happens. All the changes are on one page, whatever file they are
in. It's a real editor, so you can fix things there, and `:w` saves every file you touched. To see the
rest of a file, `g space` opens it at that line.

If there are a lot of files, `space g` lists the ones on the page and goes to the one you pick. And
`:only src/ !*.lock` leaves only the files in `src/` on the page, without the lock files. The tab says how
many of them you see, and `:only` brings the others back. Both work on the page from `space L` too.

In a file, `] g` and `[ g` go to the next and the previous change, and `space D` shows or hides all of
them.

## When it was already committed

Some agents commit as they go, and then `space G` has nothing to show. `space L` lists the commits and
starts at the point where the branch left main, so `space L` and `enter` gives you the whole branch.
That's also how I'd read it before opening a pull request.

## A diff from somewhere else

`paned --diff` opens any unified diff in a read-only view, from a file or a pipe. `paned --send-diff` does
the same in a Paned that is already running in the same herdr tab or space, tmux window or session, or
project. So an agent can show you one too:

```sh
git diff main | paned --send-diff --title "the whole branch"
```

## Code that did not change

You can ask and comment on any line, changed or not. Often the
question is about the function that the new code calls. `g d` goes to its definition, `g r` shows who
else uses it, and `space /` searches the project.

You can also select removed lines, to ask why they went away or to get them back.
