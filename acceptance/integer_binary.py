"""Inspect arithmetic in a linked Windows x64 image, including static libraries.
Moves, shuffles and bit masks are not arithmetic on floating-point values.
Does not inspect dynamically loaded libraries or prove the absence of indirect calls.
"""
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

def resolve_dumpbin():
    tool=shutil.which("dumpbin")
    if tool:
        return tool
    vswhere=Path(os.environ["ProgramFiles(x86)"])/"Microsoft Visual Studio/Installer/vswhere.exe"
    paths=subprocess.check_output([vswhere,"-latest","-products","*","-requires",
        "Microsoft.VisualStudio.Component.VC.Tools.x86.x64","-find",
        r"VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe"],encoding="utf-8")
    return sorted(paths.splitlines())[-1]

def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()

arith=re.compile(r"^(?:f\w+|v?cvt\w*|v?(?:add|sub|mul|div|min|max|sqrt|round|rcp|rsqrt|addsub|hadd|hsub|dp|comi|ucomi|cmp\w*|fm\w*|fnm\w*|reduce|rndscale|scalef|getexp|getmant|fixupimm|range|exp2|rcp14|rsqrt14|rcp28|rsqrt28)(?:ss|sd|ps|pd|ph|sh))$")
path,report=map(lambda x:Path(x).resolve(),sys.argv[1:])
before=digest(path)
dumpbin=resolve_dumpbin()
headers=subprocess.check_output([dumpbin,"/NOLOGO","/HEADERS",path])
if b"8664" not in headers:
    raise RuntimeError("expected x64 PE")
listing=subprocess.check_output([dumpbin,"/NOLOGO","/DISASM:NOBYTES",path])
ops=Counter()
hits=[]
for line in listing.decode("ascii",errors="replace").splitlines():
    item=re.match(r"^\s*([0-9a-fA-F]+):\s+(\w+)",line)
    if item:
        addr,op=item.groups()
        op=op.lower()
        ops[op]+=1
        if arith.fullmatch(op):
            hits.append([addr,op])
if not ops["ret"] or not ops["call"] or digest(path)!=before:
    raise RuntimeError("incomplete disassembly or changed binary")
summary=dict(sha256=before,instructions=sum(ops.values()),arithmetic_hits=len(hits),
             linked_image=str(path),external_dlls="not_audited")
report.write_text(json.dumps(dict(summary=summary,hits=hits,opcodes=ops),indent=2))
print(json.dumps(summary))
sys.exit(int(bool(hits)))
