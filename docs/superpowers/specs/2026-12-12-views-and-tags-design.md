# Views and tags

Date: 2026-12-12. Status: draft for approval. Calls made by Claude rather than the owner are
marked *(call)*.

## Intent

The `tk serve` Tickets view shows every ticket in fixed status groups. The owner wants
custom views, like Linear's: saved, named combinations of filters and grouping that answer
the questions they actually ask, without rebuilding the filters each time:

- What is in progress?
- What is left in each milestone?
- What has been done in each milestone?
- Later: progress for a domain, or the bugs in a domain.

The last needs tags. A domain should not leak across tickets, but in practice a structural
change can touch several, so a ticket can carry more than one tag.

Views are personal: for the owner, on this machine, in this project. They are not shared
with a team, not committed, and not seen by agents.

## Goals

- Tags on tickets: any number per ticket, set from the CLI and the page, filterable in both.
- Views on the page: a name plus filters (statuses, milestone, kind, assignee, tag, search)
  and a grouping (status, milestone or tag), listed in the sidebar, saved per project.
- Hide statuses, such as Done, from a view (the original request).
- Group by milestone with each milestone's progress in its group header.
- Any view, saved or not, is reproducible from the page's address, so it can be bookmarked.

## Non-goals

- Views from the CLI (`tk list --view`). The file format should not rule it out.
- Sharing or committing views.
- Custom columns, row properties or sort orders other than the current ones.
- Tag colours, tag descriptions or a tag admin screen.

## Anti-goals (a failure even if it works)

- Views or view settings end up in `tickets.jsonl`, in git, or in the agent's context.
- `tk.db` stops being safe to delete.
- Views from one project show up in another.
- The 5-second refresh gets slower or loses scroll position, open groups or the open panel.
- A saved view silently changes when the owner tweaks filters without saving.

## Constraints from the project

- `.tk/tickets.jsonl` is the store of record, committed and union-merged; `.tk/tk.db` is a
  cache that is dropped and rebuilt when its layout version (`CACHE` in `src/store.rs`)
  changes. Anything that must survive goes in a file, not only in the cache.
- Every project's `tk serve` defaults to 127.0.0.1:7700, so browser storage is shared
  between projects. Per-project state belongs on the server side.
- Page writes go through `POST` endpoints guarded by host, origin and the `X-TK-Token`
  header, and are turned off by `--read-only` (`src/web.rs`).
- `tk init` adds ignore lines with `ensure_line` (`src/main.rs`, init).

## Approaches considered

- **A. Browser storage keyed by project name.** Smallest, no server work. Rejected: tied to
  one browser, and two projects with one name, or a renamed project, mix or lose views.
- **B. A personal `.tk/views.json`, git-ignored, read and written through `tk serve`.**
  Chosen. Views stay with the project, survive a browser or port change, and are never
  committed. One new write endpoint.
- **C. Views only as links (query strings), saved as bookmarks.** No storage, easy to share,
  but no list of views in the sidebar. Kept as a feature of B: every view's state is also
  in the address.
- **Views in `tk.db`.** Rejected: the cache is rebuilt on layout changes (the tags change
  itself triggers one), so views would be wiped, and `tk.db` would stop being disposable.

## Part 1: Tags

### Data

- New ticket field `tags`: a list of strings, sorted, no duplicates. Written to
  `tickets.jsonl` as `"tags":[...]`; omitted or `[]` when empty, and a missing key reads as
  empty, so old files and old branches load unchanged. `SCHEMA` stays 1.
- A tag is trimmed and lowercased; it may not be empty, contain whitespace or commas, or
  start with `#`. An invalid tag is refused with a message naming it and the rule.
- Cache: a `tags` column (or a `ticket_tags` table: builder's call) and `CACHE` goes to 4,
  which rebuilds existing caches from the JSONL.
- `tk check --fix` merges of the same ticket from two branches union their tags, as they
  do notes and relations.

### CLI

- `tk add ... --tag auth,billing`.
- `tk edit B1 --tag auth,billing` sets the full list; `--tag ""` clears it.
- `tk list`, `tk ready` and `tk next` take `--tag auth`: tickets carrying that tag.
- `tk show` prints a `tags:` field in the meta line; `--json` output has `tags`.
- `tk search` matches tag names.
- The skill and planning guidance mention tags as optional, for domains.

### Page

- The ticket form gets a Tags field (comma-separated, with suggestions from existing tags).
- The ticket panel shows tags as chips; rows show them as chips like kind.
- A Tags card in the sidebar, like Kinds: each tag with a count; clicking one filters.

## Part 2: Views

### What a view is

```json
{ "name": "Left by milestone",
  "statuses": ["doing", "ready", "blocked", "open"],
  "milestone": "", "kind": "", "assignee": "", "tag": "", "q": "",
  "group": "milestone" }
```

- `statuses` uses the page's lanes: doing, ready, blocked, open, done, cancelled. Empty or
  missing means all.
- `group` is `status` (today's layout), `milestone` or `tag`.
- Empty filter fields mean "any", as the page's filters do today.

### Storage

- `.tk/views.json`: `{ "version": 1, "views": [ ...in sidebar order... ] }`.
- `tk init` adds `.tk/views.json` to `.gitignore`. For projects initialised before this,
  the server adds the line the first time it writes the file.
- `GET /api/state` includes `views` and the file's `rev` (a hash of its bytes). A missing
  file means no views.
- `POST /api/views {rev, views}` replaces the whole list (atomic write, like the JSONL).
  Same host, origin and token checks as other writes; refused under `--read-only`. If `rev`
  is not the file's current hash (another tab saved first), it is refused with 409 and the
  page reloads the list and says so. *(call)*
- An unreadable file is reported on the page and not overwritten until the owner saves.

### The page

Sidebar, a Views card above Milestones:

```
Views
  All tickets            (built in: today's layout, all statuses)
  In progress
  Left by milestone
  Done by milestone
  + Save view
```

- Choosing a view sets the page's filters, statuses and grouping from it, and puts them in
  the address: `/?view=Left%20by%20milestone`, or for an unsaved state
  `/?status=doing,ready&group=milestone&milestone=M2&tag=auth`. An edited saved view keeps
  its name plus the changed settings (`?view=Left%20by%20milestone&tag=auth`), so a reload
  shows it as edited with Save offered. A link to a view that no longer exists opens All
  tickets with a notice. *(call)*
- The Activity tab moves from `?view=activity` to `?tab=activity`; the old address still
  opens it. *(call)*
- Changing anything after choosing a view marks it modified ("Left by milestone ·
  edited"), with **Save** (overwrite) and **Save as new**. The saved view does not change
  until Save.
- Rename, delete and reorder from a small menu on each view. Delete asks for confirmation.
- A Statuses control in the filter bar: one toggle per lane, which is how Done is hidden.
- A Group by control in the filter bar: Status, Milestone, Tag.
- With `--read-only`, views can be chosen but not saved, renamed or deleted.

### Grouping

- **Status:** as today, including folding, saved fold state and the shared-height layout.
- **Milestone:** one group per milestone in the order the sidebar's Milestones card uses
  (natural name order, so M2 before M10) *(call)*, then "No milestone". The group header
  shows the milestone, a progress bar and "x% of n".
- **Header progress (owner's choice):** counts the tickets the view's filters pick,
  ignoring only the Statuses filter. So "Left by milestone" (Done hidden) still shows real
  progress, and a view of tag `auth` grouped by milestone shows auth's progress in each
  milestone. With no filters it equals the whole milestone. Cancelled tickets are left out
  of n, as in the sidebar. *(call)*
- Rows keep the status glyph and the sub-ticket tree in every grouping.
- **Tag:** one group per tag, alphabetical, then "No tag". A ticket with two tags appears
  in both groups. *(call)* Header progress as for milestones.
- Folding a group never changes a saved view and never writes views.json. Fold state is
  kept in the browser, keyed by project (a project key sent in `/api/state`, such as a hash
  of the `.tk` path) and by view, so projects no longer share it. All tickets starts with
  Done and Cancelled folded, as today. *(call)*

## Next

Parallel work (several agents, worktrees, claiming tickets, and the deliver-ticket skill)
is the next design, after this one.

## Left to the builder

- Cache layout for tags (column vs table).
- Exact control styling, following the existing page.
- The built-in "All tickets" view cannot be overwritten; changing it offers Save as new.
  *(call)*
- Delete asks for confirmation (an in-page confirm, not a browser dialog). *(call)*
- Tag rules above, cache layout, chip styling, whether page search matches tags, and how
  sub-ticket context rows behave when their parent's status is hidden.
- Tests: CLI tests for tags in `tests/cli.rs`; endpoint tests for `/api/views` like the
  existing serve tests; page behaviour checked in a browser.
