# Views and Tags Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Tickets get any number of tags (CLI and page), and the `tk serve` page gets saved,
named views (statuses, filters, grouping by status, milestone or tag) stored in a personal,
git-ignored `.tk/views.json`.

**Architecture:** Tags are a new `Ticket` field written to `tickets.jsonl` and cached as a
JSON text column; `CACHE` goes to 4. Views live in a new `src/views.rs` (read, validate,
save with a revision check) exposed through `/api/state` and a new `POST /api/views`. The
page (`src/web.html`, one file, existing pattern) gains a status filter, a group-by control,
address-bar state, grouped rendering with header progress, and a Views card.

**Tech Stack:** Rust (clap, rusqlite, serde_json), vanilla JS in `src/web.html`,
end-to-end tests in `tests/cli.rs` that run the real binary.

**Spec:** `docs/superpowers/specs/2026-12-12-views-and-tags-design.md`

## Global Constraints

- `tickets.jsonl` keys stay sorted (fields declared alphabetically in `Ticket`); `tags` is
  omitted when empty, a missing key reads as empty, `SCHEMA` stays 1.
- `CACHE` in `src/store.rs` goes from 3 to 4.
- A tag is trimmed and lowercased; refused if it contains whitespace or a comma, or starts
  with `#`. Blank pieces (from `""` or `a,,b`) are dropped. Stored sorted, de-duplicated.
- Views never go into `tickets.jsonl`, git, `tk.db`, or agent output (`tk context`).
- `.tk/views.json` is `{ "version": 1, "views": [...] }`, git-ignored via `.tk/views.json`
  in the project's `.gitignore`.
- View lanes: `doing`, `ready`, `blocked`, `open`, `done`, `cancelled`. Groupings:
  `status`, `milestone`, `tag`. The name `All tickets` is reserved (built in, not saved).
- Page writes use the existing `api()` helper (token header); `--read-only` refuses them
  (the server already returns 405 for every POST without a token).
- Every error message names the next thing to do, as existing messages do.
- No browser dialogs (`alert`/`confirm`/`prompt`): use in-page controls.
- Run `cargo test` and `cargo clippy --all-targets` clean before every commit.

## Review Focus

1. **Old data:** a `tickets.jsonl` written before tags, and an existing `tk.db` at cache
   version 3, must load with no error and no change to the file. (Task 1 test
   `tags_old_files_load_unchanged`.)
2. **Two tabs saving views:** the second save must be refused (409), not overwrite the
   first. (Task 4 test `views_save_refuses_a_stale_rev`.)
3. **A broken `views.json`** (hand-edited, invalid JSON): the page must still load tickets
   and say views could not be read, and the file must not be overwritten. (Task 4 test
   `views_unreadable_file_is_reported_not_overwritten`.)
4. **A ticket with two tags under group-by-tag** appears in both groups, and a ticket with no
   tags under "No tag"; header progress ignores the Statuses filter but keeps the others.
   (Task 6 browser check items 2–4.)
5. **Old Activity links** (`/?view=activity`) still open Activity, and a view link to a
   deleted view opens All tickets with a notice. (Task 5 check item 5, Task 7 check item 6.)

---

### Task 1: Tags on tickets, stored and set from the CLI

**Files:**
- Modify: `src/model.rs` (`Ticket`, new `normalise_tags`)
- Modify: `src/store.rs` (`DDL`, `CACHE`, `insert_ticket`, `load`)
- Modify: `src/main.rs` (`Cmd::Add`, `Cmd::Edit`, `NewTicket`, `TicketEdit`, `create_ticket`, `edit_ticket`)
- Modify: `src/check.rs` (`merge_same`)
- Modify: `src/web.rs` (`add_ticket`, `edit` build `NewTicket`/`TicketEdit`: pass `tags: Vec::new()` / `tags: None` for now)
- Test: `tests/cli.rs`

**Interfaces:**
- Produces: `Ticket.tags: Vec<String>` (serde `default`, `skip_serializing_if = "Vec::is_empty"`, declared between `status` and `title`).
- Produces: `pub fn normalise_tags(raw: &[String]) -> Result<Vec<String>>` in `src/model.rs`. Each entry may hold several comma-separated tags.
- Produces: `NewTicket.tags: Vec<String>`, `TicketEdit.tags: Option<Vec<String>>` (None leaves alone; `Some` sets the full list, empty clears).
- Produces: CLI `tk add --tag a,b` and `tk edit --tag a,b` / `--tag ""`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn tags_are_set_normalised_and_cleared() {
    let e = Env::new();
    e.ok(&["add", "Login fix", "--code", "L1", "--tag", "Auth, billing,auth"]);
    assert!(e.jsonl().contains("\"tags\":[\"auth\",\"billing\"]"), "{}", e.jsonl());
    e.ok(&["edit", "L1", "--tag", "auth"]);
    assert!(e.jsonl().contains("\"tags\":[\"auth\"]"));
    e.ok(&["edit", "L1", "--tag", ""]);
    assert!(!e.jsonl().contains("\"tags\""));
    let err = e.fails(&["add", "Bad", "--tag", "two words"]);
    assert_eq!(err.trim(), "Tag \"two words\" must not contain spaces or commas, or start with #. Try a tag such as auth.");
    assert!(e.fails(&["add", "Bad", "--tag", "#auth"]).contains("start with #"));
}

#[test]
fn tags_old_files_load_unchanged() {
    let e = Env::new();
    e.ok(&["add", "Old ticket", "--code", "O1"]);
    let before = e.jsonl();
    assert!(!before.contains("tags"));
    // A cache from before tags: force cache version 3, then read.
    rusqlite_set_user_version(&e.dir.join(".tk/tk.db"), 3);
    e.ok(&["list"]);
    assert_eq!(e.jsonl(), before);
}

#[test]
fn check_fix_unions_tags_of_the_same_ticket() {
    // Two copies of one ticket (same id and created_at) with different tags merge to the union.
    let e = Env::new();
    e.ok(&["add", "Shared", "--code", "S1", "--tag", "auth"]);
    let line = e.jsonl();
    let other = line.replace("\"tags\":[\"auth\"]", "\"tags\":[\"billing\"]");
    std::fs::write(e.dir.join(".tk/tickets.jsonl"), format!("{line}{other}")).unwrap();
    e.run(&["check", "--fix"]);
    assert!(e.jsonl().contains("\"tags\":[\"auth\",\"billing\"]"), "{}", e.jsonl());
}
```

`rusqlite_set_user_version(path, v)` is a small test helper in `tests/cli.rs` that opens the
file with `rusqlite::Connection` and runs `PRAGMA user_version=v` (add `rusqlite` to
`[dev-dependencies]` if it is not usable from tests).

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test --test cli tags_ check_fix_unions`
Expected: FAIL (`unexpected argument '--tag'`).

- [ ] **Step 3: Implement**

- `normalise_tags`: split each entry on `,`, trim, lowercase, drop blanks; refuse a piece
  containing whitespace or starting with `#` with the exact message in the test (the piece
  as typed, trimmed); sort and dedup.
- Cache: `tags TEXT NOT NULL DEFAULT '[]'` on `tickets`, holding a JSON array; write with
  `serde_json::to_string(&t.tags)`, read with `serde_json::from_str` (fall back to empty).
  `CACHE = 4`.
- Add: `#[arg(long, value_delimiter = ',')] tag: Vec<String>` with doc "Comma-separated
  tags, such as auth,billing". Edit: `#[arg(long)] tag: Option<String>` with doc
  "Comma-separated tags; replaces the list (\"\" clears it)"; add `--tag` to the edit
  "Nothing to change" message list.
- `create_ticket` / `edit_ticket` call `normalise_tags` before opening the write, like
  `normalise_priority`; `edit_ticket` writes the column only when the list differs.
- `merge_same`: union the copies' tags, sorted.

- [ ] **Step 4: Run the tests**

Run: `cargo test`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src/ tests/cli.rs Cargo.toml
git commit -m "Add tags to tickets"
```

### Task 2: Tags in CLI filters, show, JSON and search

**Files:**
- Modify: `src/main.rs` (`Filters`, `filter`, `NARROW`, `Cmd::Search`)
- Modify: `src/render.rs` (`show` meta line, `ticket_json`)
- Test: `tests/cli.rs`

**Interfaces:**
- Consumes: `Ticket.tags`, `normalise_tags` (Task 1).
- Produces: `Filters.tag: Option<String>` (`--tag`, "Only tickets with this tag") used by `tk list`, `tk ready`, `tk next`.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn tags_filter_show_json_and_search() {
    let e = Env::new();
    e.ok(&["add", "Login fix", "--code", "L1", "--tag", "auth,billing"]);
    e.ok(&["add", "Invoice PDF", "--code", "I1", "--tag", "billing"]);
    e.ok(&["add", "Untagged", "--code", "U1"]);
    assert_eq!(codes(&e.ok(&["list", "--tag", "Auth"])), vec!["L1"]);
    assert_eq!(codes(&e.ok(&["ready", "--tag", "billing"])), vec!["L1", "I1"]);
    assert!(e.ok(&["show", "L1"]).contains("tags: auth, billing"));
    let j: serde_json::Value = serde_json::from_str(&e.ok(&["show", "U1", "--json"])).unwrap();
    assert_eq!(j["tags"], serde_json::json!([]));
    assert_eq!(codes(&e.ok(&["search", "auth"])), vec!["L1"]);
}
```

- [ ] **Step 2: Run it to make sure it fails**

Run: `cargo test --test cli tags_filter_show_json_and_search`
Expected: FAIL (`unexpected argument '--tag'`).

- [ ] **Step 3: Implement**

- `filter`: a ticket passes `--tag x` when `t.tags` contains `x` trimmed and lowercased.
- `NARROW`: "Narrow with --project, --milestone, --kind, --tag or --assignee, or pass --limit 0."
- `show`: `tags: a, b` in the meta line after `kind`, only when non-empty.
- `ticket_json`: always insert `"tags"` (an empty array when none).
- `Cmd::Search`: also match when any tag contains the text.

- [ ] **Step 4: Run the tests**

Run: `cargo test`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src/ tests/cli.rs
git commit -m "Filter, show and search tickets by tag"
```

### Task 3: Tags on the page

**Files:**
- Modify: `src/web.rs` (`state` ticket objects, `add_ticket`, `edit`)
- Modify: `src/web.html` (`F`, `matches`, `renderChips`, `chipsFor`, ticket panel props, `openForm`, `renderSide`)
- Test: `tests/cli.rs`

**Interfaces:**
- Consumes: `NewTicket.tags`, `TicketEdit.tags` (Task 1).
- Produces: `/api/state` tickets carry `"tags": [..]`; `POST /api/tickets` and `/api/ticket/<id>/edit` accept `"tags": [..]` (edit: absent leaves alone).
- Produces (page): `F.tag` (string, "" = any).

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn serve_reads_and_writes_tags() {
    // Using the existing serve test helpers (start_server, http, post_to, token from the page).
    // POST /api/tickets {"title":"Login fix","tags":["Auth","billing"]} -> 201
    // GET /api/state -> that ticket's "tags" == ["auth","billing"]
    // POST /api/ticket/<id>/edit {"tags":[]} -> 201; state shows "tags": []
    // POST /api/tickets {"title":"Bad","tags":["two words"]} -> 400, error contains "must not contain spaces"
}
```

Write it with the same header setup as `serve_changes_status_notes_and_fields_like_the_cli`.

- [ ] **Step 2: Run it to make sure it fails**

Run: `cargo test --test cli serve_reads_and_writes_tags`
Expected: FAIL (state has no `tags`).

- [ ] **Step 3: Implement the server side**

`state`: add `"tags": t.tags`. `add_ticket`: `tags: list(&v, "tags")?.unwrap_or_default()`.
`edit`: `tags: list(&v, "tags")?`.

- [ ] **Step 4: Implement the page**

- `F.tag`; `matches` requires `t.tags.includes(F.tag)` when set; a chip "Tag auth" in
  `renderChips`.
- Rows: one chip per tag after the kind chip, styled like the kind chip; hidden when
  `F.tag` equals that tag (as milestone is today).
- Ticket panel: a `Tags` prop listing the tags.
- Form: a `Tags` field (`f-tags`, comma-separated, `datalist` of existing tags), sent as
  `tags: value.split(",")`; prefilled on Edit and on New sub-ticket.
- Sidebar: a `Tags` card after Kinds, same markup as Kinds: each tag with its count, sorted
  by count then name; clicking toggles `F.tag`.

- [ ] **Step 5: Run the tests and check in a browser**

Run: `cargo test` — all pass. Then `cargo build && (cd <scratch project> && tk serve)` with
the farm demo (`scripts/demo-farm.sh <scratch dir>`, then `tk edit B1 --tag feed,barn`):
1. B1's row shows `feed` and `barn` chips; the Tags card lists both with counts.
2. Clicking `feed` in the card filters to B1 and shows a "Tag feed" chip that removes it.
3. Edit B1 in the form, clear Tags, save: chips disappear.

- [ ] **Step 6: Commit**

```bash
git add src/web.rs src/web.html tests/cli.rs
git commit -m "Show, set and filter tags on the tk serve page"
```

### Task 4: Views storage and API

**Files:**
- Create: `src/views.rs`
- Modify: `src/main.rs` (`mod views;`, `init` adds `.tk/views.json` to `.gitignore`; make `ensure_line` `pub(crate)`)
- Modify: `src/web.rs` (`state` adds views fields; POST route `/api/views`)
- Test: `tests/cli.rs`

**Interfaces:**
- Produces in `src/views.rs`:
  - `pub const FILE: &str = "views.json";`
  - `pub struct Loaded { pub views: serde_json::Value /* array */, pub rev: String, pub error: Option<String> }`
  - `pub fn load(dir: &Path) -> Loaded` — missing file: `views = []`, `rev = ""`, no error. Unreadable or invalid: `views = []`, `rev` = hash of the bytes, `error = Some("…views.json could not be read (…). Fix or delete it; views are not saved until then.")`.
  - `pub fn save(dir: &Path, rev: &str, views: &serde_json::Value) -> std::result::Result<String, (u16, String)>` — returns the new rev. 409 when `rev` ≠ current rev ("Views were changed in another tab. The list has been reloaded; make your change again."); 409 also when the current file is unreadable; 400 for an invalid list.
  - Validation: an array of objects; each `name` non-empty after trim, unique case-insensitively, not `All tickets`; `group` ∈ {status, milestone, tag} (default status); `statuses` ⊆ lanes; `milestone`, `kind`, `assignee`, `tag`, `q` strings (default ""). Stored with exactly these keys.
  - Rev is `store::hash(bytes)`; file written with `store::write_atomic` as `{"version":1,"views":[...]}` pretty-printed.
  - First save calls `crate::ensure_line(<dir parent>/.gitignore, ".tk/views.json")`.
- Produces in `/api/state`: `"views"`, `"views_rev"`, `"views_error"` (null or string), `"project_key"` (first 12 hex chars of `store::hash` of the canonical `.tk` path).
- Produces: `POST /api/views {"rev": "...", "views": [...]}` → 201 `{"rev": "..."}`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn views_round_trip_and_stay_out_of_git() {
    // fresh Env + start_server; GET /api/state: views == [], views_rev == "", project_key is 12 hex chars
    // POST /api/views {"rev":"","views":[{"name":"In progress","statuses":["doing"],"group":"status"}]} -> 201, returns rev
    // GET /api/state: views[0].name == "In progress", views[0].milestone == "", views_rev == returned rev
    // .tk/views.json exists; .gitignore contains the line ".tk/views.json"; tickets.jsonl unchanged
    // tk context output does not contain "In progress" view name text from views.json
}

#[test]
fn views_save_refuses_a_stale_rev() {
    // save once with rev "" -> rev1; save again with rev "" -> 409, error contains "another tab"
    // file still holds the first list
}

#[test]
fn views_reject_bad_lists() {
    // duplicate names (case-insensitive) -> 400; name "All tickets" -> 400;
    // group "week" -> 400; statuses ["later"] -> 400; empty name -> 400
}

#[test]
fn views_unreadable_file_is_reported_not_overwritten() {
    // write "{not json" to .tk/views.json; GET /api/state -> 200, tickets present,
    // views == [], views_error contains "could not be read"; POST /api/views with the reported rev -> 409;
    // file still "{not json"
}

#[test]
fn views_are_refused_read_only() {
    // start_server with --read-only; POST /api/views -> 405 (as other writes)
}

#[test]
fn init_ignores_views_file() {
    // .gitignore after Env::new() (which runs tk init) contains ".tk/views.json"
}
```

Write each with the existing serve helpers; assertions as in the comments.

- [ ] **Step 2: Run them to make sure they fail**

Run: `cargo test --test cli views_ init_ignores_views_file`
Expected: FAIL (no `views` in state; 404 on `/api/views`).

- [ ] **Step 3: Implement `src/views.rs`, the route and `init`**

Route `_ if path == "/api/views" => save_views(&ctx.dir, &body)` next to `/api/tickets`;
`save_views` parses `{rev, views}` and calls `views::save`, returning `json!({"rev": new})`.

- [ ] **Step 4: Run the tests**

Run: `cargo test`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src/views.rs src/main.rs src/web.rs tests/cli.rs
git commit -m "Store personal views in .tk/views.json behind /api/views"
```

### Task 5: Page state — statuses filter, group-by control, address, Activity tab, folds

**Files:**
- Modify: `src/web.html`

**Interfaces:**
- Consumes: `S.project_key` (Task 4), `F.tag` (Task 3).
- Produces (page globals used by Tasks 6–7):
  - `F` gains `statuses: []` (lanes; empty = all) and `group: "status"`.
  - `let viewName = ""` ("" = All tickets).
  - `function viewOf(F) -> {statuses, milestone, kind, assignee, tag, q, group}` — the saveable part of `F`.
  - `function applyView(v)` — sets `F` from a view object (missing keys → defaults) and the search box.
  - `function writeAddress()` — `history.replaceState` with `?view=<name>` when a saved view is chosen, plus every setting that differs from it; for no saved view, every non-default setting (`status=doing,ready&group=milestone&milestone=M2&kind=…&assignee=…&tag=…&q=…`); `&tab=activity` when on Activity; the `#hash` kept.
  - `function readAddress() -> {view, overrides, tab}` — inverse of `writeAddress`; `?view=activity` alone means `tab=activity` (old links).
  - `function foldKey() -> string` — `"tk-folds:" + S.project_key + ":" + (viewName || "*") + ":" + F.group`.

- [ ] **Step 1: Statuses control and filter**

A "Status" button in the filter bar opening a small in-page menu with one checkbox per lane
(labels from `GROUPS`). `matches` drops tickets whose `lane(t)` is not in `F.statuses` when
it is non-empty. A chip "Hiding: Done, Cancelled" (names of unchecked lanes) with × to show
all.

- [ ] **Step 2: Group-by control**

A "Group: Status ▾" button with Status / Milestone / Tag; sets `F.group` and re-renders
(Tasks 6 adds the milestone and tag layouts; until then they fall back to status).

- [ ] **Step 3: Address and tab**

Call `writeAddress()` from `render()`; `start()` uses `readAddress()`. `setTab` writes
`?tab=activity` instead of `?view=activity`.

- [ ] **Step 4: Folds per project and view**

Replace the single `collapsed` set: load it from `localStorage[foldKey()]` whenever
`viewName` or `F.group` changes; default `["done","cancelled"]` for `F.group === "status"`,
else empty. Folding writes to `localStorage[foldKey()]` only.

- [ ] **Step 5: Check in a browser** (farm demo, `tk serve`)

1. Unchecking Done and Cancelled hides those groups; the address shows `status=doing,ready,blocked,open`; reload keeps it.
2. Group: Milestone updates the address (`group=milestone`); reload keeps it.
3. Folding Ready, reloading: still folded. A second project served on the same port does not see that fold.
4. The search box and the milestone/kind/assignee/tag chips round-trip through the address.
5. `/?view=activity` opens Activity and the address becomes `?tab=activity`.

- [ ] **Step 6: Commit**

```bash
git add src/web.html
git commit -m "Page: status filter, group-by control and state in the address"
```

### Task 6: Group by milestone and tag, with header progress

**Files:**
- Modify: `src/web.html` (`renderList`, group header markup, `layoutGroups` unchanged)

**Interfaces:**
- Consumes: `F.group`, `F.statuses`, `matches`, `foldKey` (Task 5).
- Produces:
  - `function matchesIgnoringStatus(t)` — `matches` without the `F.statuses` check.
  - `function groupsFor(ts) -> [{ key, label, members, progress: {done, n} | null }]`.

- [ ] **Step 1: Implement `groupsFor`**

- `status`: today's groups and in-group ordering, `progress: null`.
- `milestone`: one group per milestone in the sidebar's order (`localeCompare` with
  `numeric: true`), then `—` labelled "No milestone"; members keep `next_order`-style
  ordering: unfinished first by `S.next_order` position, then done by `closed_at` desc.
- `tag`: one group per tag, alphabetical, then "No tag"; a ticket with several tags is a
  member of each.
- `progress` for milestone and tag groups: over `S.tickets.filter(matchesIgnoringStatus)`
  in that group, excluding `cancelled`: `n` = count, `done` = count with status done.
- Empty groups (no visible members) are not shown.

- [ ] **Step 2: Header**

For groups with `progress`, the header shows the name, a thin bar (reuse `.pbar` styling,
done colour) and `x% of n`; rows keep the status glyph and `groupRows` nesting.

- [ ] **Step 3: Check in a browser** (farm demo; tag B1 `feed,barn`, B2 `feed`, C1 `barn`)

1. Group by milestone: groups M1, M2, M3 in sidebar order, then No milestone; header percentages equal the sidebar's Milestones card with no filters.
2. Hide Done: headers keep the same percentages.
3. Filter tag `feed`, group by milestone: M2 header counts only feed tickets in M2.
4. Group by tag: B1 appears under both `barn` and `feed`; untagged tickets under "No tag".
5. Folding a milestone group survives the 5-second refresh and a reload.

- [ ] **Step 4: Commit**

```bash
git add src/web.html
git commit -m "Page: group tickets by milestone or tag with progress"
```

### Task 7: The Views card

**Files:**
- Modify: `src/web.html` (`renderSide`, new view functions, `load`)

**Interfaces:**
- Consumes: `S.views`, `S.views_rev`, `S.views_error`, `POST /api/views` (Task 4); `viewOf`, `applyView`, `viewName`, `writeAddress`, `readAddress` (Task 5).
- Produces:
  - `function isEdited() -> bool` — `viewOf(F)` differs from the chosen saved view (or from the defaults for All tickets).
  - `async function saveViews(list)` — `api("/api/views", {rev: S.views_rev, views: list})`, then `load()`; on error, `load()` and `toast(error)`.

- [ ] **Step 1: Card**

First card in the sidebar: "Views", then "All tickets" (built in) and each saved view in
order; the chosen one marked `on`, with "· edited" when `isEdited()`. Choosing one calls
`applyView` (All tickets = defaults), sets `viewName`, `render()`.

- [ ] **Step 2: Saving**

When edited: **Save** (overwrite the chosen view; not offered for All tickets) and **Save as
new** (inline name input in the card; Enter saves; refused names show the server's error).
With `!S.edit` (read-only) the card lists views but offers no Save, rename, delete or reorder.

- [ ] **Step 3: Manage**

A "⋯" button per saved view opens an in-page menu: Rename (inline input), Move up, Move
down, Delete (the menu item turns into "Delete ‘name’? Yes / No"). Each change sends the
whole list through `saveViews`.

- [ ] **Step 4: Notices**

`S.views_error` shows as a line in the card. A `?view=<name>` that matches no saved view:
apply All tickets, `toast("No view named “name”. Showing All tickets.")`, and rewrite the
address.

- [ ] **Step 5: Check in a browser** (farm demo)

1. Hide Done, group by milestone, Save as new "Left by milestone": card lists it, chosen; `.tk/views.json` holds it; `git status` does not show it.
2. Change the tag filter: "· edited" appears with Save; reload keeps "· edited" (address carries the change); Save clears it.
3. Two tabs: save in one, then save in the other: the second shows the "another tab" toast and the list reloads.
4. Rename, move, delete (with Yes/No) each update the card and the file.
5. `tk serve --read-only`: views are listed and can be chosen; no Save or ⋯.
6. `/?view=Gone` opens All tickets with the notice.
7. Write `{bad` into `.tk/views.json`: tickets still show; the card shows the error; Save as new reports the conflict and the file is unchanged.

- [ ] **Step 6: Commit**

```bash
git add src/web.html
git commit -m "Page: saved views in the sidebar"
```

### Task 8: Documentation

**Files:**
- Modify: `README.md` (page section: tags, views, `.tk/views.json`; Files section: `views.json` is personal and git-ignored; CLI examples with `--tag`)
- Modify: `skill/SKILL.md` (command table: `--tag` on add, edit, list, ready, next)
- Modify: `skill/planning.md` (tags are optional, for domains a slice touches; a structural slice may carry several)

- [ ] **Step 1: Write the changes** in the files' existing style (short lines, commands in backticks).

- [ ] **Step 2: Verify**

Run: `cargo test` — all pass (the skill is embedded; `skill_install` tests still pass).
Run: `cargo build --release && ./target/release/tk add --help | grep -- --tag` — shows the flag.

- [ ] **Step 3: Commit**

```bash
git add README.md skill/
git commit -m "Document tags and views"
```
