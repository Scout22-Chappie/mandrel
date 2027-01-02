"""Preflight CI commands and transitive acceptance scripts; audit DXGI readback identities."""
import argparse
import ast
import json
from pathlib import Path
import re


HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
# A test identifier in an exclusion list is not an adapter argument.
SOFTWARE = re.compile(r'''(?ix)
    \bwarp\b | D3D_DRIVER_TYPE_(?:WARP|SOFTWARE|REFERENCE) | EnumWarpAdapter
    | \badapter[\s"'=,:-]+auto\b | Adapter::Auto\b
''')
SCRIPT = re.compile(r'(?i)\b(?:[\w.-]+/)*[\w.-]+\.(?:ps1|py|cmd|bat|sh)\b')


def check_inputs():
    workflow = ROOT / '.github/workflows/ci.yml'
    text = workflow.read_text(encoding='utf8')
    normal, gpu = text.split('\n  gpu:\n')
    if re.findall(r'(?m)^\s*MANDREL_CI_DEVICE:\s*(\S+)', normal) != ['none']:
        raise ValueError('ordinary jobs must forbid all device creation')
    if re.findall(r'(?m)^\s*MANDREL_CI_DEVICE:\s*(\S+)', gpu) != ['hardware']:
        raise ValueError('GPU job must require explicit hardware')
    for required in ("github.event_name == 'push'", 'github.ref_name == github.event.repository.default_branch',
                     "vars.MANDREL_WINDOWS_GPU_RUNNER != ''", 'runs-on: ${{ vars.MANDREL_WINDOWS_GPU_RUNNER }}',
                     'MANDREL_CI_DEVICE_LOG:', 'ci_device.py --evidence'):
        if required not in gpu:
            raise ValueError(f'missing GPU safeguard: {required}')
    if '*cache' in gpu or 'download-artifact' in gpu:
        raise ValueError('do not reuse untrusted build products on the GPU runner')

    # Includes scripts called by PowerShell and Python helpers imported locally.
    pending = [*workflow.parent.glob('*.y*ml'), HERE / 'single-view.json', HERE / 'hardware.json']
    visited = {Path(__file__).resolve()}
    while pending:
        path = pending.pop()
        if path in visited:
            continue
        visited.add(path)
        source = path.read_text(encoding='utf-8-sig')
        if match := SOFTWARE.search(source):
            raise ValueError(f'{path}: software or fallback selection {match.group()!r}')
        names = set(SCRIPT.findall(source.replace('\\', '/')))
        if path.suffix == '.py':
            for node in ast.walk(ast.parse(source, filename=str(path))):
                if isinstance(node, ast.ImportFrom) and node.module:
                    names.add(node.module.replace('.', '/') + '.py')
                elif isinstance(node, ast.Import):
                    names.update(a.name.replace('.', '/') + '.py' for a in node.names)
        for name in names:
            for base in (path.parent, HERE, ROOT):
                child = base / name
                if child.is_file():
                    pending.append(child.resolve())
                    break
    print('CI device policy: commands, scripts and fixtures inspected:', len(visited) - 1)


def evidence(path):
    devices = set()
    with path.open(encoding='utf8') as log:
        for line in log:
            info = json.loads(line)
            if not (info['requested'] == info['actual'] == 'hardware' and info['name'].strip()):
                raise ValueError(f'nonphysical device: {info}')
            devices.add((info['name'], info['vendor_id'], info['device_id'], info['feature_level']))
    if not devices:
        raise ValueError('no device evidence')
    for name, vendor, device, level in sorted(devices):
        print(f'{name}: vendor={vendor:04x} device={device:04x} feature_level={level}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--evidence', type=Path)
    args = parser.parse_args()
    if args.evidence:
        evidence(args.evidence)
    else:
        check_inputs()
