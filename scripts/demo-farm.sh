#!/usr/bin/env bash
# Builds a sample tk project, Old MacDonald's farm, for trying tk and for README screenshots.
# Usage: scripts/demo-farm.sh [dir]   (default: ./old-macdonalds-farm; the dir must not exist)
set -euo pipefail

dir="${1:-old-macdonalds-farm}"
if [ -e "$dir" ]; then
  echo "$dir already exists. Pass a new directory." >&2
  exit 1
fi
mkdir -p "$dir"
cd "$dir"
git init -q
tk init --no-claude >/dev/null

agent() { TK_AUTHOR=agent tk "$@" >/dev/null; }
human() { TK_AUTHOR=human tk "$@" >/dev/null; }

human add "D1 · Measure hay in kilograms, not bales" --code D1 --kind decision --milestone M2 --body - <<'BRIEF'
Job: settle the unit for feed records. Actor: Old MacDonald.
Done when: decision recorded in docs/decisions/0001-hay-in-kg.md with the bale weight used for old records.
Context budget: docs/feeding.md "Units".
Source: farm meeting, 3 December.
BRIEF

human add "A1 · Animal register" --code A1 --kind slice --milestone M1 --body - <<'BRIEF'
Job: record and list the animals on the farm. Actor: Old MacDonald. Surfaces: src/animals/register.rs; the Animals screen.
Must already exist: nothing.
Out of scope: ear tags (A3); feeding (M2).
Done when: cargo test animals passes; walkthrough adds a cow, a pig and a duck and lists them by barn.
Context budget: docs/animals.md §1–2.
UI requirements: list, empty state, add form.
Source: docs/delivery-plan.md M1.
BRIEF

human add "A2 · Barns and fields" --code A2 --kind slice --milestone M1 --blocked-by A1 --body - <<'BRIEF'
Job: record barns and fields and which animals live where. Actor: Old MacDonald. Surfaces: src/places/.
Must already exist: animal register (A1).
Done when: cargo test places passes; walkthrough moves the cows from the north field to the barn.
Context budget: docs/animals.md §3; src/animals/register.rs.
UI requirements: map list with counts per barn and field.
Source: docs/delivery-plan.md M1.
BRIEF

human add "A3 · Ear-tag scanner import" --code A3 --kind slice --milestone M1 --blocked-by A1 --body - <<'BRIEF'
Job: import ear-tag numbers from the barn's handheld reader. Actor: the farmhand. Surfaces: src/animals/import.rs.
Must already exist: animal register (A1).
Out of scope: buying the reader.
Done when: importing samples/reader-export.csv adds tags to 12 animals; unknown tags are listed, not dropped.
Context budget: docs/animals.md §4; samples/reader-export.csv.
UI requirements: import screen with a result summary.
Source: docs/delivery-plan.md M1.
BRIEF

human add "B1 · Daily feed log" --code B1 --kind slice --milestone M2 --blocked-by A1,D1 --body - <<'BRIEF'
Job: log what each animal ate today, in kilograms. Actor: Old MacDonald. Surfaces: src/feeding/log.rs; the Feed screen.
Must already exist: animal register (A1); hay measured in kg (D1).
Out of scope: low-stock alerts (B2); the weekly report (B3).
Done when: cargo test feeding passes; walkthrough logs hay for the cows and corn for the hens, and the totals match.
Context budget: docs/feeding.md §1–3; src/animals/register.rs.
UI requirements: one row per animal, with quick-fill from yesterday.
Source: docs/delivery-plan.md M2.
BRIEF

human add "B2 · Low-stock alerts" --code B2 --kind slice --milestone M2 --blocked-by B1 --body - <<'BRIEF'
Job: warn when hay or corn will run out within five days. Actor: Old MacDonald.
Must already exist: daily feed log (B1).
Done when: with 40 kg of hay left and 10 kg a day eaten, the alert shows; at 60 kg it does not.
Context budget: docs/feeding.md §4.
Source: docs/delivery-plan.md M2.
BRIEF

human add "B3 · Weekly feed report" --code B3 --kind slice --milestone M2 --blocked-by B1,A2 --body - <<'BRIEF'
Job: a one-page report of feed per barn per week. Actor: Old MacDonald.
Must already exist: daily feed log (B1); barns and fields (A2).
Done when: the report for the week of 1 December matches docs/samples/feed-week-49.pdf.
Context budget: docs/feeding.md §5; docs/samples/feed-week-49.pdf.
Source: docs/delivery-plan.md M2.
BRIEF

human add "C4 · Draw the barn icons" --code C4 --kind asset --milestone M3 --assignee Sam --body - <<'BRIEF'
Job: icons for the hen house, cow shed, pig sty and duck pond. Actor: Sam.
Done when: 24px and 48px SVGs for each place are in assets/icons/places/.
Context budget: docs/brand.md "Icons".
BRIEF

human add "C5 · Photograph the hen house" --code C5 --kind asset --milestone M3 --assignee Sam --priority urgent --body - <<'BRIEF'
Job: a wide photo of the hen house for the Eggs screen header. Actor: Sam.
Done when: a 2400px-wide JPEG is in assets/photos/hen-house.jpg.
Context budget: none.
BRIEF

human add "C1 · Egg collection" --code C1 --kind slice --milestone M3 --blocked-by A2,C4 --body - <<'BRIEF'
Job: count eggs per hen house each morning. Actor: the farmhand. Surfaces: src/eggs/; the Eggs screen.
Must already exist: barns and fields (A2); barn icons (C4).
Done when: cargo test eggs passes; walkthrough records 18 eggs from the hen house and shows the week's total.
Context budget: docs/eggs.md §1–2.
UI requirements: big number buttons that work with gloves on.
Source: docs/delivery-plan.md M3.
BRIEF

human add "C1a · Count buttons for each hen house" --code C1a --kind slice --milestone M3 --parent C1 --body "Done when: tapping +1 per egg works with gloves on in the walkthrough.
Context budget: docs/eggs.md §1."
human add "C1b · Weekly egg total" --code C1b --kind slice --milestone M3 --parent C1 --body "Done when: the week's total matches the sum of the daily counts in the test.
Context budget: docs/eggs.md §2."

human add "C2 · Milk yield chart" --code C2 --kind slice --milestone M3 --blocked-by A1 --priority high --body - <<'BRIEF'
Job: chart litres of milk per cow per day. Actor: Old MacDonald.
Must already exist: animal register (A1).
Done when: the chart for Daisy shows the last 30 days and matches samples/milk-daisy.csv.
Context budget: docs/milk.md §1; samples/milk-daisy.csv.
Source: docs/delivery-plan.md M3.
BRIEF

human add "Set up the vet's portal account" --kind chore --assignee "Old MacDonald" --priority low --body "Done when: the vet can log in and see the animal register.
Context budget: none."
human add "Duck pond depth gauge reads zero after rain" --kind bug --milestone M1 --body - <<'BRIEF'
Job: the pond gauge shows 0 cm for an hour after heavy rain. Actor: the farmhand.
Done when: a reading taken while the sensor is wet is retried, and the test for it passes.
Context budget: src/sensors/pond.rs.
BRIEF
human add "Sheep shearing schedule" --kind slice --body "Done when: shearing dates are planned for spring.
Context budget: docs/sheep.md."

# Progress: what has happened so far.
agent start D1
agent note D1 "Weighed ten bales: 18 kg on average. Old records converted at 18 kg a bale."
human done D1 --note "Agreed. Kilograms from now on."
agent start A1
agent note A1 "Register saved in SQLite; cow, pig and duck added in the walkthrough."
agent done A1 --note "Done. cargo test animals: 14 passed. Branch feat/a1-animal-register."
agent start A2
agent note A2 "Barns and fields done; the north field holds the cows in summer only."
agent done A2 --note "Done. cargo test places: 9 passed."
agent start A3
agent note A3 "Reader exports CSV with a header row and Windows line endings; handled both."
agent start B1
agent note B1 "Quick-fill from yesterday saves about a minute per morning in the walkthrough."
human cancel "#16" --note "Old MacDonald sold the sheep."
human note C4 "Sam has the first two icons drafted; the duck pond one is next."

echo "Built Old MacDonald's farm in $dir. Run: cd $dir && tk serve --open"
