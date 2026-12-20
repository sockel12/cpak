#!/bin/sh
# Prints line coverage per crate as a Markdown table, from the JSON export of
# `cargo llvm-cov`, and the total percent, rounded down, as the last line.
#
#   coverage-report.sh <llvm-cov json> <workspace root>
set -eu

jq --raw-output --arg root "$2/" '
    [.data[0].files[]
     | (.filename | ltrimstr($root) | split("/")) as $path
     | {crate: (if $path[0] == "crates" then $path[1] else $path[0] end),
        covered: .summary.lines.covered, count: .summary.lines.count}]
    | group_by(.crate)
    | map({crate: .[0].crate, covered: (map(.covered) | add), count: (map(.count) | add)})
    | (map(.covered) | add) as $covered
    | (map(.count) | add) as $count
    | def percent: if .count == 0 then 0 else (.covered * 100 / .count | floor) end;
      "| Crate | Lines covered | Lines | Percent |",
      "|---|---:|---:|---:|",
      (.[] | "| `\(.crate)` | \(.covered) | \(.count) | \(percent)% |"),
      "| **Total** | **\($covered)** | **\($count)** | **\({covered: $covered, count: $count} | percent)%** |",
      "",
      ({covered: $covered, count: $count} | percent)
' "$1"
