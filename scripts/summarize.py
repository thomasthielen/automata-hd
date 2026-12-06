#!/usr/bin/env python3
"""Summarizes CSV files written by the example `hd_criteria` into the numbers reported in the thesis.

Usage:
    python scripts/summarize.py [--with-sink] FILE.csv [FILE.csv ...]

Several files (for example the runs with random tDCWs for different parameters) are summed up.
Sizes are counted as in the column `hd`, i.e. without the rejecting sink, unless `--with-sink`
is given, in which case `hd_total` is used (a minimal total HD-tNCW). "Already minimal" always
compares the generated automaton, which is total, with `hd_total`.

If the files have the column `spot_d` (flag `spot` of `hd_criteria`), samples that the search left
undecided are settled with Spot's d-size: `spot_d = hd` means d = hd, `spot_d > hd` means d > hd.
Both columns are counted without the sink, so they are compared directly.
"""

import argparse
import csv
import sys
from collections import Counter


def read(paths):
    rows = []
    for path in paths:
        with open(path, encoding="utf-8-sig", newline="") as f:
            rows.extend(csv.DictReader(f))
    return rows


def main():
    parser = argparse.ArgumentParser(description=(__doc__ or "").partition("\n")[0])
    parser.add_argument("files", nargs="+", help="CSV files written by hd_criteria")
    parser.add_argument(
        "--with-sink",
        action="store_true",
        help="report sizes with the rejecting sink (column hd_total instead of hd)",
    )
    args = parser.parse_args()

    rows = read(args.files)
    if not rows:
        sys.exit("no samples")
    size_column = "hd_total" if args.with_sink else "hd"
    size = lambda r: int(r[size_column])
    holds = lambda r, c: r[c] == "1"
    has_spot = "spot_d" in rows[0]

    neither = [r for r in rows if not holds(r, "cell") and not holds(r, "successor")]
    dbp = [r for r in neither if r["d_eq_hd"] == "1"]
    not_dbp = [r for r in neither if r["d_eq_hd"] == "0"]
    undecided = [r for r in neither if r["d_eq_hd"] == ""]

    lines = [
        ("samples", len(rows)),
        ("already minimal (ncw_size = hd_total)",
         sum(r["ncw_size"] == r["hd_total"] for r in rows)),
        ("empty residual (C_L needs a sink to be total)",
         sum(holds(r, "empty_residual") for r in rows)),
        (f"largest {size_column}", max(size(r) for r in rows)),
        (f"{size_column} = 1", sum(size(r) == 1 for r in rows)),
        (f"{size_column} <= 2", sum(size(r) <= 2 for r in rows)),
        ("C_L deterministic", sum(holds(r, "deterministic") for r in rows)),
        ("  of these: a class with several states",
         sum(holds(r, "deterministic") and int(r["max_class_size"]) > 1 for r in rows)),
        ("  of these: cell criterion fails",
         sum(holds(r, "deterministic") and not holds(r, "cell") for r in rows)),
        ("cell criterion holds", sum(holds(r, "cell") for r in rows)),
        ("successor criterion holds", sum(holds(r, "successor") for r in rows)),
        ("neither cell nor successor criterion", len(neither)),
        ("  DBP (pruning found)", len(dbp)),
        ("  HD-helpful", len(not_dbp)),
        ("  undecided", len(undecided)),
        (f"  of these: {size_column} >= 3", sum(size(r) >= 3 for r in neither)),
        (f"  of these: {size_column} = 3", sum(size(r) == 3 for r in neither)),
    ]
    width = max(len(name) for name, _ in lines)
    print(f"{len(args.files)} file(s): {', '.join(args.files)}")
    for name, value in lines:
        print(f"{name:<{width}}  {value:>7}")

    # sanity checks: the criteria are sufficient, so d = hd whenever one of them holds
    contradictions = [
        r["seed"]
        for r in rows
        if (holds(r, "cell") or holds(r, "successor") or holds(r, "deterministic"))
        and r["d_eq_hd"] != "1"
    ]
    if contradictions:
        print(f"WARNING: a criterion holds but d = hd is not certified, seeds {contradictions}")

    print()
    print("witnesses:", dict(sorted(Counter(r["witness"] or "-" for r in rows).items())))
    print(f"{size_column} of the HD-helpful samples:", sorted(size(r) for r in not_dbp))
    print(f"distribution of {size_column}:", dict(sorted(Counter(size(r) for r in rows).items())))

    if has_spot:
        print()
        settled = Counter()
        for r in undecided:
            d = r["spot_d"]
            if d.isdigit():
                d, hd = int(d), int(r["hd"])
                if d < hd:
                    print(f"WARNING: seed {r['seed']}: Spot finds d = {d} < hd = {hd}")
                settled["d = hd" if d == hd else "d > hd" if d > hd else "d < hd (ANOMALY)"] += 1
            else:
                settled[d or "missing"] += 1
        print("undecided samples, settled by Spot:", dict(sorted(settled.items())))
        for r in not_dbp:
            if r["spot_d"].isdigit() and int(r["spot_d"]) <= int(r["hd"]):
                print(f"WARNING: seed {r['seed']}: search says d > hd, Spot finds d = {r['spot_d']}")
        print("(hd, Spot d) of the samples with d > hd:",
              sorted((int(r["hd"]), r["spot_d"]) for r in not_dbp))
        for column in ("spot_minimal", "spot_prunings"):
            print(f"{column}:", dict(sorted(Counter(r[column] or "-" for r in rows).items())))


if __name__ == "__main__":
    main()
