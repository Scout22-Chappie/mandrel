"""Supplement the frozen raw inventory with a code-token audit.

This is source evidence only. It cannot establish properties of linked
libraries or of runtime-generated programs. Production shader creation
also checks the compiled instruction listing.
"""
import argparse
import hashlib
import json
import re
from pathlib import Path

COMMENTS = r'//[^\n]*|/\*.*?\*/'
STRINGS = r'(?:br|r)(?P<quote>#{0,255})".*?"(?P=quote)|b?"(?:\\.|[^"\\])*"'
TYPES = r'\b(?:f(?:16|32|64|128)|as_f(?:32|64)|as_secs_f(?:32|64)|from_secs_f(?:32|64)|[A-Z0-9_]+_FLOAT)\b'
HLSL = r'\b(?:(?:half|float|double|min16float|min10float)[1-4]?(?:x[1-4])?|asfloat|asdouble|sqrt|rsqrt|fma|exp2?|log2?|atan2?|pow|sincos|normalize|lerp|saturate|smoothstep|sin|cos)\b'
DIGITS = r'\d[\d_]*'
EXP = r'[eE][-+]?\d[\d_]*'
RUST_NUMBER = rf'(?<![\w.])(?:{DIGITS}\.(?:{DIGITS}|(?=[^\w.]))(?:{EXP})?|{DIGITS}{EXP}|{DIGITS}f(?:16|32|64|128))'
SHADER_NUMBER = rf'(?<![\w.])(?:{DIGITS}\.(?!\.)\d*|\.\d+|{DIGITS}{EXP}|{DIGITS}[fFhH])'


def hits(source, shader):
    types = TYPES + ('|' + HLSL if shader else '')
    numeric = SHADER_NUMBER if shader else RUST_NUMBER
    pattern = re.compile(rf'{COMMENTS}|{STRINGS}|(?P<hit>{types}|{numeric})', re.S)
    return [[source.count('\n', 0, m.start())+1, m['hit']]
            for m in pattern.finditer(source) if m['hit']]


def controls():
    for expression in ['let x=9.125;', '1e-6', '3f32', 'fn a(x:f64)', 't.as_secs_f64()']:
        assert hits(expression, False), expression
    for expression in ['float3 n;', 'double2x4 p;', '0.25', '.25', '2e7', 'normalize(x)', '1.0f']:
        assert hits(expression, True), expression
    for expression in ['let half=length/2;', '0..3', 'a.0', 'r#"3.2"#', 'x.0[1]']:
        assert not hits(expression, False), expression
    assert not hits('uint x=0x1f; // float4', True)
    assert hits('/* 0.5 */ sqrt(x)', True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    controls()
    records = []
    for directory in ["src","tests"]:
        for path in sorted(Path(directory).rglob("*")):
            if path.suffix not in {".rs",".hlsl"}:
                continue
            data = path.read_bytes()
            records.append(dict(path=str(path), sha256=hashlib.sha256(data).hexdigest(),
                                lines=hits(data.decode(), path.suffix == ".hlsl")))
    findings = [r for r in records if r['lines']]
    summary = dict(files=len(records), affected=len(findings),
                   scope="Rust and HLSL code tokens excluding comments and strings",
                   linked_code="not_audited", independent_holdout="pending")
    args.output.write_text(json.dumps(dict(summary=summary, records=records),indent=2))
    print(json.dumps(summary))
    for problem in findings:
        print(problem["path"],problem["lines"][:8])
    raise SystemExit(int(bool(findings)))
