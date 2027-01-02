"""Run a private StrataWeave acceptance session; output directories must be new.

Build sw-probe with this directory's CMake project (C++23, SDK Importers),
install Python jsonschema and the game acceptance Khronos validator. Example:

  python -B acceptance/interop/validate_strataweave.py --mandrel target/release/mandrel.exe \
    --sw-asset target/interop-probe/sw-asset.exe --engine-root ../StrataWeave-Engine \
    --schema ../StrataWeave-Engine/schemas/strataweave.asset.v1.schema.json \
    --capabilities ../StrataWeave-Engine/strataweave.capabilities.json \
    --out target/interop --cases A B C D E --hardware

Use --reuse DIR to audit an existing acceptance/game run without writing to it.
Keep the logs, manifests, SDK, build tree and raw engine outputs private.
"""
import argparse
from hashlib import sha256
from importlib.metadata import version
import json
import math
from pathlib import Path
import re
import shutil
from struct import pack, unpack
import subprocess
import sys
import traceback

from jsonschema import Draft202012Validator, SchemaError, ValidationError

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
GAME = HERE.parent/'game'
sys.path[:0] = [str(HERE.parent), str(GAME)]
from assets import PROJECTS
from mgb_oracle import require
from oracle import Comparison, Scene, TIMES, TOLERANCES, bounds
from rgba import read_png


GLB = 'asset.glb'
SIDE = 'asset.swasset.json'
PRODUCTION = 'asset.mandrel.report.json'
ENGINE = 'asset.strataweave.report.json'
STATES = ('schema_valid', 'capability_compatible', 'engine_import_verified', 'runtime_verified',
          'cpu_preview_verified', 'gpu_render_verified')


def digest(path):
    h = sha256()
    with path.open('rb') as f:
        for chunk in iter(lambda: f.read(1 << 20), b''):
            h.update(chunk)
    return h.hexdigest()


def inventory(folder):
    return {path.relative_to(folder).as_posix(): digest(path) for path in sorted(folder.rglob('*')) if path.is_file()}


def load(path):
    return json.loads(path.read_bytes())


def write(path, data):
    path.write_text(json.dumps(data, indent=2, allow_nan=False), encoding='utf-8')


class Commands:
    """Capture unmodified output, including failures, before interpreting it."""
    def __init__(self, folder):
        self.folder = folder
        (folder/'logs').mkdir()

    def run(self, key, *args, expected=(0,), cwd=None):
        cwd = cwd or self.folder
        argv = list(map(str, args))
        proc = subprocess.run(argv, cwd=cwd, capture_output=True)
        stdout, stderr = f'logs/{key}.stdout', f'logs/{key}.stderr'
        (self.folder/stdout).write_bytes(proc.stdout)
        (self.folder/stderr).write_bytes(proc.stderr)
        with (self.folder/'commands.jsonl').open('a', encoding='utf-8') as log:
            log.write(json.dumps(dict(cwd=str(cwd), argv=argv, status=proc.returncode,
                                      stdout=stdout, stderr=stderr))+'\n')
        require(proc.returncode in expected,
                f'{key}: exit {proc.returncode}; see {self.folder/stdout} and {self.folder/stderr}')
        return proc.stdout

    def engine(self, key, tool, command, source, *options, reject=False):
        raw = self.run(key, tool, command, source, *options, expected=(int(reject),))
        value = json.loads(raw)
        require(value['command'] == command and value['input'] == source and value['ok'] is not reject and
                value['report_version'] == 'strataweave.report.v1', f'{key}: wrong result envelope')
        if command == 'validate':
            require(value['valid'] is not reject, f'{key}: validation state')
        return value


def revision(commands, label, repo):
    sha = commands.run(label+'-head', 'git', '-C', repo, 'rev-parse', 'HEAD').decode().strip()
    status = commands.run(label+'-status', 'git', '--no-optional-locks', '-C', repo,
                          'status', '--porcelain', '--untracked-files=normal')
    return dict(sha=sha, dirty=bool(status))


def provenance(args, commands, results):
    mandrel = revision(commands, 'mandrel', ROOT)
    mandrel.update(version=commands.run('version', args.mandrel, '--version').decode().strip(),
                   sha256=digest(args.mandrel))
    results['mandrel'] = mandrel
    if args.engine_sha:
        require(re.fullmatch('[0-9a-f]{40}', args.engine_sha), '--engine-sha needs the full commit SHA')
        engine = dict(sha=args.engine_sha, origin='explicit')
    else:
        engine = revision(commands, 'engine', args.engine_root or args.schema.parent.parent)
    results['strataweave'] = engine
    engine.update(sha256=digest(args.sw_asset), probe_sha256=digest(args.probe),
                  capabilities_sha256=digest(args.capabilities), schema_sha256=digest(args.schema))
    raw = commands.run('capabilities', args.sw_asset, 'capabilities', '--json')
    live = json.loads(raw)
    identity = json.loads(commands.run('sdk', args.probe, '--identity'))
    engine.update(version=live['engine_version'], live_capabilities_sha256=sha256(raw).hexdigest(),
                  sdk_revision=identity['revision'], sdk_version=identity['version'])
    require(identity['version'] == live['engine_version'] and identity['capabilities'] == live,
            'sw-asset and SDK versions or capabilities differ')
    require(identity['revision'] == engine['sha'], 'SDK revision differs from the specified engine checkout/SHA')
    manifest = load(args.capabilities)
    # The static file deliberately leaves JPEG to the build. No other change
    # in a static capability (including retained-only extensions) is accepted.
    jpeg = manifest['textures']['JPEG']
    if jpeg['import'] == 'build_optional':
        configured = live['textures']['JPEG']['import']
        require(configured in ('supported', 'unsupported'), 'unresolved JPEG support')
        jpeg['import'] = configured
    require(live == manifest and live['schema_version'] == 'strataweave.asset.v1',
            'capabilities manifest differs from the tested sw-asset')
    schema = load(args.schema)
    require(schema['$schema'] == 'https://json-schema.org/draft/2020-12/schema' and
            schema['properties']['schema_version']['const'] == live['schema_version'] and
            schema['$id'].endswith('/'+live['schema']), 'not the matching official sidecar schema')
    Draft202012Validator.check_schema(schema)
    return Draft202012Validator(schema)


def game_run(args, commands, results):
    folder = args.reuse or args.out/'game'
    if not args.reuse:
        commands.run('game', sys.executable, '-B', GAME/'validate.py', '--exe', args.mandrel,
                     '--out', folder, '--capabilities', args.capabilities, '--cases', *args.cases,
                     *(['--hardware'] if args.hardware else []), cwd=ROOT, expected=(0, 1))
    report = load(folder/'results.json')
    # A failed producer case must not suppress diagnostics for independent
    # cases. Unexpected exits are fatal even when a partial file exists.
    if not args.reuse:
        record = json.loads((args.out/'commands.jsonl').read_text(encoding='utf-8').splitlines()[-1])
        require(record['status'] == int(bool(report['failed'])), 'game status disagrees with case report')
        require(set(report['passed']) | set(report['failed']) == set(args.cases), 'missing producer result')
    require(report['mandrel_sha256'] == results['mandrel']['sha256'], 'producer executable SHA-256 mismatch')
    results['game'] = dict(directory=str(folder), reused=bool(args.reuse), results_sha256=digest(folder/'results.json'))
    return folder, report


def check_delivery(args, commands, summary, src, result, schema):
    folder = commands.folder
    hashes = inventory(src)
    summary.update(name=result['name'], mandrel_hardware=result['hardware'], production_sha256=hashes)
    if args.hardware:
        require(result['hardware']['status'] == 'verified', 'no physical Mandrel GPU evidence')
    for path, field in [(GLB, 'glb'), (SIDE, 'sidecar'), ('input.mgb', 'mgb'), ('base.glb', 'base'), ('lod.glb', 'lod')]:
        require(hashes[path] == result[field+'_sha256'], f'{path} differs from game acceptance')
    with (src/'commands.jsonl').open(encoding='utf-8') as log:
        commands_run = [json.loads(line)['status'] for line in log]
    require(commands_run and not any(commands_run), 'missing or failed game commands')
    khronos = load(src/(GLB+'.khronos.json'))
    issues = khronos['issues']
    require(issues['numErrors'] == issues['numWarnings'] == 0, 'Khronos errors or warnings')
    summary['khronos'] = dict(version=khronos['validatorVersion'], errors=issues['numErrors'],
                              warnings=issues['numWarnings'], infos=issues['numInfos'])
    # Never run the engine in the producer directory, including when reusing a run.
    for name in (GLB, SIDE, PRODUCTION):
        shutil.copyfile(src/name, folder/name)
    sidecar = load(folder/SIDE)
    schema.validate(sidecar)
    require(sidecar['source'] == GLB and sidecar['asset_id'] == load(src/'metadata.json')['asset_id'],
            'sidecar identity does not match producer')
    require('instances' not in sidecar and sidecar['lods'] == [dict(distance=10, scene=1)],
            'expected one identity placement and the explicit 10 m switch')
    summary['schema_valid'] = 'verified'
    for mode, option, source, imported in [('static', '--capabilities', args.capabilities, 'not_verified'),
                                            ('live', '--sw-asset', args.sw_asset, 'verified')]:
        state = json.loads(commands.run('target-'+mode, args.mandrel, 'validate-target', GLB,
                                        '--target', 'strataweave', '--strict', option, source))
        expected = dict(passed=True, sidecar='validated', file_identity='verified', capability_compatible='verified',
                        schema_valid='not_verified', engine_import_verified=imported,
                        runtime_verified='not_verified', gpu_render_verified='not_verified')
        for key, value in expected.items():
            require(state[key] == value, f'{mode} validate-target {key}: expected {value}, got {state[key]}')
    summary['capability_compatible'] = 'verified'
    return sidecar, load(folder/PRODUCTION)


def check_inspection(value, sidecar, scene, level, comparison, label):
    require(value['scene'] == level['scene'], f'{label}: wrong LOD')
    require(Path(value['source']).samefile(scene.path), f'{label}: wrong GLB source')
    draws = level['draws']
    lo, hi = bounds(v for d in draws for v in (d['minimum'], d['maximum']))
    comparison.check(dict(minimum=lo, maximum=hi), value['bounds'], label+'.bounds')
    comparison.check(scene.counts(draws, sidecar), value['counts'], label+'.counts')
    if sidecar:
        for name in ('asset_id', 'asset_type'):
            require(value[name] == sidecar[name], f'{label}: wrong {name}')
        require(any(Path(f).samefile(scene.path.with_name(SIDE)) for f in value['dependencies']),
                f'{label}: sidecar not a dependency')
    else:
        require(not value['dependencies'], 'standalone GLB must not consume the sidecar')


def check_attachments(inspected, rest, scene, report, comparison):
    for kind in ('sockets', 'colliders'):
        expected = []
        for item, production in zip(scene.sidecar[kind], rest[kind], strict=True):
            attachment = dict(name=item['name'], node=item['node'], prefab_matrix=production['world'][0])
            if kind == 'colliders':
                attachment.update(type='box', half_extents=item['half_extents'])
            expected.append(attachment)
        comparison.check(expected, inspected[kind], f'inspect.{kind}')
    # The world-space measurements in Mandrel's report predate conversion
    # to node-local shapes. Recover the engine box in world space, including
    # rotation/negative axes, and compare BOTH extrema, not just the pivot.
    for i, (source, box) in enumerate(zip(report['collision']['world_colliders'], inspected['colliders'], strict=True)):
        m = box['prefab_matrix']
        radius = [sum(abs(m[r+4*c])*size for c, size in enumerate(box['half_extents'])) for r in range(3)]
        measured = dict(minimum=[m[12+j]-radius[j] for j in range(3)], maximum=[m[12+j]+radius[j] for j in range(3)])
        comparison.check(dict(minimum=source['min_m'], maximum=source['max_m']), measured, f'box[{i}]')


def check_budget(report, values, comparison):
    budget = report['compatibility']['strataweave_budget']
    require(budget['passed'] and not budget['violations'], 'production runtime budget rejected')
    base = values[0]['counts']
    levels = []
    for info in values:
        require(info['payload'] == values[0]['payload'], 'decoded resource payload changed across LODs')
        counts = info['counts']
        levels.append(dict(scene=info['scene'], instances=counts['instances'], drawn_triangles=counts['drawn_triangles']))
    comparison.check(budget['scenes'], levels, 'budget.scenes')
    metrics = dict(max_nodes=base['nodes'], max_vertices=base['vertices'], max_triangles=base['triangles'],
                   max_instances=max(l['instances'] for l in levels),
                   max_drawn_triangles=max(l['drawn_triangles'] for l in levels),
                   max_geometry_bytes=values[0]['payload']['geometry_bytes'],
                   max_texture_bytes=values[0]['payload']['texture_bytes'])
    comparison.check(budget['metrics'], metrics, 'budget.metrics')
    for field in ('meshes', 'primitives', 'morph_targets', 'textures', 'roots'):
        comparison.check(budget[field], base['prefab_roots' if field == 'roots' else field], 'budget.'+field)
    return dict(metrics=metrics, scenes=levels)


def distances(sidecar):
    # sw-asset parses distances as binary32. Test both adjacent representable
    # distances, so an exclusive threshold cannot pass through decimal rounding.
    tests = {0, 20}
    for lod in sidecar['lods']:
        bits, = unpack('<I', pack('<f', lod['distance']))
        tests.update(unpack('<f', pack('<I', bits+i))[0] for i in (-1, 0, 1))
    return sorted(tests)


def inspect(args, commands, summary, scene, rest, report, comparison):
    folder = commands.folder
    standalone = commands.engine('validate-glb', args.sw_asset, 'validate', GLB)
    check_inspection(standalone, {}, scene, rest['levels'][0], comparison, 'GLB')
    validated = commands.engine('validate-sidecar', args.sw_asset, 'validate', SIDE, '--report', ENGINE)
    require(load(folder/ENGINE) == validated, 'StrataWeave report differs from stdout')
    check_inspection(validated, scene.sidecar, scene, rest['levels'][0], comparison, 'sidecar')
    require(standalone['payload'] == validated['payload'], 'GLB and sidecar resource bytes differ')
    summary['engine_import_verified'] = 'verified'
    selected = {}
    switches = []
    for i, distance in enumerate(distances(scene.sidecar)):
        level = next(l for l in reversed(rest['levels']) if l['distance'] <= distance)
        options = ('--distance', str(distance)) if distance else ()
        value = commands.engine(f'inspect-{i}', args.sw_asset, 'inspect', SIDE, *options)
        require(value['distance'] == distance and value['lods'] == scene.sidecar['lods'], 'LOD threshold mismatch')
        check_inspection(value, scene.sidecar, scene, level, comparison, f'inspect[{distance}]')
        check_attachments(value, rest, scene, report, comparison)
        require(value['payload'] == validated['payload'], 'inspect vs validate payload')
        selected.setdefault(value['scene'], value)
        switches.append(dict(distance=distance, scene=value['scene'], instances=value['counts']['instances'],
                             drawn_triangles=value['counts']['drawn_triangles'], bounds=value['bounds']))
    summary.update(lod_switches=switches, counts=validated['counts'], payload=validated['payload'],
                   compatibility=validated['compatibility'], budget=check_budget(report, list(selected.values()), comparison))


def preview(args, commands, rest):
    size = 256
    lit, covered = set(), set()
    stats = {}
    for key, channel, distance in [('preview', 'frame', 0), ('object-id', 'object_id', 0), ('lod-id', 'object_id', 20)]:
        file = key+'.png'
        info = commands.engine(key, args.sw_asset, 'render', SIDE, '--output', file, '--pass', channel,
                               '--width', str(size), '--height', str(size), '--distance', str(distance))
        level = next(l for l in reversed(rest['levels']) if l['distance'] <= distance)
        require(info['scene'] == level['scene'] and info['instances'] == len(level['draws']) and
                info['pass'] == channel and info['output'] == file and info['width'] == info['height'] == size,
                f'{key}: wrong preview settings')
        shape, pixels = read_png((commands.folder/file).read_bytes())
        require(shape == (size, size, 8, 2), f'{key}: expected RGB8, got {shape}')
        rgb = [r + (g<<8) + (b<<16) for r, g, b in zip(*[iter(pixels)]*3, strict=True)]
        nonzero = {i for i, pixel in enumerate(rgb) if pixel}
        colors = set(rgb) - {0}
        require(0 < len(nonzero) < size*size and len(colors) > 1, f'{key}: blank or uniform preview')
        stats[key] = dict(pixels=len(nonzero), distinct_nonzero=len(colors), scene=info['scene'])
        if channel == 'object_id':
            ids = {d['node']+1 for d in level['draws']}
            require(colors <= ids, f'{key}: IDs outside selected LOD: {colors-ids}')
            if not distance:
                covered = nonzero
        else:
            lit = nonzero
    require(lit <= covered, 'colored pixel outside engine object-ID coverage')
    return stats


def studio_witnesses(src, measured, comparison):
    """Compare Mandrel Studio vertex zero directly with SDK worldVertex, not just the GLB oracle."""
    mgb = load(src/'mgb-poses.json')
    glb = load(src/'glb-poses.json')
    jobs = load(src/'sample.json')
    packed = jobs[jobs.index(dict(op='open', path=GLB))+1:]
    samples = {(s['clip'], s['seconds']): s for s in measured['samples']}
    checks = []

    def compare(file, query, vertex, level):
        pose = query.get('pose', {})
        clip, time = pose.get('animation'), pose.get('time_s')
        node = query['key']['node']
        draws = samples[clip, time]['levels'][level]['draws']
        draw, = (d for d in draws if d['node'] == node)
        engine_m = draw['world_vertices'][query['key']['primitive']][0]
        producer_m = [x / 1000 for x in vertex['world_mm']]
        comparison.check(producer_m, engine_m, f'{file}.node[{node}].t[{time}]', 'studio_m')
        checks.append(dict(source=file, level=level, node=node, time_s=time,
                           mandrel_world_mm=vertex['world_mm'], strataweave_world_m=engine_m))

    for query, result in zip(mgb['queries'], mgb['reopened'], strict=True):
        compare('input.mgb', query, result['vertices'][0], 0)
    rows = [(level, vertex) for level, values in enumerate(glb['packed']) for vertex in values]
    for query, (level, vertex) in zip(packed, rows, strict=True):
        compare(GLB, query, vertex, level)
    return dict(name=glb['witness'], measurements=checks)


def run_case(args, folder, src, result, summary, schema):
    commands = Commands(folder)
    sidecar, report = check_delivery(args, commands, summary, src, result, schema)
    scene = Scene(folder/GLB, sidecar)
    expected = scene.reference()
    write(folder/'production-samples.json', expected)
    comparison = Comparison()
    rest = expected['samples'][0]
    inspect(args, commands, summary, scene, rest, report, comparison)
    measured = json.loads(commands.run('sdk-samples', args.probe, SIDE))
    comparison.check(expected, measured, 'runtime')
    summary['studio_witness'] = studio_witnesses(src, measured, comparison)
    summary.update(runtime_verified='verified', errors=comparison.errors, samples=len(measured['samples']),
                   animation_times_s=list(TIMES) if measured['clips'] else [], clips=len(measured['clips']))
    benchmark = commands.engine('benchmark', args.sw_asset, 'benchmark', SIDE, '--iterations', '5')
    require(benchmark['iterations'] == 5 and benchmark['instances'] == len(rest['levels'][0]['draws']) and
            all(math.isfinite(benchmark[k]) and benchmark[k] > 0 for k in ('mean_load_ms', 'mean_instantiate_ms')),
            'benchmark did not time loading and instantiation')
    summary['benchmark'] = benchmark
    summary['preview'] = preview(args, commands, rest)
    summary['cpu_preview_verified'] = 'verified'
    for name in (GLB, SIDE, PRODUCTION):
        require(digest(folder/name) == summary['production_sha256'][name], f'{name} changed during validation')
    summary['sha256'] = inventory(folder)


def negatives(args, src, schema, results):
    folder = args.out/'negative'
    folder.mkdir()
    commands = Commands(folder)
    shutil.copyfile(src/GLB, folder/GLB)
    sidecar = load(src/SIDE)
    base = {key: sidecar[key] for key in schema.schema['required']}
    schema.validate(base)
    nodes = results['cases'][src.name]['counts']['nodes']
    scenes = results['cases'][src.name]['counts']['scenes']
    # Construct fresh, isolated test inputs. No mutation of a delivery and no
    # stale producer report able to mask which semantic check rejected a case.
    tests = [
        ('missing_source', dict(source='missing.glb'), True, None),
        ('node', dict(sockets=[dict(name='probe', node=nodes)]), True, 'node index out of range'),
        ('units', dict(units=dict(length='mm', time='s')), False, 'unsupported length'),
        ('coordinates', dict(coordinate_system=dict(handedness='left', up='Y', quaternion='XYZW')),
         False, 'unsupported handedness'),
        ('feature', dict(required_features=['unsupported.mandrel.test']), True,
         'unsupported required feature: unsupported.mandrel.test'),
        ('lod', dict(lods=[dict(distance=10, scene=scenes)]), True, 'LOD scene index out of range'),
        ('socket', dict(sockets=[dict(name='pin'), dict(name='pin')]), True, 'duplicate attachment: pin'),
        ('budget', dict(budgets=dict(max_nodes=0)), True, f'max_nodes exceeded: {nodes} > 0'),
        ('collider', dict(colliders=[dict(name='body', type='box', half_extents=[1, 0, 2])]),
         False, 'box half_extents must be positive'),
        ('field', dict(collision_options={}), False, 'unexpected or null field: collision_options'),
        ('draft', dict(protocol_status='draft', source=dict(uri=GLB, bytes=(src/GLB).stat().st_size,
                                                            fnv1a64=load(src/PRODUCTION)['source']['fnv1a64']),
                       required_features=['gltf.2.0'], instances=[dict(id='part', node=0)]),
         False, 'unexpected or null field: protocol_status'),
    ]
    for name, changes, schema_ok, message in tests:
        file = name+'.swasset.json'
        invalid = dict(base, **changes)
        write(folder/file, invalid)
        errors = [e.message for e in schema.iter_errors(invalid)]
        require((not errors) == schema_ok, f'{name}: unexpected schema outcome: {errors}')
        failure = commands.engine(name, args.sw_asset, 'validate', file, reject=True)
        issue = failure['error']
        require(issue['code'] == 'asset_error', f'{name}: wrong error code {issue}')
        prefix = file+': '
        if message is None:
            # The filesystem's canonical() reason is localized by the OS.
            # Pin the operation and missing filename, not an English message.
            require(re.fullmatch(re.escape(prefix)+r"""(?:filesystem error: )?canonical[^\r\n]+[\\/]missing\.glb["'\]]*""",
                                 issue['message']), f'{name}: wrong missing-file diagnostic: {issue}')
        else:
            require(issue['message'] == prefix+message, f'{name}: expected {prefix+message!r}, got {issue}')
        results['negative'][name] = dict(exit=1, diagnostic=issue, schema_valid=schema_ok, schema_errors=errors)
    results['negative_sha256'] = inventory(folder)


def execute(args, results):
    commands = Commands(args.out)
    schema = provenance(args, commands, results)
    game, report = game_run(args, commands, results)
    passed = []
    for case in args.cases:
        print(f'{case}: {PROJECTS[case].__name__}', flush=True)
        folder = args.out/case
        folder.mkdir()
        summary = dict.fromkeys(STATES, 'not_verified')
        results['cases'][case] = summary
        try:
            require(case in report['passed'], f'game {case}: {report["failed"].get(case, "not produced")}')
            run_case(args, folder, game/case, report['passed'][case], summary, schema)
            passed.append(case)
        except (OSError, ValueError, KeyError, IndexError, AssertionError, ValidationError) as exc:
            results['failed'][case] = f'{type(exc).__name__}: {exc}'
            traceback.print_exc()
        write(args.out/'results.json', results)
    if passed:
        negatives(args, args.out/passed[0], schema, results)
    require(len(passed) == len(args.cases) and len(results['negative']) == 11, 'incomplete interop acceptance')
    results['passed'] = passed


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for key in ('mandrel', 'sw-asset', 'capabilities', 'schema'):
        parser.add_argument('--'+key, type=Path, required=True)
    parser.add_argument('--probe', type=Path, default=ROOT/'target/interop-probe/sw-probe.exe')
    origin = parser.add_mutually_exclusive_group()
    origin.add_argument('--engine-root', type=Path, help='Git checkout (default: parent of schemas/)')
    origin.add_argument('--engine-sha', help='full SDK commit for an installation without a Git checkout')
    parser.add_argument('--out', required=True, type=Path, help='new private output directory')
    parser.add_argument('--reuse', type=Path, help='existing game acceptance output (read only)')
    parser.add_argument('--hardware', action='store_true', help='require Mandrel physical GPU acceptance')
    parser.add_argument('--cases', nargs='+', choices=tuple(PROJECTS), default=tuple(PROJECTS))
    args = parser.parse_args()
    if len(set(args.cases)) != len(args.cases):
        parser.error('specify each case only once')
    for key, value in vars(args).items():
        if isinstance(value, Path):
            setattr(args, key, value.resolve(strict=key != 'out'))
    if args.reuse and args.out.is_relative_to(args.reuse):
        parser.error('--out must be outside the read-only --reuse tree')
    if not __debug__:
        parser.error('do not disable PNG decoder assertions (-O)')
    args.out.mkdir(parents=True)
    results = dict(argv=sys.argv, python=sys.version, jsonschema=version('jsonschema'), tolerances=TOLERANCES,
                   engine_gpu='not_verified: sw-asset renders on the CPU', cases={}, negative={}, passed=[], failed={})
    try:
        execute(args, results)
    except (OSError, ValueError, KeyError, IndexError, AssertionError, ValidationError, SchemaError) as exc:
        results['failed']['session'] = f'{type(exc).__name__}: {exc}'
        raise
    finally:
        write(args.out/'results.json', results)
    print(json.dumps(dict(passed=results['passed'], negatives=len(results['negative']),
                          gpu_render_verified='not_verified')))


if __name__ == '__main__':
    main()
