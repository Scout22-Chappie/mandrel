"""Scope-specific migration inventory and LLVM IR check. No dependencies."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sys

parser = argparse.ArgumentParser()
parser.add_argument("--integer-ir",type=Path,help="production integer executable crate LLVM IR")
parser.add_argument("--output",type=Path,required=True)
args = parser.parse_args()
# This is a lower bound. An alias, implicit conversion or transitive dependency
# may escape source inspection. LLVM evidence applies to just the supplied unit.
source = re.compile(r"\b(?:f(?:16|32|64|128)|half[1-4]?|(?:double|float)[1-4]?(?:x[1-4])?|[A-Z0-9_]+_FLOAT)\b")
forbidden = re.compile(r"\b(?:half|bfloat|float|double|fp128|x86_fp80|fadd|fsub|fmul|fdiv|frem|fcmp|fneg|fptosi|fptoui|uitofp|sitofp|fpext|fptrunc)\b")
def digest(data):
    return hashlib.sha256(data).hexdigest()

def scan(paths,pattern):
    records=[]
    for p in sorted(paths):
        data=p.read_bytes()
        hits=[]
        for n,line in enumerate(data.decode("utf-8").splitlines(),1):
            if m:=pattern.search(line):
                hits.append([n,m.group()])
        records.append(dict(path=str(p),sha256=digest(data),lines=hits))
    return records

if args.integer_ir:
    ir=args.integer_ir
    if not ir.is_file() or b"mandrel_integer" not in ir.read_bytes() or b"define " not in ir.read_bytes():
        raise ValueError("expected production executable crate IR")
    dep=Path("target/release/mandrel-integer.d").read_text().splitlines()[0].split(": ",1)[1]
    files=[Path(token.replace("\\ "," ")) for token in re.split(r"(?<!\\) ",dep) if token]
    if not files or not any(p.name=="raster.hlsl" for p in files):
        raise ValueError("missing source dependency manifest")
    results=scan(files,source)+scan([ir],forbidden)
    scope="integer executable crate and its first-party source dependencies"
else:
    files=[p for p in Path("src").rglob("*") if p.suffix in (".rs",".hlsl")]
    results=scan(files,source)
    scope="all Rust and HLSL files in src"
affected=sum(bool(r["lines"]) for r in results)
summary=dict(scope=scope,files=len(results),affected_files=affected,
             affected_lines=sum(len(r["lines"]) for r in results),
             external_libraries="not_audited",independent_holdout="pending")
args.output.write_text(json.dumps(dict(summary=summary,records=results),indent=2))
print(json.dumps(summary))
sys.exit(int(bool(affected)))
