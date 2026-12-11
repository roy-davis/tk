# When a ticket is wrong, too big or stuck

Load this only when the normal loop does not fit.

## Blocked by work nobody tracked

1. `tk add "<what is missing>" --body -` with a full brief (Done when, Context budget).
2. `tk block <new> <current>` — the current ticket stops being ready.
3. `tk note <current> "Blocked by <new>: <one line why>"`.
4. If you had started it, leave it `doing` and stop work on it. tk counts it as blocked, its
   line shows `[blocked by …]`, and `tk done` is refused until the blocker is done.
5. `tk next` — the new ticket is usually first.

## A blocker was reopened, or work was done out of order

`tk reopen A1` names finished or started work that depends on A1, and `tk check` reports
`B1 is done, but its blocker A1 is open` (or `G is done, but its sub-ticket H is open`). Check whether B1 still holds once A1 changes:
if not, `tk reopen B1` with a note saying why; if A1 is in fact finished, `tk done A1`.

## Too big

Signs: the Context budget runs past ten entries, or the Done when has unrelated parts.

1. Add sub-tickets with `--parent <current>`, each with its own Done when and budget.
2. Record the order between them with `--blocked-by`.
3. `tk note <current> "Split into B1a, B1b, B1c"`. The parent drops out of `tk ready` while
   it has open sub-tickets, and they appear instead.

## Wrong or out of date

- Brief disagrees with the code or the plan: do not guess. `tk note` the conflict with file
  and line, then either `tk edit --body -` if the fix is small and obvious, or leave it for a
  person and move on with `tk next`.
- Dependency is wrong: `tk unblock A1 B1`, with a note on B1 saying why.
- Work is no longer wanted: `tk cancel B1 --note "<why>"`.
- Closed too early: `tk reopen B1` and note what is missing.

## No Context budget

Add a note (`tk note B1 "No Context budget; used src/feed/ only"`) and choose the smallest
set of files that could work.

## Tool errors

Every error names the next command. Common ones:

| Error | Do |
| --- | --- |
| `No .tk/ folder…` | You are outside the project. `cd` into it; do not run `tk init` |
| `#12 is blocked by A1…` (start or done) | `tk show A1`, or `tk unblock A1 12` if the dependency is wrong |
| `B1 is done, but its blocker A1 is open` | See "A blocker was reopened" above |
| `G has 1 open sub-ticket: H…` | Finish H, or `tk cancel H` with a note if it is not needed |
| `B1 is done, so it cannot wait for A1 now` | `tk reopen B1` first if B1 really needs A1 |
| `G is done, so it cannot take an open sub-ticket` | `tk reopen G`, or give the new ticket another parent |
| `E is cancelled, so F no longer waits for it` | If F still needs E's work, add a blocker that does it; else `tk cancel F` |
| `tickets.jsonl has duplicate ids…` | `tk check --fix`, then check the moved references it lists |
| `tickets.jsonl line N is not a valid ticket` | Merge conflict markers. Keep both ticket lines, remove the markers, run `tk check --fix` |
| `Refused: … would make a cycle` | The plan has a loop. Note it on both tickets for a person |
| `Refused: tickets would wait on each other forever…` | A parent and its sub-ticket block each other. Order the sub-tickets among themselves instead |

Never edit `.tk/tickets.jsonl` or `.tk/tk.db` to work around an error.
