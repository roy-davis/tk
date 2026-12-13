# Planning tickets from a delivery plan or ADR

Load this only when turning a plan, ADR or spec into tickets.

## Which tool

- **Breaking a whole project or a body of docs into milestones and slices**: hand it to the
  `tk-planner` agent. It writes the plan and a `tk` script, and runs the script only after the
  user approves. It reads the project's sources from `.tk/planning.md`
  (`tk template planning` prints its structure), and drafts that file first if it is missing.
- **A few tickets from one plan section, ADR or request**: follow this file.

## Before writing anything

1. Read the plan section you were pointed at, not the whole document.
2. Run `tk list --all --milestone <m>` (or `--project`) to see what already exists. Do not
   duplicate tickets; edit them instead.
3. Project rules are in `.tk/conventions.md`, already printed by `tk context`.

## Shape

- One ticket per slice an agent can finish in one session and verify on its own.
- Give each slice a code from the plan (`A1`, `B1`, `FD1`). Codes are how people and agents
  refer to work; keep them short and stable.
- Title: `<code> · <what it delivers>`, or a plain description plus the decision it implements,
  for example `Feed quantities in kg (ADR 0007)`. Pass the code with `--code` as well.
- Use `--project` and `--milestone` to match the plan's structure (`--milestone M1`).
- Use `--kind` for one label: `slice`, `decision`, `contract`, `spike`, `chore`.
- Tags are optional: use `--tag` for the domains a slice touches (`--tag auth`). A structural
  slice that crosses domains may carry several (`--tag auth,billing`). Reuse the project's
  existing tags (in `tk list --all --limit 0 --json`, and the Tags card of `tk serve`)
  rather than inventing near-duplicates.
- Work only a person can do (drawing assets, creating accounts, signing off) gets
  `--assignee <name>` and blocks the tickets that need it. Agents skip assigned tickets.
- Leave `--priority` off unless the user says a ticket matters more. Milestone order and
  blockers already order the queue; create tickets in plan order, since age breaks ties.
- A milestone-sized chunk with several slices becomes a parent ticket; its slices use
  `--parent`. The parent is never worked directly; close it when its sub-tickets are done.

## Dependencies

- Record every "must already exist" as a blocker: `--blocked-by A1` on `tk add`, or
  `tk block A1 B1` afterwards. `tk ready` depends on these being right.
- Only real ordering constraints. Two slices that touch the same file are not a dependency.
- Blockers on a parent also hold back its sub-tickets.
- Never block a parent with its own sub-ticket, or a sub-ticket with its parent: tk refuses
  it, because they would wait on each other forever. Order the sub-tickets among themselves.
- `tk block` refuses cycles and names the loop; fix the plan, not the tool.
- Non-blocking links (shared context, follow-ups) use `tk relate`.

## Writing the bodies

Each body follows `tk template`. Load `briefs.md` for how to write the Done when and the
Context budget; `tk add` warns when either is missing.

Put rules that apply to every slice in `.tk/conventions.md` once, never in each body.

## Example

```sh
tk add "A1 · Animal register" --code A1 --kind slice \
  --project old-macdonalds-farm --milestone M1 --body - <<'BRIEF'
Job: record and list the animals on the farm. Actor: Old MacDonald. Surfaces: src/animals/, /animals.
Done when: npm test -- animals passes; a walkthrough adds a cow, a pig and a duck and lists them.
Context budget: docs/animals.md §1–2; docs/adr/0003-animal-ids.md.
Source: docs/delivery-plan.md §2.
BRIEF

tk add "B1 · Daily feed log" --code B1 --kind slice --milestone M1 --blocked-by A1 --body - <<'BRIEF'
...
BRIEF

for s in B2 B3 B4 B5; do
  tk add "$s · <title>" --code "$s" --kind slice --milestone M1 --blocked-by B1 --body "..."
done
```

## Finish

- Run `tk ready` and check that only the tickets you expect are ready.
- Run `tk tree` on the milestone parent, and `tk check`.
- Note the codes you created and any gaps you found in the plan on the parent ticket.
