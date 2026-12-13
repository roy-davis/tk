---
name: tk
description: Use when picking, starting, recording, splitting or closing tickets with the tk command, or turning a delivery plan or ADR into tk tickets, in a project with a .tk/ folder.
---
<!-- tk-version: {{TK_VERSION}} -->

# tk: local tickets

`tk` is this project's ticket tracker. Tickets live in `.tk/tickets.jsonl` (committed) with a
SQLite cache. Every command is one call with no prompts. Ids are `12`, `#12` or a code like `B1`.

## The working loop

1. `tk next` — the next ready ticket, shown in full. (Or `tk ready` to see the queue.)
   If it ends with **Choose:**, nothing separates the first few ready tickets. Ask the user
   which to start, recommending the one it names, unless they told you to carry on without
   asking. If you already have a ticket in progress, finish that first.
2. `tk start B1` — marks it `doing`. Refused if it is blocked, or assigned to a person (you
   cannot start, finish or cancel their tickets); the error names what to run.
3. Read only what the ticket's **Context budget** names. Do the work.
4. `tk note B1 "<finding or decision>"` — as you go, short.
5. `tk done B1 --note -` with the completion report on stdin (see `reports.md`). Refused
   while a blocker or a sub-ticket is unfinished, so work cannot be closed out of order.
   Working on a branch that someone merges later? Use `tk review B1 --note -` instead: done
   means merged.
6. Back to step 1.

When the user asks what's next and two or more tickets are ready, say how many could run in
parallel and that `/deliver-ticket` can run them, each in its own worktree.

## In a worktree

- tk uses the main checkout's tickets (`tk context` says so). Never edit `.tk/` on a branch.
- Start your own ticket from inside your worktree: `tk start B1` records your branch. If it
  is refused because another branch has it, stop and report; do not reopen it.
- Note as you go, and finish with `tk review B1 --note -`, not `tk done`. Done is for
  whoever merges your branch.

Ready means: open, every blocker done or cancelled (its parent's blockers too), and no
open sub-tickets. A parent with open sub-tickets is a container; work its sub-tickets.

Order of ready tickets: priority (`[urgent]`, `[high]`, normal, `[low]`), then tickets that
follow on from the one you just finished (it blocked them, or shares their parent), then
milestone order, then whichever unblocks the most work, then age. Set a priority only when
the user says something matters more; blockers, not priority, decide what can start.

Tickets marked `[for <name>]` belong to a person (assets, accounts, decisions only they can
make). `tk next`, `tk ready` and `tk context` leave them out and `tk start` refuses them. When
your work waits on one, tell the user which ticket and what it needs, then take other work.

## Context rules

- Start from `tk next` or `tk ready`. Use `tk list` only to answer a question about the backlog.
- Read one ticket at a time with `tk show`. Never read `.tk/tickets.jsonl` or query the
  database directly.
- Read only the files and sections the ticket's Context budget names. When a ticket has no
  budget, add a note asking for one and choose the smallest set of files that could work.
- Use the one-line output. Use `--json` only when piping into another command.
- Keep notes to findings and decisions. Put long logs or test output in a file and note its path.
- Load a reference file only when doing that job:
  - `planning.md` — turning a delivery plan or ADR into coded tickets with blockers. For a
    whole project, use the `tk-planner` agent instead.
  - `briefs.md` — writing a ticket body: a checkable Done when and a minimal Context budget.
  - `reports.md` — the completion report posted with `tk done`.
  - `recovery.md` — a ticket that is wrong, too big, or blocked by untracked work.

## Commands

Reading:

| Command | Use |
| --- | --- |
| `tk context` | Session start summary (the hook already ran it) |
| `tk next [--tag t]` | Next ready ticket in full, with why, or **Choose:** when it is the user's call |
| `tk ready [--project p] [--milestone m] [--kind k] [--tag t]` | Ready tickets, one line each |
| `tk show B1 [--notes all]` | One ticket: body, blockers, sub-tickets, latest 5 notes |
| `tk tree [B1]` | Parent and sub-ticket hierarchy |
| `tk list [--status s] [--project p] [--milestone m] [--kind k] [--tag t] [--all]` | Backlog questions |
| `tk search <text>` | Title, body, notes and tags |

Writing (each prints the resulting one-line ticket):

| Command | Effect |
| --- | --- |
| `tk add "<title>" --code B6 --parent B1 --blocked-by A1,B2 --body -` | New ticket; body from stdin; `--assignee Sam` for a person; `--priority high`; `--tag auth,billing` |
| `tk edit B1 --title ... --body -` | Change only the fields given; `""` clears a field; `--tag` replaces the tags |
| `tk start B1` / `tk done B1 [--note -]` | Begin / finish |
| `tk review B1 [--note -]` | Built, waiting to be merged (from in progress only) |
| `tk cancel B1 --note "why"` / `tk reopen B1` | Abandon / reopen |
| `tk note B1 <text or ->` | Append a note |
| `tk block A1 B1` / `tk unblock A1 B1` | A1 blocks B1 / remove it |
| `tk relate B1 B3` | Non-blocking link |

`tk template` prints the brief template. `tk check` reports broken references, duplicate ids
or codes, cycles, tickets that wait on each other through parents, and done tickets whose
blockers or sub-tickets are unfinished; `tk check --fix` repairs duplicates after a git merge.

A sub-ticket waits for its parent's blockers, and a parent waits for its sub-tickets. So a
parent never blocks its own sub-ticket, or the reverse: order sub-tickets among themselves.

## During work

- Found a prerequisite nobody tracked? `tk add` it, then `tk block <new> <current>`, note
  why on the current ticket, and go back to `tk next`.
- Need what another open ticket will make? `tk block <it> <current>` now. tk only enforces
  the order of links it has, so an unrecorded dependency can be built out of order.
- Ticket too big? Split it into sub-tickets with `--parent` (see `recovery.md`).
- Output is capped: lists show 20 rows (`--limit 0` for all), `show` the latest 5 notes.
  Narrow with filters rather than lifting the cap.
