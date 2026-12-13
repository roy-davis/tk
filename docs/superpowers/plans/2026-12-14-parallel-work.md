# Parallel work Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let several builders work tk tickets at once in git worktrees, sharing one set of tickets, with an In review state and one builder per ticket; and give `deliver-ticket` tk as a tracker and a parallel route.

**Architecture:** A new `src/git.rs` reads git metadata (no `git` process) to tell whether the current folder is a linked worktree, where its main checkout is, and which branch it is on. `store::find_dir` uses it so every command in a worktree reads and writes the main checkout's `.tk/`. Status `review` joins the statuses and counts as unfinished; a ticket gains an optional `branch` that `tk start` records and checks. The page and saved views learn the new status. The `deliver-ticket` skill (outside this repo) gains a tk tracker option and a `stages/parallel.md`.

**Tech Stack:** Rust (clap, rusqlite, serde_json), vanilla JS in `src/web.html`, markdown skills.

**Spec:** `docs/superpowers/specs/2026-12-14-parallel-work-design.md`

## Global Constraints

- tk never runs `git`, creates worktrees, branches or merges. It only reads git metadata files.
- When detection fails in any way (no git, `.git` unreadable, main checkout without `.tk/`, bare main repository), tk behaves exactly as today.
- Old data loads unchanged: a `tickets.jsonl` without `review` or `branch` is byte-for-byte the same after any read; `branch` is left out of the JSONL when empty (`skip_serializing_if = "Option::is_none"`).
- The cache version goes from 4 to 5, so existing caches rebuild.
- Statuses, in order: `open`, `doing`, `review`, `done`, `cancelled`. `review` is unfinished.
- Exact text:

| Where | Text |
| --- | --- |
| `tk context`, in a linked worktree | `Tickets: shared with the main checkout at <path>.` |
| `tk start`, held on another branch | `<name> is already in progress on branch <branch>. Pick another ticket, or run tk reopen <name> if nobody is working on it.` |
| `tk start`, held with no branch recorded, started from a worktree | `<name> is already in progress. Pick another ticket, or run tk reopen <name> if nobody is working on it.` |
| `tk review` on open | `<name> is open. Run tk start <name> first.` |
| `tk review` on done or cancelled | `<name> is <status>. Run tk reopen <name> first.` |
| `tk show` | `branch: <branch>` line after `tags:` |
| Page status label | `In review` |
| Unknown status in `tk list --status` | `Unknown status <s>. Use open, doing, review, done, cancelled, blocked or ready.` |

- `deliver-ticket` lives in `~/.claude/skills/deliver-ticket/`, outside git. Copy it to `~/.claude/skill-backups/deliver-ticket-2026-12-14/` before the first edit (not under `~/.claude/skills/`, where a copy would load as a second skill).

## Review Focus

1. A worktree placed inside the main checkout's folder (for example `.claude/worktrees/x`) must use the main checkout's tickets, not the copy checked out in the worktree that the upward walk finds first.
2. Two builders running `tk start` on the same ticket at the same moment from different worktrees: exactly one succeeds.
3. Git setups where detection must fall back to today's behaviour: no repository, a main checkout without `.tk/`, a worktree on a detached HEAD (start records no branch).
4. Old data: a `views.json` listing `doing` but not `review` shows In review tickets; a cache at version 4 and a JSONL without `branch` load unchanged.
5. The whole parallel loop in git (two worktrees, review, rebase, fast-forward merge, done, commit) never produces a change or conflict in `.tk/tickets.jsonl` on a branch, and `tk check` stays clean.

---

### Task 1: One set of tickets across worktrees

**Files:**
- Create: `src/git.rs`
- Modify: `src/main.rs` (`mod git;`, `context`), `src/store.rs` (`find_dir`)
- Test: `tests/cli.rs`

**Interfaces:**
- Produces: `pub struct Worktree { pub main: PathBuf, pub branch: Option<String> }` and `pub fn linked_worktree(cwd: &Path) -> Option<Worktree>` in `src/git.rs`: `Some` only when `cwd` is inside a linked worktree (its top folder's `.git` is a file whose `gitdir:` points into a common git dir via `commondir`). `main` is the main checkout's top folder (parent of the common git dir); `branch` is `Some(name)` when the worktree's `HEAD` reads `ref: refs/heads/<name>`, `None` when detached.
- Produces: `pub fn locate() -> Option<(PathBuf, bool)>` in `src/store.rs` returning the `.tk` dir and whether it is shared from the main checkout; `find_dir()` becomes `locate().map(|(d, _)| d)`.
- Produces (tests): `Env::worktree(&self, name: &str, inside: bool) -> PathBuf` runs `git worktree add -q -b tk/<name> <path>` with `<path>` = `<dir>/.claude/worktrees/<name>` when `inside`, else a sibling temp folder; `Env::in_wt(&self, wt: &Path, args) -> String` asserts success.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn worktree_uses_main_checkout_tickets() {
    let e = Env::new();
    e.git(&["init", "-q", "-b", "main"]);
    e.ok(&["add", "Feed log", "--code", "B1"]);
    e.git(&["add", "-A"]); e.git(&["commit", "-qm", "base"]);
    let wt = e.worktree("b1", false);
    let copy_before = std::fs::read_to_string(wt.join(".tk/tickets.jsonl")).unwrap();
    e.ok(&["add", "Added after the worktree", "--code", "C1"]);
    assert!(e.in_wt(&wt, &["list"]).contains("C1"));            // sees main's tickets
    e.in_wt(&wt, &["note", "B1", "from the worktree"]);
    assert!(e.jsonl().contains("from the worktree"));            // writes land in main
    assert_eq!(std::fs::read_to_string(wt.join(".tk/tickets.jsonl")).unwrap(), copy_before);
    assert!(e.in_wt(&wt, &["context"]).contains(&format!("Tickets: shared with the main checkout at {}.", e.dir.display())));
    assert!(!e.ok(&["context"]).contains("shared with the main checkout"));
}

#[test]
fn worktree_inside_the_main_checkout_uses_main_tickets() {   // Review Focus 1
    // same setup with e.worktree("b1", true); a note from inside lands in e.jsonl(),
    // and <wt>/.tk/tickets.jsonl is unchanged.
}

#[test]
fn worktree_falls_back_without_main_tk() {                     // Review Focus 3
    // git repo whose main checkout has no .tk/: commit a project folder `app/` that has .tk/
    // (tk init run in app/), worktree add; tk run in <wt>/app uses <wt>/app/.tk (its own copy),
    // and a plain temp dir outside git with .tk/ still works (existing tests cover that).
}
```

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test --test cli worktree_`
Expected: FAIL — `C1` missing from the worktree's list (it reads its own copy).

- [ ] **Step 3: Implement `git::linked_worktree` and `store::locate`**

Walk up from `cwd` to the first folder containing `.git`. If `.git` is a directory, return `None` (main checkout). If it is a file, read `gitdir: <path>` (relative to that folder if not absolute), read `<gitdir>/commondir` (relative to gitdir), canonicalise, `main` = its parent. `locate()`: if `linked_worktree(cwd)` gives a `main` whose `.tk/` is a directory, return `(main/.tk, true)`; otherwise today's upward walk with `false`. `context()` prints the shared line first (text mode only; JSON gains `"shared_from": <path or null>`).

- [ ] **Step 4: Run the tests to verify they pass**

Run: `cargo test --test cli worktree_` then `cargo test`
Expected: PASS, whole suite green.

- [ ] **Step 5: Commit**

```bash
git add src/git.rs src/store.rs src/main.rs tests/cli.rs
git commit -m "Share the main checkout's tickets with every worktree"
```

### Task 2: In review

**Files:**
- Modify: `src/model.rs` (`STATUSES`, `unfinished`), `src/main.rs` (`Cmd::Review`, `apply_status`, `List` status check), `src/render.rs` (`status_color`), `src/check.rs` if it lists statuses in text
- Test: `tests/cli.rs`

**Interfaces:**
- Consumes: nothing from Task 1.
- Produces: status `"review"`; `unfinished(s)` true for open, doing, review; `Cmd::Review { id: String, note: Option<String> }` (same `--note` arg as `Done`), implemented by `close(&id, note, "review")` after a status check; `apply_status` accepts `review` only from `doing` (and as a no-op from `review`).

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn review_sits_between_doing_and_done() {
    let e = Env::new();
    e.chain();                                   // A1 blocks B1
    assert!(e.fails(&["review", "A1"]).contains("A1 is open. Run tk start A1 first."));
    e.ok(&["start", "A1"]);
    let out = e.run_in(&e.dir, &["review", "A1", "--note", "-"], Some("built it; 12 tests"), &[]);
    assert_eq!(out.code, 0, "{}", out.err);
    assert!(e.ok(&["show", "A1"]).contains("built it; 12 tests"));
    assert!(e.ok(&["list"]).contains("review"));                          // default list shows it
    assert_eq!(codes(&e.ok(&["list", "--status", "review"])), vec!["A1"]);
    assert!(!e.ok(&["ready"]).contains("B1"));                          // B1 still blocked
    e.ok(&["start", "A1"]);                                              // back to doing
    e.ok(&["review", "A1"]);
    e.ok(&["done", "A1"]);
    assert!(e.ok(&["ready"]).contains("B1"));
    assert!(e.fails(&["review", "A1"]).contains("A1 is done. Run tk reopen A1 first."));
    e.ok(&["reopen", "A1"]); e.ok(&["start", "A1"]); e.ok(&["review", "A1"]);
    e.ok(&["reopen", "A1"]);
    assert!(e.ok(&["show", "A1"]).contains("open"));
    assert!(e.fails(&["list", "--status", "nope"]).contains("Use open, doing, review, done, cancelled, blocked or ready."));
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cargo test --test cli review_sits_between_doing_and_done`
Expected: FAIL — `unrecognized subcommand 'review'`.

- [ ] **Step 3: Implement**

`review` colour in `status_color`: `"36"` (cyan). `tk start` on a `review` ticket moves it to `doing` (branch rules come in Task 3). `tk check`'s done-with-unfinished checks need no change once `unfinished` includes review; confirm by reading `check.rs`.

- [ ] **Step 4: Run the test and the suite**

Run: `cargo test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ tests/cli.rs
git commit -m "Add the In review status and tk review"
```

### Task 3: One builder per ticket

**Files:**
- Modify: `src/model.rs` (`Ticket.branch`), `src/store.rs` (DDL, `insert_ticket`, `load`, `CACHE = 5`), `src/main.rs` (`Cmd::Start`, reopen, `set_status` callers), `src/render.rs` (`show`, `ticket_json`)
- Test: `tests/cli.rs`

**Interfaces:**
- Consumes: `git::linked_worktree` (Task 1), status `review` (Task 2).
- Produces: `Ticket.branch: Option<String>` (serde: `default`, `skip_serializing_if = "Option::is_none"`, declared in alphabetical position after `body`); `ticket_json` always includes `"branch"` (null when unset); `fn start_ticket(c, g, id, here: Option<&str>) -> Result<()>` in `main.rs` holding the rules below, called inside `Store::write`.

Rules (`here` = the current worktree's branch, `None` in the main checkout or on a detached HEAD):
- open → doing, record `branch = here`.
- doing or review, `ticket.branch == here` (both `None` counts as equal) → allowed; review → doing; doing → no change.
- doing or review, otherwise → refused with the Global Constraints text (with branch if the ticket has one).
- `tk reopen` sets `branch = None`. `tk done` and `tk review` keep it.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn start_in_a_worktree_records_the_branch() {
    // git init, add B1, commit, wt = e.worktree("b1", false)
    // e.in_wt(&wt, ["start","B1"]); e.ok(["show","B1"]) contains "branch: tk/b1";
    // show --json has "branch": "tk/b1"; e.jsonl() contains "\"branch\":\"tk/b1\"";
    // e.in_wt(&wt, ["start","B1"]) again succeeds (same branch);
    // review from wt, start from wt → status doing again;
    // e.fails(["start","B1"]) (main checkout) contains
    //   "B1 is already in progress on branch tk/b1. Pick another ticket, or run tk reopen B1 if nobody is working on it."
    // e.ok(["reopen","B1"]); show no longer has "branch:".
}

#[test]
fn second_start_from_another_worktree_is_refused() {
    // two worktrees b1, b2; start B1 in b1; start B1 in b2 fails naming tk/b1.
    // start in main (no branch) of C1; start C1 from b2 fails with the no-branch text;
    // start C1 again from main succeeds (no branch = no branch).
}

#[test]
fn simultaneous_starts_one_wins() {                             // Review Focus 2
    // spawn `tk start B1` from b1 and b2 at once (std::thread, 10 rounds with reopen between);
    // each round exactly one exit code 0.
}

#[test]
fn detached_worktree_records_no_branch() {                     // Review Focus 3
    // git worktree add --detach <path>; start there → show has no "branch:".
}

#[test]
fn branch_field_keeps_old_lines_unchanged() {                  // Review Focus 4
    // write a v4-era jsonl line by hand (no branch), set cache user_version to 4 with
    // rusqlite_set_user_version, run tk list, assert the file bytes are unchanged.
}
```

- [ ] **Step 2: Run them to verify they fail**

Run: `cargo test --test cli start_in_a_worktree second_start simultaneous detached branch_field`
Expected: FAIL — no `branch:` line; second start succeeds.

- [ ] **Step 3: Implement** as the rules above; the refusal check reads the ticket inside the same `Store::write` transaction, which is already an immediate transaction, so concurrent starts serialise.

- [ ] **Step 4: Run the tests and the suite**

Run: `cargo test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ tests/cli.rs
git commit -m "Record the builder's branch and refuse a second start"
```

### Task 4: `tk context` shows what is in review

**Files:**
- Modify: `src/main.rs` (`context`)
- Test: `tests/cli.rs`

**Interfaces:**
- Consumes: `review`, `branch`.
- Produces: text output gains an `In review:` section after `In progress:`, one line per ticket from `render::lines` followed by `  on <branch>` when set; in-progress lines also gain `  on <branch>`. JSON gains `"in_review": [ticket_json…]` beside `"in_progress"`.

- [ ] **Step 1: Write the failing test** `context_lists_in_review_with_branches`: one ticket doing on `tk/b1`, one in review on `tk/b2`; `tk context` contains `In review:`, the review ticket's code and `on tk/b2`, and `on tk/b1` under In progress; `--json` has `in_review` with one entry whose `branch` is `tk/b2`.
- [ ] **Step 2: Run it** — `cargo test --test cli context_lists_in_review` — Expected: FAIL, no `In review:`.
- [ ] **Step 3: Implement.** Read the current `context` text layout first and match its heading style.
- [ ] **Step 4: Run** `cargo test` — Expected: PASS.
- [ ] **Step 5: Commit** — `git commit -m "Show in-review tickets and branches in tk context"`

### Task 5: The whole loop in git

**Files:**
- Test: `tests/cli.rs`

**Interfaces:**
- Consumes: Tasks 1–4. Produces nothing new; it pins Review Focus 5. If it fails, the fix belongs in the task whose behaviour is wrong; record which.

- [ ] **Step 1: Write the test** `parallel_loop_never_touches_tickets_on_branches`:
  1. git init on `main`, `tk add` B1 and C1 (independent), commit.
  2. Worktrees `b1`, `c1`; in each, `tk start`, write a file (`b1.txt`, `c1.txt`), `git commit -qam`, `tk review`.
  3. `git -C <wt> diff main --name-only` lists no `.tk/` path, for both.
  4. In main: `git merge --ff-only tk/b1`, `tk done B1`, `git commit -qam "tk: B1 done" -- .tk/tickets.jsonl`.
  5. In `c1`: `git rebase -q main` succeeds; in main: `git merge --ff-only tk/c1`, `tk done C1`, commit.
  6. `tk check` reports no problems; `tk list --all` shows B1 and C1 done with their branches; `git status --porcelain` in main is empty.
- [ ] **Step 2: Run it** — `cargo test --test cli parallel_loop` — Expected: PASS (it exercises finished behaviour). It is a guard: if it passes first time, ledger that as expected; if it fails, debug.
- [ ] **Step 3: Commit** — `git commit -m "Test the parallel loop end to end in git"`

### Task 6: The page and saved views

**Files:**
- Modify: `src/web.rs` (state counts, ticket `branch`), `src/views.rs` (`LANES`, `load`), `src/web.html`
- Test: `tests/cli.rs`

**Interfaces:**
- Consumes: `review`, `branch`.
- Produces: state tickets carry `"branch"`; `counts` has `"review"`; `views::LANES` = `["doing","review","ready","blocked","open","done","cancelled"]`; `views::load` adds `"review"` right after `"doing"` in any view whose `statuses` contains `doing` but not `review` (the file itself is not rewritten).
- The page's Status menu goes through `apply_status`, not the `tk start` branch rules: the owner may move any ticket, including one a builder holds.
- Page: `GROUPS` gains `["review","In review"]` after In progress; `--review` colour in both themes (left to the builder; distinct from the others); `glyph("review")`; `STATUS_OPTS` gains In review after In progress; ticket panel shows a Branch property when set; the Progress card shows In review as its own stat and bar segment; `rowOrder` sorts review by `updated_at`, newest first; the progress card's `c.open` counts review as unfinished.

- [ ] **Step 1: Write the failing tests**
  - `serve_state_has_review_and_branch`: a ticket in review on `tk/b1` (from a worktree); `Page::state()` ticket has `"status":"review"` and `"branch":"tk/b1"`, and `counts.review == 1`; posting `{"status":"review"}` for an open ticket is refused with 400 and the `tk review` text.
  - `views_written_before_review_show_it` (Review Focus 4): write `.tk/views.json` with one view `statuses: ["doing","ready"]`; state `views[0].statuses == ["doing","review","ready"]`; the file bytes are unchanged.
- [ ] **Step 2: Run them** — `cargo test --test cli serve_state_has_review views_written_before` — Expected: FAIL.
- [ ] **Step 3: Implement the Rust side, run the tests** — Expected: PASS.
- [ ] **Step 4: Implement the page, then check it in a browser** (`cargo build`, serve a demo project with one ticket in each status, one with a branch):
  1. The In review group sits between In progress and Ready.
  2. The ticket panel shows Branch and the Status menu offers In review; setting it on an in-progress ticket moves it to the In review group.
  3. The Progress card shows In review.
  4. A saved view with statuses `doing` only shows both In progress and In review groups.
  5. Status menu in the toolbar lists In review.
- [ ] **Step 5: Commit** — `git commit -m "Page: In review group, branch and status"`

### Task 7: Docs and the tk skill

**Files:**
- Modify: `README.md`, `skill/SKILL.md`, `skill/recovery.md` if it lists statuses

- [ ] **Step 1: README.** Add a "Parallel work" section after Tags: worktrees share the main checkout's tickets; `tk start` in a worktree records the branch and refuses a second builder; `tk review`; done means merged; `tk context` shows In review with branches; `/deliver-ticket` runs the loop. Update the status list and the page section (In review group).
- [ ] **Step 2: `skill/SKILL.md`.** Add `tk review B1 [--note -]` to the writing table; status lists include review; a short "In a worktree" section with the three rules from the spec's tk skill section; the what's-next rule: when two or more tickets are ready, say how many can run in parallel and that `/deliver-ticket` can run them.
- [ ] **Step 3: Check** — `cargo test` (the skill install test reads these files) and `cargo build --release && ./target/release/tk review --help`.
  Expected: PASS; help shows `--note`.
- [ ] **Step 4: Commit** — `git commit -m "Document parallel work"`

### Task 8: `deliver-ticket`: tk tracker and the parallel route

**Files (outside the repo):**
- Back up: `~/.claude/skills/deliver-ticket/` → `~/.claude/skill-backups/deliver-ticket-2026-12-14/`
- Modify: `SKILL.md`, `stages/plan.md`, `stages/build.md`, `stages/evaluate.md`
- Create: `stages/parallel.md`

- [ ] **Step 1: Back up** — `mkdir -p ~/.claude/skill-backups && cp -R ~/.claude/skills/deliver-ticket ~/.claude/skill-backups/deliver-ticket-2026-12-14` — Expected: the copy's `SKILL.md` matches (`diff -r` empty).
- [ ] **Step 2: `SKILL.md`.** `Tracker` setting gains `| tk`. Starting or resuming: with tk and no ticket named, take the parallel route. Routes table gains **Parallel** (`batch → build → evaluate → triage → merge → next batch`). Stages table gains `parallel.md`. Rules: "The human merges and closes" gains the parallel exception (owner confirms each batch, the agent merges and runs `tk done`); the parallel route ignores `Merges` and `CI` and stays local.
- [ ] **Step 3: `stages/parallel.md`.** The spec's "The parallel route" section as instructions: which tickets it takes; batches fixed at `Subagents at once`; the builder's instructions (worktree on `tk/<code>` from main, first command `tk start <code>` inside it, brief or handoff prompt, `Executor model`, `tk note`, full check, `tk review <code> --note -`, questions noted and reported, never guessed); evaluation inputs; one triage-and-merge report per batch; the merge steps (rebase in the worktree, full check, `git merge --ff-only`, `tk done`, commit `.tk/tickets.jsonl` as `tk: <code> done`, remove worktree and branch; main checkout must be on main and clean apart from `.tk/`); conflict handling (abort, fresh subagent with brief, branch and conflict, retry; two failures go to the owner); held-back branches; closing a PRD's ticket after its last slice; every subagent counts against the cap.
- [ ] **Step 4: Other stages.** `plan.md`: with tk, slices become tk tickets via the tk skill's planning guidance or the tk-planner agent, each brief names its handoff prompt's path, and the PRD's `Slices:` line lists codes. `build.md`: with tk, slice close runs `tk review` and reports with `tk note`; with tk and the parallel route, the build stage hands over to `parallel.md`. `evaluate.md`: with tk, raise tickets with `tk add` (brief from the findings row) and write the codes into the Decision column.
- [ ] **Step 5: Check** — every relative link in the skill resolves (`grep -o '([a-z/-]*\.md)'` each file, test each path exists); every tk command the skill names exists in `tk --help` (`tk review`, `tk start`, `tk done`, `tk note`, `tk context`, `tk ready`, `tk add`, `tk show`); the spec's numbered steps 1–8 each appear in `parallel.md`.
  Expected: no missing link, command or step.
- [ ] **Step 6: Record** — no git commit (outside the repo); list the changed files and the backup path in the ledger.
