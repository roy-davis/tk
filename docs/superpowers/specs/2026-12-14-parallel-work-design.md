# Parallel work

Date: 2026-12-14. Status: draft for approval. Calls made by Claude rather than the owner are
marked *(call)*.

## Intent

The owner wants several agents building tk tickets at the same time, each in its own git
worktree, with as much of the process automated as possible. The owner confirms at a few
clear points instead of driving each step.

The picture, in the owner's words: open a chat and ask what's next. The agent says *n* tickets
are available and can be started in parallel. The owner says that sounds good. The agent then
sets up subagents to build the pieces in parallel, and they tell the main agent when they're
finished, for review and merging into main, or for testing on their branch.

Today this breaks in three places:

- **Worktrees each get their own tickets.** tk finds `.tk/` by walking up from the current
  folder, so a worktree reads and writes its own checked-out `tickets.jsonl` and its own
  cache. A start in one worktree is invisible to the others. When the branches merge, the
  same ticket appears twice, and every write is refused until `tk check --fix` runs.
- **Two agents can take the same ticket.** `tk start` on a ticket that is already in progress
  succeeds silently.
- **`deliver-ticket` doesn't know tk.** The owner's delivery skill
  (`~/.claude/skills/deliver-ticket`) takes one Linear or GitHub ticket through PRD, design,
  plan, build, evaluation and triage, and a person merges. It has no tk tracker option and no
  way to run several tickets at once.

## The split (decided)

- **tk provides the mechanics**, and its skill documents the commands. It stays a tracker: it
  reads git metadata, but never creates worktrees, branches or merges.
- **`deliver-ticket` runs the process**: which tickets start, the builders, review and
  evaluation, triage, merging, and the next batch. This follows the reasoning behind
  `deliver-ticket` itself: the development process lives there, not in the tracker.

## Goals

- All worktrees of a repository share one set of tickets, live.
- A ticket can be taken by only one builder; a second `tk start` is refused and says who has it.
- A ticket has an **In review** state between in progress and done. Done means merged into main.
- `deliver-ticket` gains tk as a tracker and a **parallel route**: ready tickets in, one builder
  per ticket in its own worktree, evaluation, one triage and merge confirmation per batch, the
  agent merges, then the next batch.

## Non-goals

- Predicting which tickets will clash. Every ready ticket can run in parallel; git finds
  clashes at merge time (decided: option D).
- Pull requests or pushing. Everything stays local (decided).
- Building on unmerged work. A ticket's dependents stay blocked until it is done, which means
  merged (decided).
- Coordinating agents on several machines. One machine, one main checkout.
- A merge agent. The main agent does the merge steps (decided, as proposed).
- Changing `deliver-ticket`'s other routes, apart from tk as a tracker option.

## Anti-goals (a failure even if it works)

- Ticket changes lost, or duplicated ticket lines after a merge.
- Two builders on one ticket.
- Anything merged into main without the owner's confirmation.
- A parallel run that uses up the owner's usage limit. On 2026-12-01, five parallel agents used
  up the 5-hour limit; `deliver-ticket` caps subagents with its `Subagents at once` setting
  (default 2) for this reason.
- A merge conflict in `.tk/tickets.jsonl`.

## Approaches considered

How builders in worktrees share the tickets:

- **A. tk uses the main checkout's `.tk/` from inside any linked worktree** — chosen. Every
  write lands in one place, branches never carry ticket changes, and the committed JSONL stays
  the source of truth. Concurrent writers are already safe (SQLite immediate transactions,
  atomic JSONL rewrite).
- B. Builders don't run tk; the main agent records everything. No tk change, but no live
  progress or builder notes, and one stray `tk` call brings the duplicates back.
- C. Live status in a store under `.git/`, outside the committed file. Reverses the original
  design and loses the history of who did what.

Which tickets run together: blockers only, a per-ticket "touches" list, the main agent judging
from briefs, or **D. all ready tickets, with clashes resolved at merge** — chosen. A "touches"
list can be added later if conflicts are frequent.

Who merges: the owner approving each merge on GitHub (PRs), the agent merging on its own, or
**the owner confirming and the agent doing the steps** — chosen, locally.

## Part 1: tk

### One set of tickets across worktrees

When tk runs inside a **linked** git worktree, it uses the `.tk/` of the repository's main
worktree, if that folder exists. Otherwise it behaves as today. The rule is checked before the
upward walk, because a worktree has its own checked-out copy of `.tk/` that would otherwise be
found first, including when the worktree sits inside the main checkout's folder (as some
tools place them).

- Every command follows the rule: reads, writes, `tk serve`, `tk context`, `tk check`.
- The worktree's own copy of `.tk/` is ignored. It is never written, so branches never change
  `tickets.jsonl` and merges never touch it.
- `tk context` says where tickets come from when it is not the current checkout, in one line:
  `Tickets: shared with the main checkout at <path>.` *(call)*
- Finding the main worktree needs no `git` process if the builder prefers: a linked worktree's
  `.git` is a file naming its git directory, whose `commondir` names the shared one. Left to the
  builder, as long as a missing or odd git setup falls back to today's behaviour.

### In review

A new status, `review`, shown as **In review**.

- Statuses become: open, doing, review, done, cancelled.
- `review` is unfinished: its dependents stay blocked, and it counts wherever open and doing
  count as unfinished today (blocking, `tk check`'s done-with-unfinished-blockers, parent
  completion).
- `tk review B1 [--note -]` moves a ticket from doing to review, with an optional note (the
  builder's report). From any other status it is refused, saying what to do instead (for
  example, "B1 is open. Run tk start B1 first.").
- `tk done B1` works from doing or review. Projects that don't use review keep going straight
  from doing to done.
- `tk start B1` on a ticket in review moves it back to doing, for its own branch only (see
  below). That is how review sends work back.
- `tk reopen` from review returns it to open, as from doing.
- Old data: no existing line has `review`, so old files load unchanged. An older tk binary
  reading a file with a `review` ticket reports an unknown status; that is accepted *(call)*,
  as for tags.

### One builder per ticket

A ticket records the branch it is being built on.

- New optional field `branch`, left out of the JSONL when empty, so old lines don't change.
- `tk start` run inside a linked worktree records that worktree's current branch. Run in the
  main checkout, it records nothing.
- `tk start` on a ticket already in doing or review:
  - from the same branch: allowed. From doing it does nothing; from review it moves the ticket
    back to doing. "No branch" counts as the same as "no branch" *(call)*, so today's
    single-agent loop in the main checkout, including an agent starting its ticket again after
    losing its context, keeps working. Two sessions in one checkout are not protected; parallel
    builders always use worktrees.
  - otherwise (a different branch, or a branch on one side only): refused. `B1 is already in progress on branch tk/b1. Pick another ticket, or
    run tk reopen B1 if nobody is working on it.` Without a recorded branch:
    `B1 is already in progress. Pick another ticket, or run tk reopen B1 if nobody is working on it.`
- The refusal happens inside the write transaction, so two builders starting the same ticket at
  the same moment get one success and one refusal.
- The branch stays on the ticket after done, as a record of where it was built. `tk reopen`
  clears it. *(call)*
- `tk show` prints `branch: <name>`; JSON output includes it.

### What can run now

No new command *(call)*. `tk ready` already lists every ticket the agent can start now, in
`tk next` order, and under option D every one of them can run in parallel. `tk context` gains
an In review list beside In progress, each with its branch, so the main agent sees the whole
batch in one call. `tk list --status review` works like the other statuses.

### Page (`tk serve`)

- An **In review** status group between In progress and Ready, with its own colour, and In
  review in the ticket panel's Status menu.
- Branch shown in the ticket panel's properties when set.
- The Progress card counts In review separately from In progress.
- Saved views: `review` joins the statuses a view can list. A saved view written before In
  review existed that lists `doing` gets `review` added when read, so in-review tickets don't
  disappear from views like "Left by milestone". *(call)*

### Cache

New column for `branch`; the cache version goes up so existing caches rebuild.

### tk skill

`skill/SKILL.md` gains the new commands in its tables, and a short section:
- In a worktree, tk uses the main checkout's tickets; don't edit `.tk/` on a branch.
- Builders start their own ticket from inside their worktree, note as they go, and finish with
  `tk review`, not `tk done`. Done is for the main agent after the merge.
- When asked what's next and two or more tickets are ready, say how many can run in parallel
  and that `/deliver-ticket` can run them. *(call)* `deliver-ticket` stays started only by the
  owner, as it is today.

## Part 2: `deliver-ticket`

The skill lives outside this repository, in `~/.claude/skills/deliver-ticket/`, and is not
under version control. Copy it aside before editing it. *(call)*

### tk as a tracker

- The `Tracker` setting gains `tk`.
- With tk, "the ticket" in the stages is a tk ticket; the plan stage writes slices as tk
  tickets (through the tk skill's planning guidance, or the tk-planner agent) instead of
  sub-issues; "raise a ticket" in triage is `tk add`; reports are `tk note`s instead of tracker
  comments.
- The PRD header's `Slices:` line lists tk codes.

### The parallel route

Taken when the tracker is tk and the owner starts `deliver-ticket` without naming one ticket
*(call)*, or when a plan's slices are tk tickets and the build stage is reached.

**Which tickets it takes** *(call)*: ready agent tickets of kind `slice` or `chore`, or with no
kind, whose brief has a *Done when* line. `decision`, `spike` and `contract` tickets, and
tickets without a usable brief, are listed under "held up" with the reason (a decision is the
owner's; a spike produces findings, not a branch to merge; a ticket without a brief needs the
PRD and plan stages first).

**What a builder works from** *(call)*: the slice's handoff prompt when the plan stage wrote one
(the ticket's brief names its path), otherwise the brief. With tk as the tracker the plan stage
still writes handoff prompts. Builders run on the `Executor model` setting.

**What evaluation needs** *(call)*: the code review always runs, with the brief's *Done when*
and, when there is a plan, its *Review focus*. Persona walks run only when walk cards exist
(they come from a PRD's design stage). The UI reviews run on screen tickets as the `UI reviews`
setting says, on screenshots of the screens the brief's *Surfaces* line names.

1. **Offer the batch.** Run `tk context` and `tk ready`. Say how many tickets can start, which
   ones, and what is held up (people's tickets, blocked tickets, tickets already in progress or
   in review). The batch is at most the `Subagents at once` setting, taken in `tk ready` order;
   the other ready tickets wait for a later batch. The owner confirms once.
   Batches are **fixed** (decided): the whole batch builds and is evaluated before the owner
   sees one report, and the next batch is offered only after its merges. Within a batch, a
   slot freed by a finished builder goes to evaluating or fixing that batch's tickets, never to
   a new builder.
2. **Start builders.** One builder subagent per ticket, each in its own linked worktree on a
   new branch from main. Its first step is `tk start <code>` from inside the worktree; a refusal
   means someone else has the ticket, and the builder stops and reports.
3. **Build.** The builder works from the ticket's brief (`tk show`) and `.tk/conventions.md`,
   by the build stage's rules: test first, the full check, one commit per step. It notes
   progress with `tk note`. A question the brief doesn't settle is noted on the ticket and
   reported to the main agent, which asks the owner; the builder does not guess.
4. **Finish.** The builder runs the full check, commits, and runs `tk review <code> --note -`
   with what it built and the check counts.
5. **Evaluate.** The evaluate stage runs per ticket (code review, and on screen tickets the
   walks and UI reviews, as the `Evaluators` and `UI reviews` settings say), each in a fresh
   subagent. Confirmed correctness findings go back to the builder (or a fresh subagent with
   the brief and branch) before the batch is reported.
6. **Triage and confirm, once per batch.** The main agent shows one report: per ticket, what
   was built, check counts, findings with proposed decisions. The owner fills in the decisions
   and confirms which branches merge, holding back any they want to try first (the main agent
   names the worktree to run it from).
7. **Merge, one branch at a time**, in the order the batch was offered:
   - rebase the branch onto main in its worktree and run the full check;
   - a conflict or failure: abort the rebase and hand the branch to a fresh subagent with the
     brief, the branch and the conflict; then retry. Two failures in a row go to the owner.
   - in the main checkout: `git merge --ff-only <branch>`, `tk done <code>`, and commit
     `.tk/tickets.jsonl` (for example `tk: B1 done`);
   - remove the worktree and delete the branch.
   - The main checkout must be on main with no changes other than `.tk/`; otherwise stop and
     ask.
8. **Next batch.** Tickets that waited on the merged ones are now ready. Offer them as in
   step 1.

**A branch held back** at step 6 *(call)* stays In review with its worktree, holds no
subagent slot, and keeps its dependents blocked. Every later batch offer lists it as "held for
you". When the owner says to merge it, the main agent runs step 7 for it.

**Closing a PRD's ticket** *(call)*: when a plan's slices were built on this route, the main
agent runs "Closing the ticket" after the last slice merges.

Every subagent counts against `Subagents at once`: builders, reviewers, evaluators and
conflict fixers. Each writes its notes to disk (on the ticket) as it goes, so a usage limit
that cuts one off loses little.

### Rule changes

- **Settings** *(call)*: the parallel route is always local and always ends with the agent
  merging after the owner confirms, whatever `Merges` and `CI` say; those settings keep
  governing the other routes. On the other routes with tk as the tracker, a slice that closes
  moves its ticket to In review (`tk review`), is pushed as `CI` and `Merges` say, and the owner
  runs `tk done` after merging (or asks the agent to).

- "The human merges and closes" becomes, on the parallel route: the owner confirms each batch
  and the agent merges and runs `tk done`. Other routes keep the old rule.
- "A stage ends on its file and its approval" holds; on the parallel route the approvals are
  the batch confirmation (step 1) and the triage-and-merge confirmation (step 6).

## Next

After this: the deferred minors from views and tags, and a version bump for tk.

## Left to the builder

- How tk detects a linked worktree and finds the main one, within the fallback rule above.
- Branch naming for builders (for example `tk/<code>`), and where worktrees are placed.
- The In review colour and glyph on the page.
- Wording of `tk context`'s In review list and of the `deliver-ticket` reports.
- Where per-ticket walkthrough and findings files go when there is no plan file: beside the
  PRD folder's tk files, or a folder the settings name.
