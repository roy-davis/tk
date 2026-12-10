# Writing a ticket brief

Load this only when writing or repairing a ticket body. `tk template` prints the skeleton:

```
Job: what this delivers. Actor: who it is for. Surfaces: screens, units or files it touches.
Must already exist: tickets or codes this depends on (also recorded with tk block).
Out of scope: what a neighbouring ticket owns.
Done when: a checkable outcome, including the tests and walkthrough required.
Context budget: the files and document sections to read, never whole documents.
UI requirements: screens and states, or "No screens".
Source: the plan, ADR or decision this ticket comes from.
```

Every line is optional except two. **Done when** stops an agent from stopping early;
**Context budget** stops it from wandering. `tk add` warns when either is missing.

## Done when

Write it so another agent could check it without asking you.

- Name the observable result: a command that passes, a screen that shows a state, a file
  that exists with a given section.
- Name the tests: which suite, and what the new cases cover.
- Name the walkthrough if there is UI: the path and the states to visit.
- No "works well", "is clean", "is complete". Those cannot be checked.

Weak: `Done when: feed logging is implemented.`

Strong: `Done when: npm test -- feed passes with new tests for logging and duplicate feeds;
docs/feed.md §2 describes the API; a walkthrough of /feed/new shows an empty form, a logged
feed for the cow, and the duplicate warning.`

## Context budget

List the smallest set of files and sections that could be enough.

- Files by path, documents by section: `docs/delivery-plan.md §2.3`, never a whole doc.
- Prefer interfaces and tests to implementations.
- Five to ten entries is usual. More means the ticket is too big; split it.
- If the agent will need to search, say where: `search src/feed/ for FeedLog`.

## Other lines

- **Job / Actor / Surfaces**: one sentence each. Surfaces bound the blast radius.
- **Must already exist**: mirror the blockers so the reader sees why. The blockers themselves
  are recorded with `--blocked-by` or `tk block`.
- **Out of scope**: name the neighbouring ticket that owns it (`B2 owns low-stock alerts`).
- **UI requirements**: screens and states, or `No screens`.
- **Source**: the plan or ADR, and the section.

## User-side style

Product tickets can instead describe behaviour from the user's side ("Old MacDonald logs the
cow's morning hay from the barn tablet…"), followed by the same Done when and Context budget lines.

## Rules that repeat

Anything that applies to every slice belongs in `.tk/conventions.md`, which `tk context`
prints at session start. Do not copy it into bodies.
