# Completion report

Load this only when closing a ticket. Post the report as the closing note:

```sh
tk done B1 --note - <<'REPORT'
Branch: feat/b1-daily-feed-log
Changes: src/feed/log.rs (new FeedLog::record), src/feed/mod.rs, docs/feed.md §2.
Faults fixed: two feeds logged in the same minute were saved once (src/feed/store.rs).
Tests: npm test -- feed — 42 passed, 6 new (record, duplicates, validation).
Walkthrough: /feed/new — pick the cow, log 5 kg of hay, see it listed. Screenshots in tmp/walkthrough/B1/.
Decisions: record quantities in kg (note 3); ADR 0007 drafted for the feeding-time rule.
Follow-ups: B7 created for low-stock alerts.
REPORT
```

## Lines

| Line | What goes in it |
| --- | --- |
| Branch | The branch the work is on |
| Changes | Files or units changed, one phrase each |
| Faults fixed | Bugs found and fixed on the way, with the file |
| Tests | The command run and the result, with counts. Never "tests pass" without the command |
| Walkthrough | The path walked and the states seen, or "No screens" |
| Decisions | Choices a reviewer should know, and where they are recorded |
| Follow-ups | Work found but not done, as ticket codes (create them with `tk add`) |

## Rules

- Check the ticket's **Done when** line by line before running `tk done`. If any item is not
  met, do not close: add a note saying what is missing, then finish it or leave the ticket
  `doing` for a person.
- Long output (test logs, traces) goes in a file; the report names the path.
- Follow-ups become tickets, not prose: `tk add` them and name their codes.
- If the work was abandoned, use `tk cancel B1 --note "<why, and what replaces it>"`.
