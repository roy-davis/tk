# tk

A local SQLite ticket tracker for coding agents. One binary, offline, one command per intent.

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
tk next                     # first ready ticket, in full
tk start B1
tk note B1 "recording feed in kg"
tk done B1 --note - < report.md
```

`tk --help` lists every command. `tk template` prints the brief template.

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
- `.gitattributes` sets `merge=union` on the JSONL, so two branches that add tickets merge
  as clean text. `tk check --fix` then merges copies of one ticket edited on both branches
  and renumbers the later-created of two tickets that share an id. References made after
  that ticket existed move with it. Writes are refused until duplicates are fixed, so no
  line is lost.

## Development

```sh
cargo test --release        # end-to-end tests, including the 2,000-ticket timing check
```
