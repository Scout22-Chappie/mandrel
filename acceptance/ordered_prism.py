"""Ordered station check for the frozen four-corner development task."""
from fractions import Fraction
from pathlib import Path
import json
import sys
from mgb_oracle import Asset, FIXED, index, require, reject
from prism_oracle import coordinate, root


def read_prism(path, known):
    scene = Asset(path.read_bytes())
    scene.audit()
    doc = scene.doc
    require(len(doc["nodes"]) == 1 and doc["scenes"][index(doc["scene"])]["nodes"] == [0],
            "unexpected instance")
    node = doc["nodes"][0]
    require(set(node) == {"mesh", "name"} and node["name"] == known["part"], "expected untransformed part")
    prim, = doc["meshes"][index(node["mesh"])]["primitives"]
    positions = index(prim["attributes"]["POSITION"])
    indices = index(prim["indices"])
    pos, tri = (doc["accessors"][slot] for slot in (positions, indices))
    require((pos["count"], pos["componentType"], pos["type"]) == (8, FIXED, "VEC3"), "position layout")
    require((tri["count"], tri["componentType"], tri["type"]) == (36, 5125, "SCALAR"), "index layout")
    ids = [index(v) for v, in scene.rows(indices)]
    edges = set()
    for start in range(0, 36, 3):
        a, b, c = ids[start:start+3]
        for u, v in ((a, b), (b, c), (c, a)):
            require(u < 8 and u != v and (u, v) not in edges, "invalid edge")
            edges.add((u, v))
    require(all((v, u) in edges for u, v in edges), "open boundary")
    xyz = list(scene.rows(positions))
    projected = []
    for i in range(4):
        j = (i + 1) % 4
        require({(i, j), (i, i+4), (i+4, j+4)} <= edges, "missing station")
        p, q = xyz[i], xyz[i+4]
        require(p[:2] == q[:2] and abs((p[2]-q[2])*1000-known["thickness_mm"]) <= Fraction(1, 100000),
                "missing thickness")
        projected.append((160+2000*p[0], 120-2000*p[1]))
    return projected


def maximum_squared(a, b):
    require(len(a) == len(b) == 4, "four stations required")
    return max(sum((x-y)**2 for x, y in zip(p, q, strict=True)) for p, q in zip(a, b, strict=True))


def measure(folder):
    def load(path):
        return json.loads(path.read_bytes(), parse_float=Fraction, parse_constant=reject)
    known = load(Path(__file__).with_name("requirements.json"))["known"]
    line = load(folder/"lines.json")["lines"]["body.outer"]
    require(line["locked"] and line["required"], "missing locked reference")
    target = [tuple(map(coordinate, row)) for row in line["points_px"]]
    start = read_prism(folder/"initial.mgb", known)
    end = read_prism(folder/"verified.mgb", known)
    answer = dict(initial_to_line=maximum_squared(start, target),
                  line_to_analytic=maximum_squared(target, known["outer_px"]),
                  final_to_line=maximum_squared(end, target),
                  final_to_analytic=maximum_squared(end, known["outer_px"]))
    limit = known["limit_px"]**2
    require(answer["initial_to_line"] > limit >= max(answer["final_to_line"], answer["final_to_analytic"]),
            "analytic fixture mismatch")
    return dict(metric="ordered endpoint maximum, paired segment upper estimate in original px",
                squared=answer, **{key: root(value, True) for key, value in answer.items()})


if __name__ == "__main__":
    print(json.dumps(measure(Path(sys.argv[1])), default=str))
