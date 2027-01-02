"""Run from repository root: python -B acceptance/game/validate.py --out target/game-071 [--hardware]"""
import argparse
from fractions import Fraction as F
from hashlib import sha256
import os
from pathlib import Path
from struct import error as StructError, pack, unpack_from
import subprocess
import sys
import traceback
import zlib

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import exact_json as json
from mgb_oracle import Asset, require
from rational_math import hypot, project_numbers
from assets import PROJECTS, runtime_metadata
from audit import (Glb, check_boxes, check_budget, check_design, check_edit, check_lod,
                   check_packed, check_precision, check_readback, check_runtime, fingerprint, meshes)


# Local material edit, destination, animated witness, socket reference.
CASES = {'A': ('leftKey', 'bronze', 'leftKey', 'leftShaft'),
         'B': ('handle', 'lacquer', 'door', 'hinge'),
         'C': ('bootL', 'felt', 'coat', 'wristR'),
         'D': ('room0_-1_0.bench', 'walnut', 'room0_-1_0.bench', 'vessel0'),
         'E': ('earL', 'mane', 'eyeL', 'poll')}


def write(path, data):
    path.write_text(json.dumps(data, indent=2), encoding='utf-8')


def load(path):
    return json.loads(path.read_bytes())


def interior_maps(folder, cli):
    # The swatch command evaluates both patterns in Mandrel's fixed-point Rhai dialect.
    # Add only the PNG resources and sampler bindings to the original MGB; retain every Q row.
    raw = (folder/'stock.mgb').read_bytes()
    h, = unpack_from('<I', raw, 12)
    doc = json.loads(raw[20:20+h])
    buf = bytearray(memoryview(raw)[28+h:])
    doc['images'], doc['textures'] = [], []
    doc['samplers'] = [dict(magFilter=9729, minFilter=9987, wrapS=10497, wrapT=10497)]
    programs = {'walnut': 'let c = 0.4 + noise(701, (x + y/8) % 64)*0.4 + noise(702, i)*0.15;',
                'tweed': 'let c = 0.5 + ((x%3 + y%2)%3)/8.0 + noise(704, i)*0.2;'}
    for j, (name, formula) in enumerate(programs.items()):
        code = ('let samples=[]; for i in 0..4096 { let x=i%64; let y=i/64; '+formula+
                ' samples.push([c, c, c]); } #{width:64, height:64, linear:samples}')
        (folder/f'{name}.rhai').write_text(code, encoding='ascii')
        cli('swatch', f'{name}.rhai', '-o', f'{name}.png')
        png = (folder/f'{name}.png').read_bytes()
        doc['images'].append(dict(name=name, bufferView=len(doc['bufferViews']), mimeType='image/png'))
        doc['textures'].append(dict(sampler=0, source=j))
        mat = next(m for m in doc['materials'] if m['name'] == name)
        mat['pbrMetallicRoughness']['baseColorTexture'] = dict(index=j)
        doc['bufferViews'].append(dict(buffer=0, byteOffset=len(buf), byteLength=len(png)))
        buf.extend(png)
        buf.extend(bytes(-len(buf) % 4))
    doc['buffers'][0]['byteLength'] = len(buf)
    header = json.dumps(doc, separators=(',', ':')).encode()
    header += b' ' * (-len(header) % 4)
    with (folder/'source.mgb').open('wb') as dst:
        dst.write(pack('<4sIII4s', b'MGB\0', 1, 28+len(header)+len(buf), len(header), b'JSON'))
        dst.write(header)
        dst.write(pack('<I4s', len(buf), b'BIN\0'))
        dst.write(buf)


def samples(case, node):
    probe = dict(op='query', key=dict(node=node, primitive=0), vertices=[0])
    queries = [probe]
    if case != 'D':
        queries.extend(dict(probe, pose=dict(animation=0, time_s=t)) for t in (0, 1, 2))
    return queries


def edit(case, folder, cli):
    source = Asset((folder/'source.mgb').read_bytes())
    check_design(case, source)
    part, finish, witness, socket = CASES[case]
    nodes = {n['name']: i for i, n in enumerate(source.doc['nodes'])}
    slot = next(i for i, m in enumerate(source.doc['materials']) if m['name'] == finish)
    key = dict(node=nodes[part], primitive=0)
    queries = samples(case, nodes[witness])
    write(folder/'edit.json', [dict(op='open', path='source.mgb'), dict(op='query_asset_capabilities'),
          dict(op='asset_edit', strict=True, key=key, edits=[dict(kind='material', material=slot)]),
          dict(op='asset_fidelity', strict=True), *queries, dict(op='save', path='input.mgb')])
    results = cli('studio', 'edit.json')['results']
    capability = next(p for p in results[1]['primitives'] if p['key'] == key)
    require(capability['material_edit'] and capability['material'] != slot, 'material edit capability')
    fidelity = results[3]
    require(fidelity['strict_ok'] and len(fidelity['bindings']) == len(meshes(source.doc)), 'strict MGB audit')
    worst = max(b['max_pose_error_mm'] for b in fidelity['bindings'])
    require(worst == 0 and len(fidelity['poses']) == len(queries), 'MGB pose drift or missing samples')
    write(folder/'reload.json', [dict(op='open', path='input.mgb'), *queries, dict(op='query_asset_capabilities')])
    reopened = cli('studio', 'reload.json')['results']
    require(results[4:-1] == reopened[1:-1], 'different query after reopening')
    current = next(p for p in reopened[-1]['primitives'] if p['key'] == key)
    require(current['material'] == slot and current['instances'] == [key['node']], 'local edit not persisted')
    if case != 'D':
        start, mid, end = [r['vertices'][0]['world_mm'] for r in reopened[2:-1]]
        require(start == end and start != mid, f'{witness}: motion did not play and loop')
    master = Asset((folder/'input.mgb').read_bytes())
    split = check_edit(source, master, key, slot)
    require(split == (case == 'D'), 'unexpected copy-on-write')
    master.audit()
    write(folder/'mgb-poses.json', dict(queries=queries, edited=results[4:-1], reopened=reopened[1:-1]))
    return master, nodes[socket], dict(part=part, material=finish, detached_instance=split,
                                      pose_samples=len(fidelity['poses']), max_pose_error_mm=worst)


def stamp(path):
    data = path.read_bytes()
    return dict(uri=path.name, bytes=len(data), fnv1a64=fingerprint(data), sha256=sha256(data).hexdigest())


def packed_poses(case, folder, cli, base, mapping):
    """Query the same binary32 witness independently and after scene packing."""
    witness = CASES[case][2]
    node = next(i for i, n in enumerate(base.doc['nodes']) if n['name'] == witness)
    commands, groups = [], []
    for name, ids in [('base.glb', [node]), ('lod.glb', [node]), ('asset.glb', [node, mapping[node]])]:
        commands.append(dict(op='open', path=name))
        for i in ids:
            queries = samples(case, i)
            groups.append(slice(len(commands), len(commands)+len(queries)))
            commands.extend(queries)
    write(folder/'sample.json', commands)
    results = cli('studio', 'sample.json')['results']
    vertices = [[result['vertices'][0] for result in results[group]] for group in groups]
    write(folder/'glb-poses.json', dict(witness=witness, base=vertices[0], lod=vertices[1], packed=vertices[2:]))
    require(vertices[:2] == vertices[2:], f'{witness}: packed and standalone poses differ')


def review(case, folder, cli, base, mapping, boxes):
    # Frame the scene from verified default-pose world extrema. Use the same
    # projection and ordered part IDs for each level of the delivered GLB.
    size = 192
    lo = [min(box['min_m'][i] for box in boxes) for i in range(3)]
    hi = [max(box['max_m'][i] for box in boxes) for i in range(3)]
    diameter = hypot(*(b-a for a, b in zip(lo, hi)))
    scale = F(round(F(size*8, 10000)*10**8/diameter), 10**8)
    camera = dict(calibrated=True, target_mm=[500*(a+b) for a, b in zip(lo, hi)],
                  principal_px=[size//2]*2, yaw_deg=-35, pitch_deg=28, roll_deg=0,
                  lens=dict(kind='ortho', px_per_mm=scale))
    specs = []
    nodes = list(meshes(base.doc))
    for scene, ids in enumerate((nodes, [mapping[n] for n in nodes])):
        spec = dict(keys=[dict(node=i, primitive=0) for i in ids], camera=camera, size=[size, size],
                    adapter='hardware', sheet=f'mandrel-scene-{scene}.png')
        if case != 'D':
            spec['pose'] = dict(animation=0, time_s=1)
        specs.append(spec)
    write(folder/'review.json', [dict(op='open', path='asset.glb'), *(dict(op='review', spec=s) for s in specs)])
    frames = cli('studio', 'review.json')['results'][1:]
    write(folder/'readback.json', frames)
    evidence = [check_readback(folder, spec, result) for spec, result in zip(specs, frames, strict=True)]
    require(frames[0]['adapter'] == frames[1]['adapter'], 'diagnostic adapter changed')
    return dict(status='verified', scope='Mandrel Studio D3D11 geometry diagnostics on asset.glb',
                adapter=frames[0]['adapter'], scenes=evidence)


def roundtrip(folder, cli, stem, original):
    mgb, output = f'{stem}-reopened.mgb', f'{stem}-roundtrip.glb'
    cli('convert', f'{stem}.glb', '-o', mgb, '--verify-after-write')
    cli('convert', mgb, '-o', output, '--strict', '--verify-after-write')
    require(sha256((folder/output).read_bytes()).hexdigest() == original.sha, f'{stem}: GLB roundtrip differs')
    return 'byte_identical'


def khronos(folder, cli, files):
    hashes = cli(str(HERE/'khronos.cjs'), *files, program='node')
    require(hashes == {name: glb.sha for name, glb in files.items()}, 'Khronos read different bytes')
    checks = {}
    for name in files:
        result = load(folder/(name+'.khronos.json'))
        issues = result['issues']
        require(issues['numErrors'] == issues['numWarnings'] == 0, f'{name}: Khronos diagnostics')
        checks[name] = dict(version=result['validatorVersion'], errors=issues['numErrors'],
                            warnings=issues['numWarnings'], infos=issues['numInfos'])
    return checks


def delivery(case, folder, cli, master, socket, hardware, config):
    # Keep a no-preset base as the independent precision, collision and LOD reference.
    original = cli('convert', 'input.mgb', '-o', 'base.glb', '--verify-after-write')
    base = Glb(folder/'base.glb')
    metrics = check_budget(master, cli('inspect-runtime-budget', 'base.glb'))
    meta = runtime_metadata(case, socket, metrics)
    write(folder/'metadata.json', meta)
    args = ('convert', 'input.mgb', '-o', 'asset.glb', '--preset', 'strataweave', '--metadata', 'metadata.json')
    dry = cli(*args, '--dry-run')
    require(dry['status'] == 'planned' and not list(folder.glob('asset.*')), 'dry run published files')
    exported = cli(*args, '--verify-after-write')
    require(exported['status'] == 'written' and exported['verification'] == 'verified', 'export not verified')
    require(exported['files'] == dry['files'], 'different bytes or paths from preflight')
    require({p.name for p in folder.glob('asset.*')} ==
            {'asset.glb', 'asset.swasset.json', 'asset.mandrel.report.json'}, 'unexpected delivery files')
    losses = {'binary32'}
    if any(level['attributes']['removed_vertex_rows'] > 0 for level in exported['lods']):
        losses.add('topology')
    require(set(exported['loss_ids']) == losses and exported['loss_ids'] == dry['loss_ids'] and
            not exported['attributes']['lost_or_reconstructed'], 'unexpected exchange loss')
    packed = Glb(folder/'asset.glb')
    report, sidecar = load(folder/'asset.mandrel.report.json'), load(folder/'asset.swasset.json')
    require(report['precision'] == exported['precision'] == original['precision'], 'precision reports differ')
    precision = check_precision(master, base, report['precision'])
    require(sidecar['schema_version'] == 'strataweave.asset.v1' and sidecar['source'] == 'asset.glb' and
            not {'instances', 'protocol_status', 'collision_options', 'node_bindings'} & sidecar.keys() and
            sidecar['units'] == dict(length='m', time='s') and
            sidecar['coordinate_system'] == dict(handedness='right', up='Y', quaternion='XYZW'), 'formal v1 envelope')
    require(report['source'] == stamp(folder/'asset.glb') and
            report['sidecar'] == stamp(folder/'asset.swasset.json'), 'wrong file identity')
    require(all(sidecar[k] == meta[k] for k in ('asset_id', 'asset_type', 'scene', 'sockets', 'budgets')),
            'asset metadata mismatch')
    required, optional = sidecar['required_features'], sidecar['optional_features']
    require(set(meta['required_features']) <= set(required) and set(meta['optional_features']) <= set(optional) and
            len(set(required+optional)) == len(required)+len(optional) and 'gltf.2.0' not in required+optional,
            'undeclared, duplicated or nonstandard features')
    expected = {i: master.doc['nodes'][i]['extras']['part_id'] for i in meshes(master.doc)}
    bindings = report['node_bindings']
    require(len(bindings) == len(expected) and {e['node']: e['id'] for e in bindings} == expected,
            'base node identity mismatch')
    target = cli('validate-target', 'asset.glb', '--target', 'strataweave', '--strict', *config)
    write(folder/'target.json', target)
    require(target['passed'] and target['sidecar'] == 'validated' and target['file_identity'] == 'verified' and
            not target['unsupported_features'] and target['capability_compatible'] == 'verified',
            'strict capability or identity check failed')
    states = ('schema_valid', 'engine_import_verified', 'runtime_verified', 'gpu_render_verified')
    compatibility = report['compatibility']
    require(all(compatibility[k] == 'not_verified' for k in states), 'export claimed external verification')
    # Only explicit --sw-asset imports both inputs. A manifest or the exporter's
    # environment can supply capabilities but never credit import or rendering.
    expected = dict(compatibility)
    if '--sw-asset' in config:
        for key in ('engine_glb', 'engine_sidecar'):
            result = target[key]
            require(result['command'] == 'validate' and result['ok'] and result['valid'], f'{key} import failed')
        expected['engine_import_verified'] = 'verified'
    require(compatibility == exported['compatibility'] and all(target[k] == v for k, v in expected.items()),
            'target report differs on reread')
    budget = cli('inspect-runtime-budget', 'asset.glb')
    require(budget == target['runtime_budget'], 'target and standalone budgets disagree')
    packed_metrics = check_budget(packed, budget)
    emitted = cli('generate-collision', 'base.glb', '-o', 'collision.json')
    collision = load(folder/'collision.json')
    measured = report['collision']
    require(measured['options'] == meta['collision'] and
            collision['colliders'] == emitted['colliders'] == measured['world_colliders'] and
            collision['max_error_m'] == measured['max_error_m'], 'world collider report mismatch')
    boxes = check_boxes(base, collision, metrics, sidecar['colliders'])
    reduced = cli('generate-lod', 'base.glb', '-o', 'lod.glb')
    level, = reduced['lods']
    lod = Glb(folder/'lod.glb')
    summary = check_lod(base, lod, level, metrics['unique_triangles'])
    if case == 'B':
        require(summary['geometric_error_m'] < 2, 'vehicle LOD regressed to metre-scale cross-body collapse')
    published, = report['lods']
    require(sidecar['lods'] == [dict(distance=10, scene=1)] and 'path' not in published and
            published['distance'] == 10 and published['scene'] == 1 and
            all(published[k] == v for k, v in summary.items()), 'packed LOD report differs from standalone')
    mapping = check_packed(base, lod, packed)
    runtime = check_runtime(packed, [base, lod], target['strataweave_budget'], sidecar['budgets'])
    packed_poses(case, folder, cli, base, mapping)
    trips = {stem: roundtrip(folder, cli, stem, glb) for stem, glb in [('base', base), ('asset', packed)]}
    checks = khronos(folder, cli, {'base.glb': base, 'lod.glb': lod, 'asset.glb': packed})
    gpu = (review(case, folder, cli, base, mapping, collision['colliders']) if hardware else
           dict(status='not_verified', reason='--hardware not requested'))
    return dict(mgb_sha256=master.sha, base_sha256=base.sha, glb_sha256=packed.sha, lod_sha256=lod.sha,
                sidecar_sha256=report['sidecar']['sha256'], precision=precision, budget=metrics,
                packed_budget=packed_metrics, strataweave_budget=runtime, collision=boxes,
                lod=dict(summary, distance=10, scene=1), khronos=checks, roundtrip=trips, hardware=gpu,
                schema=sidecar['schema_version'], protocol_status=report['protocol_status'], producer=report['producer'],
                profile=target['profile'], unsupported_features=target['unsupported_features'],
                **{k: target[k] for k in ('capability_compatible', *states)})


def run(case, folder, exe, hardware, config):
    folder.mkdir()
    env = os.environ.copy()
    if config:
        env.pop('MANDREL_STRATAWEAVE_CAPABILITIES', None)
        env.pop('MANDREL_SW_ASSET', None)
        key = 'MANDREL_SW_ASSET' if config[0] == '--sw-asset' else 'MANDREL_STRATAWEAVE_CAPABILITIES'
        env[key] = config[1]

    def cli(*args, program=exe):
        result = subprocess.run([program, *args], cwd=folder, env=env, capture_output=True)
        with (folder/'commands.jsonl').open('a', encoding='utf-8') as log:
            log.write(json.dumps(dict(program=str(program), args=args, status=result.returncode,
                                      stdout=result.stdout.decode(), stderr=result.stderr.decode()))+'\n')
        if result.returncode:
            raise RuntimeError(f'{args}: {result.stderr.decode()} {result.stdout.decode()}')
        return json.loads(result.stdout)

    write(folder/'project.json', project_numbers(PROJECTS[case]()))
    stock = 'stock.mgb' if case == 'D' else 'source.mgb'
    cli('export', 'project.json', '-o', stock, '--without-maps')
    if case == 'D':
        interior_maps(folder, cli)
    master, socket, change = edit(case, folder, cli)
    return dict(name=PROJECTS[case].__name__, edit=change,
                **delivery(case, folder, cli, master, socket, hardware, config))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=Path, default=Path('target/release/mandrel.exe'))
    parser.add_argument('--hardware', action='store_true', help='require Mandrel D3D11 readback of both scenes')
    manifest = parser.add_mutually_exclusive_group()
    manifest.add_argument('--capabilities', type=Path, help='StrataWeave capabilities JSON')
    manifest.add_argument('--sw-asset', type=Path, help='real sw-asset executable for live capabilities')
    parser.add_argument('--out', type=Path, required=True, help='new output directory')
    parser.add_argument('--cases', nargs='+', choices=tuple(PROJECTS), default=tuple(PROJECTS))
    args = parser.parse_args()
    if len(set(args.cases)) != len(args.cases):
        parser.error('specify each fixture only once')
    exe = args.exe.resolve(strict=True)
    args.out.mkdir(parents=True)
    config = ()
    if args.capabilities:
        config = ('--capabilities', str(args.capabilities.resolve(strict=True)))
    elif args.sw_asset:
        config = ('--sw-asset', str(args.sw_asset.resolve(strict=True)))
    results = dict(mandrel_sha256=sha256(exe.read_bytes()).hexdigest(), passed={}, failed={})
    for case in args.cases:
        print(f'{case}: {PROJECTS[case].__name__}', flush=True)
        try:
            results['passed'][case] = run(case, args.out/case, exe, args.hardware, config)
        except (OSError, RuntimeError, ValueError, KeyError, TypeError, IndexError, StopIteration,
                ArithmeticError, StructError, zlib.error) as exc:
            # Independent cases continue; any failure remains a failing process exit.
            results['failed'][case] = f'{type(exc).__name__}: {exc}'
            traceback.print_exc()
        write(args.out/'results.json', results)
    print(json.dumps(dict(passed=list(results['passed']), failed=list(results['failed']))))
    if results['failed']:
        raise SystemExit(1)


if __name__ == '__main__':
    main()
