"""Read-only consistency proof for the release replay. The separate CLI
reread and the independent MGB calculations remain mandatory."""
from fractions import Fraction as F
from hashlib import sha256
import argparse
import json
from pathlib import Path
from mgb_oracle import require, reject, unique
from prism_oracle import coordinate


def load(path):
    return json.loads(path.read_bytes(), parse_float=F, parse_constant=reject, object_pairs_hook=unique)


def witness_squared(point, points, closed):
    minimum = None
    for i in range(len(points) if closed else len(points)-1):
        a, b = points[i], points[(i+1) % len(points)]
        x, y = point[0]-a[0], point[1]-a[1]
        u, v = b[0]-a[0], b[1]-a[1]
        length = u*u+v*v
        require(length > 0, "degenerate witness target")
        t = min(1, max(0, F(x*u+y*v, length)))
        d = (x-t*u)**2+(y-t*v)**2
        minimum = d if minimum is None else min(minimum, d)
    require(minimum is not None, "missing witness target")
    return minimum


def direction(bound, source, target, closed, limit):
    n = len(source) if closed else len(source)-1
    m = len(target) if closed else len(target)-1
    segment = start = upper = lower = 0
    for leaf in bound["leaves"]:
        left, right = leaf["t"]
        lo, hi = leaf["bounds_px"]
        require(all(type(x) in (int, F) for x in (left, right, lo, hi)), "invalid leaf number")
        require(leaf["segment"] == segment and start == left < right <= 1 and 0 <= lo <= hi <= limit,
                "broken coverage or interval")
        require(0 <= leaf["upper_segment"] < m, "target segment")
        upper, lower = max(upper, hi), max(lower, lo)
        start = right
        if right == 1:
            segment += 1
            start = 0
    require(n > 0 and segment == n and start == 0 and
            (upper, lower) == (bound["upper_px"], bound["lower_px"]), "incomplete directed bound")
    point = bound["worst_px"]
    distance = witness_squared(point, target, closed)
    # Compare the original witness allowance exactly without rounding a root.
    tolerance = F(128, 1 << 52)*(1+abs(point[0])+abs(point[1]))
    require(max(0, lower-tolerance)**2 <= distance <= min(limit, lower+tolerance)**2,
            "witness disagreement")
    return len(bound["leaves"])


def audit(folder, summary, other=None):
    proof, task = load(folder/"verification.json"), load(folder/"expected.json")
    report = proof["reload"]
    limit = task["limit_px"]
    require(task["scope"] == "full_scene" and 0 < limit <= F(1, 2) and
            report["units"] == "original_px" and report["status"] == "pass" and
            report["max_upper_px"] == summary["reload"] <= limit and
            report["render"]["raster"]["mismatches"] == 0, "invalid verdict")
    lines = task["view"]["lines"]
    required = [key for key, v in lines.items() if v["required"]]
    require(required and sorted(required) == sorted(c["id"] for c in report["curves"]), "target mismatch")
    leaves = 0
    for curve in report["curves"]:
        line = lines[curve["id"]]
        require(line["locked"] and all(curve[k] == line[k] for k in ("part","role","revision"))
                and curve["upper_px"] <= limit and curve["budget_px"]["projection"] >= 0
                and round(curve["budget_px"]["chord"]*(1 << 128)) ==
                coordinate(line["approximation_px"])*(1 << 128), "invalid binding")
        ref = [tuple(map(coordinate, p)) for p in line["points_px"]]
        actual = curve["actual_px"]
        leaves += direction(curve["redline_to_model"], ref, actual, line["closed"], limit)
        leaves += direction(curve["model_to_redline"], actual, ref, line["closed"], limit)
    filename = "adjusted.json" if summary["case"] == "param" else "verified.mgb"
    data = (folder/filename).read_bytes()
    if other is not None:
        require(data == (other/filename).read_bytes() and
                load(other/"verification.json")["reload"]["max_upper_px"] == summary["reload"],
                "adapter comparison")
    return dict(case=summary["case"], sha256=sha256(data).hexdigest().upper(), leaves=leaves,
                upper_px=summary["reload"])


def audit_all(folder, other=None):
    records = load(folder/"summary.json")
    names = [r["case"] for r in records]
    require(len(names) > 0 and len(names) == len(set(names)), "empty or duplicate case list")
    return [audit(folder/r["case"], r, other/r["case"] if other else None) for r in records]


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("comparison", nargs="?", type=Path)
    args = parser.parse_args()
    print(json.dumps(audit_all(args.directory, args.comparison), default=str))
