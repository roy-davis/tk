# tk

A local SQLite ticket tracker for coding agents. One binary, offline, one command per intent.

![The tk serve page for a sample project, Old MacDonald's farm: tickets grouped by status, with priorities, the agent's next ticket, blockers, milestones, kinds and assignees, and a progress sidebar](docs/images/tickets.png)

## Install

```sh
cargo install --path .      # puts tk in ~/.cargo/bin
tk skill install            # writes the skill to ~/.claude/skills/tk/ and the
                            # tk-planner agent to ~/.claude/agents/
```

## Set up a project

```sh
cd my-project
tk init                     # creates .tk/, updates .gitignore and .gitattributes,
                            # adds the tk pointer to CLAUDE.md and merges the permission,
                            # TK_AUTHOR=agent and SessionStart hook into .claude/settings.json
```

`tk init` keeps everything already in `CLAUDE.md` and `.claude/settings.json`, and running it
again changes nothing. If `settings.json` isn't plain JSON, tk leaves it unchanged and prints
the block to merge by hand. `tk init --no-claude` only prints both snippets.

Put rules that apply to every ticket in `.tk/conventions.md`; `tk context` prints them at
the start of each session.

## Use

```sh
tk add "B1 · Daily feed log" --code B1 --blocked-by A1 --body - < brief.md
tk next                     # next ready ticket, in full, and why it is next
tk start B1
tk note B1 "recording feed in kg"
tk done B1 --note - < report.md
```

`tk --help` lists every command. `tk template` prints the brief template.

### Work for people

Tickets are Claude's unless they name an assignee. Give work only a person can do, such as
drawing assets or creating accounts, to that person, and make it block the tickets that need it:

```sh
tk add "Draw the barn icons" --code C4 --assignee Sam --blocked-by A2
tk block C4 C1              # the egg collection screen waits for the icons
tk ready --assignee Sam     # Sam's ready tickets; --assignee all for everyone's
tk edit C4 --assignee claude   # hand it back to the agent
```

### Tags

Tags group tickets by domain, such as `auth` or `billing`. A ticket can carry several, for a
change that crosses domains. Tags are lowercase, with no spaces or commas.

```sh
tk add "Login rate limit" --tag auth,billing
tk edit B1 --tag auth       # replaces the list; --tag "" clears it
tk list --tag auth          # also on tk ready and tk next
```

![The ticket list filtered to Sam's tickets from the Assignees card](docs/images/people.png)

`tk next`, `tk ready` and `tk context` leave people's tickets out, so agents don't pick them up.
`tk context` lists them separately so an agent can say what its work is waiting on, and an
agent's `tk start` on one is refused. In one-line output they show as `[for Sam]`. The
assignee is left out of `tickets.jsonl` for Claude's tickets, so existing lines don't change.

### Parallel work

Several agents can build tickets at once, each in its own git worktree:

- **One set of tickets.** Inside a linked worktree, tk uses the main checkout's `.tk/`, so
  every worktree and `tk serve` see the same tickets live. The worktree's own copy of
  `tickets.jsonl` is never written, so branches never change it and merges never conflict
  on it. `tk context` says when tickets are shared this way.
- **One builder per ticket.** `tk start` in a worktree records the worktree's branch. A
  start from another branch is refused and names the branch that has the ticket. Run
  `tk reopen` to free a ticket nobody is working on.
- **In review.** `tk review B1 --note -` marks a ticket built and waiting to be merged.
  Tickets that depend on it stay blocked until `tk done`, which means merged into main.
  `tk start` from the same branch sends it back to in progress.

```sh
git worktree add -b tk/b1 ../farm-b1 && cd ../farm-b1
tk start B1                 # records branch tk/b1
tk review B1 --note - < report.md
cd ../farm && git merge --ff-only tk/b1 && tk done B1
git commit -m "tk: B1 done" -- .tk/tickets.jsonl
```

`tk context` lists in-progress and in-review tickets with their branches. The
`/deliver-ticket` skill runs this loop: it offers a batch of ready tickets, starts a builder
per ticket, reviews the branches and, once you confirm, merges them one at a time.

### Which ticket is next

Blockers decide what can start. Among the ready tickets, `tk next` and `tk ready` put first:

1. **Priority.** `urgent`, `high`, `normal` (the default) or `low`, set with `--priority` on
   `tk add` or `tk edit`. Lists show `[urgent]`, `[high]` and `[low]`.
2. **Follow-on work.** Tickets the agent's last finished ticket was blocking, or its siblings
   under the same parent, so it carries on where it left off.
3. **Milestone order.** Milestones in the order their first ticket was created, so M1 is
   finished before M2.
4. **Unblocking.** The ticket that most other unfinished tickets wait on, directly or further
   down the chain.
5. **Age.** Oldest first.

`tk next` ends with the reason, such as `Next: B2 (follows on from B1, milestone M2, unblocks 3).`
When nothing in 1, 2 and 4 separates the first few, and they share a milestone or have none,
it lists them under `Choose:` and tells the agent to ask you which to start. `tk context` says
the same at the start of a session. Setting a priority settles it. In the browser, the ready
group is in this order, with **Up next** or **Claude will ask** on the first tickets.

Normal priority is left out of `tickets.jsonl`, so existing lines don't change.

## Checking progress in the browser

```sh
tk serve --open             # http://127.0.0.1:7700/, refreshes every 5 seconds
```

![A ticket's panel: status menu, properties, and the brief laid out by section with linked tickets and file paths](docs/images/ticket.png)

![The Activity view: notes from agents and people, completed and cancelled tickets, newest first](docs/images/activity.png)

The page follows the system's light or dark mode.

![The ticket list in dark mode](docs/images/tickets-dark.png)

The Tickets view lists tickets in status groups (In progress, In review, Ready, Blocked,
Open, Done, Cancelled), with sub-tickets nested under their parents. A parent from another group is shown
dimmed for context. Chips on each row show what a ticket is waiting for, sub-ticket progress,
milestone, kind and tags. The sidebar shows overall progress and progress per milestone;
clicking a milestone, kind, tag or assignee filters the list. The Activity view
(`?tab=activity`) lists notes, closed tickets and new tickets by day.

**Views.** The **Status** button hides statuses, such as Done, and **Group** lists tickets by
status, milestone or tag. Milestone and tag groups show their progress, counted over the
tickets the other filters pick, so hiding Done does not change it. **Save as new view** in
the Views card names the current filters and grouping; choosing a view brings them back, and
"· edited" marks a change you have not saved. Views are yours alone: they are kept in
`.tk/views.json`, which `tk init` adds to `.gitignore`. The address always holds the current
view and filters, so any of them can be bookmarked. Click any ticket for its brief, relations and notes; links
such as `/#A1` open one ticket directly. Press `/` to search.

The page can also change tickets. It listens on 127.0.0.1 only and refuses requests
addressed to any other host. `--port` picks another port, and `--read-only` turns changes off,
for example for a page left open on a shared screen.

- **Add:** the **New ticket** button (or the `C` key, or `/#new`), or **New sub-ticket** in a
  ticket's panel, which fills in its parent, milestone and kind. The form has title, code,
  parent, milestone, kind, tags, blockers and a brief pre-filled with `tk template`.
- **Status:** the Status menu in a ticket's panel sets Open, In progress, In review, Done or
  Cancelled. The panel shows the branch a ticket is built on.
  Starting or finishing a blocked ticket is refused, as `tk start` and `tk done` do, and so
  is finishing a ticket with open sub-tickets. Cancelling asks for an optional
  reason, saved as a note. Each change offers Undo.
- **Notes:** add one at the top of the Notes list. Notes from the page are by `human`.
- **Edit:** the **Edit** button opens the same form with the ticket's fields and blockers.
- **Assignees:** the form's Assignee field is Claude unless you type a name. People's tickets
  show their initials, and the Assignees card in the sidebar filters by person.

Every change runs the same checks as the matching `tk` command, so a taken code, a blocking
cycle or an unknown ticket is refused with the same reason. There is no delete: cancel a
ticket instead. A deleted line in `tickets.jsonl` would come back the next time git merges a
branch that still has it, while a cancelled ticket stays closed.

Any website you visit can send requests to 127.0.0.1, so a change is accepted only when its
Origin is this server, it is sent as JSON, and it carries a token that the server puts in its
own page at start-up and that other sites cannot read.

## Planning a project

The `tk-planner` agent turns a body of docs into a phased plan of vertical slices, then into
tickets. Each slice is blocked only by the slices that introduce what it needs, so slices
that don't depend on each other can be ready at the same time. It writes the plan and a
reviewable `.tk.sh` script of `tk add` commands, and runs the script only after you approve.

Tell it where the project's knowledge lives in `.tk/planning.md`.
`tk template planning > .tk/planning.md` gives you the eight sections to fill in: where the
knowledge is, where the value is defined, what to read in full, the order of authority, what
counts as delivered, open questions, ticket conventions, and output. If the file is missing,
the agent drafts it from `CLAUDE.md`, `README.md` and the docs they point to, marks what it
guessed, and waits for you to confirm it before planning.

To customise the agent, edit its installed copy and delete the `tk-version` line.
`tk skill install` then leaves it alone. A copy in a project's `.claude/agents/` takes
precedence over the one in your home directory.

## Storage

- `.tk/tickets.jsonl` — source of truth, committed. One ticket per line, keys sorted.
- `.tk/tk.db` — SQLite cache (WAL, 5 s busy timeout), gitignored. Rebuilt automatically
  whenever the JSONL's hash changes (pull, checkout, merge, hand edit).
- `.tk/views.json` — your saved views for the `tk serve` page, gitignored. Personal: never
  committed, and never shown to agents.
- `.gitattributes` sets `merge=union` on the JSONL, so two branches that add tickets merge
  as clean text. `tk check --fix` then merges copies of one ticket edited on both branches
  and renumbers the later-created of two tickets that share an id. References made after
  that ticket existed move with it. Writes are refused until duplicates are fixed, so no
  line is lost.

## Development

```sh
cargo test --release        # end-to-end tests, including the 2,000-ticket timing check
scripts/demo-farm.sh /tmp/farm && cd /tmp/farm && tk serve --open   # sample project
```

`scripts/demo-farm.sh` builds Old MacDonald's farm, the sample project in the screenshots:
done, in-progress, blocked and cancelled tickets, sub-tickets, notes from agents and people,
and work assigned to Sam and Old MacDonald. The screenshots in `docs/images/` come from it.
