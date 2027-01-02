"""Paired Windows MCP benchmarks: isolated texture transfers, full-scale assets or historical edits."""
import argparse
from contextlib import contextmanager, nullcontext
import csv
from fractions import Fraction
import hashlib
import json
from math import isqrt
import os
from pathlib import Path
import platform
import random
import shutil
from struct import pack, unpack
import subprocess as sp
import sys
from time import perf_counter_ns

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from acceptance import exact_json
from acceptance.performance import peak, project, stats
from acceptance.universal import perf_scale
from acceptance.universal.perf_gpu import process_gpu_memory, texture_profile


HISTORICAL = ('0.6.1', '0.6.2')
SCALE = ('0.6.2', '0.7.0')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def compare_bytes(stream, path, size):
    require(path.stat().st_size == size, f'{path.name}: byte count mismatch')
    with path.open('rb') as expected:
        for chunk in iter(lambda: expected.read(1024 * 1024), b''):
            require(stream.read(len(chunk)) == chunk, f'{path.name}: byte mismatch at {expected.tell()-len(chunk)}')


def workloads(quick):
    # A sphere with s meridians and r latitude intervals has 2*s*(r-1) faces.
    spheres = [(12, 5, 1)] if quick else [(100, 51, 1), (250, 201, 1), (250, 201, 10)]
    for segments, rings, count in spheres:
        faces = 2 * segments * (rings - 1) * count
        yield f'triangles-{faces}', dict(objects=count, triangles=faces, segments=segments, rings=rings)
    for count in ([4] if quick else [100, 1000]):
        yield f'objects-{count}', dict(objects=count, triangles=12 * count)
    for side in ([64] if quick else [2048, 4096]):
        yield f'texture-{side}', dict(objects=1, triangles=2, texture_px=side)


def scene(spec):
    shape = dict(type='box', size=[2, 2, 2])
    if 'segments' in spec:
        shape = dict(type='sphere', radius=1, segments=spec['segments'], rings=spec['rings'])
    doc = project([shape] * spec['objects'])
    width = isqrt(spec['objects'] - 1) + 1
    for i, part in enumerate(doc['parts']):
        part['translate'] = [4 * (i % width), 4 * (i // width), 0]
    if 'texture_px' in spec:
        # Native GPU counterpart of the textured OBJ, using the very same PNG.
        doc['bake'] = dict(resolution=spec['texture_px'], seed=131, ao_samples=1,
                           ao_radius=Fraction(1, 10), edge_width=Fraction(1, 100))
        nodes = dict(source=dict(op='image', path='color.png'), coord=dict(op='local_mm'),
                     texel=dict(op='sample', image='source', coord='coord', period=2000, triplanar=True))
        doc['materials'][0]['graph'] = dict(nodes=nodes, outputs=dict(base_color='texel'))
    return doc


def texture_bmp(root, side):
    # Uncompressed 24-bit BGR. Each row already has a multiple of four bytes.
    size = side * side * 3
    rng = random.Random(131)
    with (root / 'pixels.bmp').open('wb') as f:
        f.write(pack('<2sIHHI', b'BM', size + 54, 0, 0, 54))
        f.write(pack('<IiiHHIIiiII', 40, side, side, 1, 24, 0, size, 0, 0, 0, 0))
        for _ in range(side):
            f.write(rng.randbytes(side * 3))


def texture_inputs(root, side):
    texture_bmp(root, side)
    (root / 'sheet.mtl').write_text('newmtl coat\nKd 1 1 1\nmap_Kd color.png\n', encoding='ascii')
    (root / 'sheet.obj').write_text(
        'mtllib sheet.mtl\no sheet\nv -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\n'
        'vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl coat\nf 1/1 2/2 3/3\nf 1/1 3/3 4/4\n', encoding='ascii')


def check_asset(path, spec):
    # Count the active mesh bindings, not unreferenced accessors retained by Studio.
    with path.open('rb') as f:
        magic, version, size, length, chunk = unpack('<4sIII4s', f.read(20))
        require((magic, version, size, chunk) == (b'MGB\0', 1, path.stat().st_size, b'JSON'), path)
        doc = json.loads(f.read(length))
        nodes = [i for i, node in enumerate(doc['nodes']) if 'mesh' in node]
        faces = 0
        for index in nodes:
            mesh = doc['meshes'][doc['nodes'][index]['mesh']]
            for primitive in mesh['primitives']:
                count = doc['accessors'][primitive.get('indices', primitive['attributes']['POSITION'])]['count']
                require(primitive.get('mode', 4) == 4 and count % 3 == 0, 'not a triangle mesh')
                faces += count // 3
        require((len(nodes), faces) == (spec['objects'], spec['triangles']),
                f'{path.name}: observed {len(nodes)} objects, {faces} triangles; expected {spec}')
        if 'texture_px' in spec:
            sheet = doc['meshes'][doc['nodes'][nodes[0]]['mesh']]['primitives'][0]
            material = doc['materials'][sheet['material']]
            texture = material['pbrMetallicRoughness']['baseColorTexture']['index']
            image = doc['images'][doc['textures'][texture]['source']]
            view = doc['bufferViews'][image['bufferView']]
            start = 28 + length + view.get('byteOffset', 0)
            f.seek(start)
            require(f.read(8) == b'\x89PNG\r\n\x1a\n', 'missing embedded PNG')
            f.read(8)
            require(unpack('>II', f.read(8)) == (spec['texture_px'],) * 2, 'wrong texture dimensions')
            f.seek(start)
            compare_bytes(f, path.with_name('color.png'), view['byteLength'])
    return dict(node=nodes[0], primitive=0)


@contextmanager
def session(exe, root, phase, result, *, profile=False):
    env = dict(os.environ, MANDREL_SHADER_CACHE=str(root / 'cache'))
    if profile:
        env['MANDREL_PERF'] = '1'
    else:
        env.pop('MANDREL_PERF', None)
    with (root / f'{phase}.log').open('wb') as log, (root / f'{phase}.jsonl').open('wb') as trace, \
            sp.Popen([exe, 'mcp'], cwd=root, env=env, stdin=sp.PIPE, stdout=sp.PIPE, stderr=log) as p:
        sequence = 0

        def call(label, tool, **args):
            nonlocal sequence
            sequence += 1
            request = dict(jsonrpc='2.0', id=sequence, method='tools/call', params=dict(name=tool, arguments=args))
            wire = (exact_json.dumps(request, separators=(',', ':')) + '\n').encode()
            trace.write(wire)
            start = perf_counter_ns()
            p.stdin.write(wire)
            p.stdin.flush()
            raw = p.stdout.readline()
            elapsed = perf_counter_ns() - start
            trace.write(raw)
            require(raw, f'{phase}/{label}: MCP closed; see {phase}.log')
            reply = json.loads(raw, parse_float=str)
            row = reply.get('result')
            if reply['id'] != sequence or row is None or row['isError']:
                raise RuntimeError(f'{phase}/{label}: {raw[:1200]!r}')
            if label:
                result['ns'][label] = elapsed
            return row['structuredContent']

        call(None, 'configure', transport='structured', mode='full')
        with process_gpu_memory(p.pid, result) if phase == 'gpu' else nullcontext():
            yield call
        result['process_peak_bytes'][phase] = peak(p)
        p.stdin.close()
        require(p.wait() == 0, f'{phase}: MCP exited with {p.returncode}')


def studio_workflow(exe, root, key, result):
    query = dict(op='query', key=key, vertices=[0, 1])
    move = dict(op='move', motion=dict(kind='translate', delta_mm=[0, 0, 1]))
    undo = dict(op='undo')

    def positions(label=None):
        vertices = call(label, 'studio', commands=[query])['results'][0]['vertices']
        return [v['world_mm'] for v in vertices]

    with session(exe, root, 'edit', result) as call:
        call('load', 'studio', commands=[dict(op='open', path='source.mgb')])
        before = positions('query')
        call('select', 'studio', commands=[dict(op='region', key=key, vertices=[0], lock_boundary=False)])
        call('local_edit', 'studio', commands=[move])
        edited = positions()
        require(edited[0] != before[0] and edited[1] == before[1], 'incorrect local edit')
        call('undo', 'studio', commands=[undo])
        require(positions() == before, 'undo did not restore the sampled vertices')
        call('transaction', 'studio', commands=[move, undo])
        require(positions() == before, 'transaction did not restore the sampled vertices')
        ns = result['ns']
        ns['split_minus_batch'] = ns['local_edit'] + ns['undo'] - ns['transaction']
        call('redo', 'studio', commands=[dict(op='redo')])
        require(positions() == edited, 'redo disagrees with single edit')
        call('session_save', 'studio', commands=[dict(op='session_save', path='history.json')])
        call('export', 'studio', commands=[dict(op='save', path='edited.mgb')])
    with session(exe, root, 'replay', result) as call:
        call('replay', 'studio', commands=[dict(op='session_load', path='history.json')])
        require(positions() == edited, 'replay changed sampled positions')
        call(None, 'studio', commands=[dict(op='save', path='replayed.mgb')])
        call(None, 'studio', commands=[dict(op='open', path='edited.mgb')])
        require(positions() == edited, 'exported edit did not persist')
    result['positions_mm'] = dict(before=before, edited=edited)


@contextmanager
def board_monitor(root, result):
    smi = shutil.which('nvidia-smi')
    if not smi:
        result['vram_status'] = 'nvidia-smi unavailable'
        yield
        return
    path = root / 'vram.csv'
    with path.open('wb') as output, (root / 'vram.log').open('wb') as log:
        monitor = sp.Popen([smi, '--query-gpu=uuid,memory.used', '--format=csv,noheader,nounits',
                            '-lms', '250'], stdout=output, stderr=log)
        try:
            yield
        finally:
            if monitor.poll() is None:
                monitor.terminate()
            monitor.wait()
    boards = {}
    for row in csv.reader(path.read_text(errors='replace').splitlines(), skipinitialspace=True):
        if len(row) == 2 and row[1].isdigit():
            samples = boards.setdefault(row[0], [])
            samples.append(int(row[1]))
    result['board_peak_mib'] = {uuid: max(values) for uuid, values in boards.items()} or None
    result['vram_status'] = 'sampled_board_total' if boards else 'no usable samples; see vram.log'


def hardware(exe, root, spec, result):
    args = ['--adapter', 'hardware']
    with board_monitor(root, result), session(exe, root, 'gpu', result) as call:
        call(None, 'new', project=scene(spec), path='render.json')
        if 'texture_px' in spec:
            bake = call('bake', 'bake', args=args)
            require(bake['adapter']['actual'] == 'hardware' and bake['covered_texels'] > 0, 'invalid bake')
            require(bake['resolution'] == spec['texture_px'], 'wrong hardware bake size')
            result['covered_texels'] = bake['covered_texels']
            result['baked_resolution'] = bake['resolution']
            for name, record in bake['maps'].items():
                result['files'][f'map:{name}'] = digest(root / 'render.maps' / record['file'])
        frame = call('render', 'render', args=args + ['--view', 'iso', '--size', '512', '-o', 'frame.png'])
        adapter = frame['adapter']
        require(adapter['actual'] == 'hardware' and frame['foreground_pixels'] > 0, 'invalid frame')
        if 'texture_px' in spec:
            require(adapter['name'] == bake['adapter']['name'], 'bake and render devices differ')
        result['adapter'] = adapter['name']
        result['foreground_pixels'] = frame['foreground_pixels']
        result['files']['frame.png'] = digest(root / 'frame.png')
        result['render_status'] = 'pass'


def transfer(exe, root, side, result, *, source='color.png', profile=False):
    job = dict(input=source, output='readback.png', precision=dict(mode='unorm8'))
    (root / 'transfer.json').write_text(json.dumps(job), encoding='ascii')
    with board_monitor(root, result), session(exe, root, 'gpu', result, profile=profile) as call:
        report = call('gpu_transfer', 'texture', path='transfer.json')
        adapter = report['adapter']
        require(adapter['requested'] == adapter['actual'] == 'hardware' and adapter['name']
                and adapter['vendor_id'] and adapter['device_id'], 'physical GPU identity required')
        require(report['master']['size'] == [side, side] and report['master']['channels'] == 3,
                'wrong readback dimensions or channels')
        require(report['compute'] == 'bit_preserving' and report['max_error_q32'] == 0
                and not report['lossy'], 'texture transfer changed samples')
        result['adapter'] = report['adapter']
    result['files']['readback.png'] = digest(root / job['output'])
    require(result['files'][job['output']] == result['files']['color.png'], 'readback PNG differs')
    result['transfer'] = dict(status='pass', gpu=report['gpu'], max_error_q32=report['max_error_q32'])


def prepare_texture(exe, root, side):
    root.mkdir()
    texture_bmp(root, side)
    setup = dict(ns={}, process_peak_bytes={})
    with session(exe, root, 'setup', setup) as call:
        call('prepare', 'exchange', jobs=[dict(input='pixels.bmp', output='color.png')])
    setup['files'] = {name: digest(root / name) for name in ('pixels.bmp', 'color.png')}
    setup['source_bytes'] = (root / 'color.png').stat().st_size
    return setup


def texture_sample(exe, root, side, source_hash, result):
    root.mkdir(parents=True)
    source = '../../color.png'
    result['files']['color.png'] = source_hash
    # Same PNG, same direction, no D3D device. This is an independent CPU
    # control, not an estimate of the GPU time obtained via subtraction.
    with session(exe, root, 'control', result, profile=True) as call:
        call('cpu_png', 'exchange', jobs=[dict(input=source, output='control.png')])
    result['files']['control.png'] = digest(root / 'control.png')
    require(result['files']['control.png'] == source_hash, 'CPU control changed PNG')
    transfer(exe, root, side, result, source=source, profile=True)
    require(result['transfer']['gpu']['rows'] == side, 'expected a single full-height transfer')
    texture_profile(root, result)


def scale_sample(exe, root, spec, gpu, result):
    root.mkdir(parents=True)
    source = root / 'source.mgb'
    textured = 'texture_px' in spec
    if textured:
        texture_inputs(root, spec['texture_px'])
        with session(exe, root, 'create', result) as call:
            call('convert', 'exchange', jobs=[dict(input='pixels.bmp', output='color.png')])
            call('embed', 'exchange', jobs=[dict(input='sheet.obj', output=source.name)])
        for name in ('pixels.bmp', 'color.png'):
            result['files'][name] = digest(root / name)
    else:
        perf_scale.write_grid(source, spec)
    key = check_asset(source, spec)
    result['source_bytes'] = source.stat().st_size
    result['files'][source.name] = digest(source)
    with session(exe, root, 'read', result) as call:
        call('load', 'studio', commands=[dict(op='open', path=source.name)])
        if spec['objects'] > 1:
            result['query'] = perf_scale.check_objects(call, spec, result)
        elif not textured:
            result['query'] = perf_scale.check_grid(call, spec, key)
        else:
            query = dict(op='query', key=key, vertices=[0, 1], faces=[0, 1])
            sheet = call('scan', 'studio', commands=[query])['results'][0]
            require(sheet['triangles'] == 2 and len(sheet['faces']) == 2, 'missing textured faces')
            result['query'] = dict(checked_faces=2)
        saved = call('save', 'studio', commands=[dict(op='save', path='copy.mgb')])['results'][0]
        require(saved['byte_identical'] and not saved['bindings'], 'unexpected source rewrite')
    copy = root / 'copy.mgb'
    with copy.open('rb') as stream:
        compare_bytes(stream, source, copy.stat().st_size)
    result['files'][copy.name] = digest(copy)
    require(result['files'][source.name] == result['files'][copy.name], 'MGB copy differs from source')
    # Equality of the entire container implies exact equality of all positions, not a sampled bound.
    result['geometry'] = dict(scope='source_to_saved_mgb', byte_identical=True, max_error_mm=0)
    result['ns']['cpu_total'] = sum(result['ns'].values())
    if gpu and textured:
        transfer(exe, root, spec['texture_px'], result)


def sample(exe, root, spec, gpu, result):
    root.mkdir(parents=True)
    if 'texture_px' in spec:
        texture_inputs(root, spec['texture_px'])
    with session(exe, root, 'create', result) as call:
        if 'texture_px' in spec:
            call('create', 'exchange', jobs=[dict(input='pixels.bmp', output='color.png')])
            call('materialize', 'exchange', jobs=[dict(input='sheet.obj', output='source.mgb')])
        else:
            call('create', 'new', project=scene(spec), path='model.json')
            call('materialize', 'export', args=['--without-maps', '-o', 'source.mgb'])
    key = check_asset(root / 'source.mgb', spec)
    studio_workflow(exe, root, key, result)
    check_asset(root / 'edited.mgb', spec)
    for name in ('source.mgb', 'edited.mgb', 'replayed.mgb'):
        result['files'][name] = digest(root / name)
    require(result['files']['edited.mgb'] == result['files']['replayed.mgb'], 'replay MGB byte mismatch')
    if gpu:
        hardware(exe, root, spec, result)


def compare(rows, n, versions):
    if len(rows) != 2 * n or any(r['status'] != 'pass' for r in rows):
        return dict(status='incomplete')
    profiled = 'trace' in rows[0]
    summary = {}
    groups = [[r for r in rows if r['version'] == v] for v in versions]
    for version, group in zip(versions, groups, strict=True):
        if len(group) != n or any(r['ns'].keys() != group[0]['ns'].keys() for r in group):
            return dict(status='incomplete')
        stage = summary[version] = dict(ns={k: stats([r['ns'][k] for r in group]) for k in group[0]['ns']},
                                        ram_peak_bytes=max(r['ram_peak_bytes'] for r in group))
        if profiled:
            stage['trace'] = group[0]['trace']
            readings = [r['video_memory_bytes'] for r in group]
            stage['video_memory_bytes'] = {
                key: stats([item[key] for item in readings if key in item])
                for key in sorted(set().union(*readings))}
    old, new = (summary[v]['ns'] for v in versions)
    delta = {k: new[k]['p50'] - old[k]['p50'] for k in old if k in new}
    evidence = ['adapter', 'files']
    if not profiled:
        evidence.extend(['query', 'geometry'] if versions == SCALE else ['positions_mm'])
    if 'transfer' in rows[0]:
        evidence.append('transfer')
    if 'foreground_pixels' in rows[0]:
        evidence.append('foreground_pixels')
        if 'baked_resolution' in rows[0]:
            evidence.extend(['covered_texels', 'baked_resolution'])
    same = {key: all(r[key] == rows[0][key] for r in rows) for key in evidence}
    extra = {}
    if profiled:
        luids = {r['adapter_luid'] for r in rows if r['adapter_luid'] is not None}
        if len(luids) > 1 or all(r['adapter_luid'] is not None for r in rows):
            same['adapter_luid'] = len(luids) == 1
        extra['paired_delta_ns'] = {
            k: stats([b['ns'][k] - a['ns'][k] for a, b in zip(*groups, strict=True)]) for k in delta}
    return dict(status='pass' if all(same.values()) else 'mismatch', equal=same, versions=summary,
                p50_delta_ns=delta, **extra)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('baseline', type=Path, help='baseline Mandrel executable')
    parser.add_argument('candidate', type=Path, help='candidate Mandrel executable')
    parser.add_argument('out', type=Path, help='new output directory')
    parser.add_argument('--n', type=int, help='independent pairs per workload (textures: 4, otherwise: 1)')
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--textures-only', action='store_true',
                      help='profile 2K/4K PNG controls and physical GPU transfers only; implies --gpu')
    mode.add_argument('--scale', action='store_true', help='seven full-size 0.6.2 / 0.7.0 workload pairs')
    mode.add_argument('--quick', action='store_true', help='three historical scaled CPU-only workloads')
    parser.add_argument('--gpu', action='store_true', help='hardware texture transfer or historical bake/render')
    args = parser.parse_args()
    if args.quick and args.gpu:
        parser.error('--quick cannot be combined with --gpu')
    if args.textures_only:
        args.gpu = True
    if args.n is None:
        args.n = 4 if args.textures_only else 1
    if args.n < 1:
        parser.error('--n must be positive')
    if os.name != 'nt':
        parser.error('requires Windows for Mandrel and PeakWorkingSetSize')
    paths = (args.baseline.resolve(), args.candidate.resolve())
    identities = [sp.check_output([exe, '--version'], text=True).strip() for exe in paths]
    versions = tuple(identity.split()[-1] for identity in identities)
    if args.textures_only:
        allowed = (SCALE, ('0.7.0', '0.7.1'), ('0.6.2', '0.7.1'))
    else:
        allowed = (SCALE if args.scale else HISTORICAL,)
    require(versions in allowed, f'expected a pair in {allowed}, got {versions}')
    exes = dict(zip(versions, paths, strict=True))
    report = dict(scale=args.scale, quick=args.quick, gpu=args.gpu, n=args.n, platform=platform.platform(),
                  processor=platform.processor(), python=platform.python_version(), binaries={}, cases={})
    for version, exe, identity in zip(versions, paths, identities, strict=True):
        report['binaries'][version] = dict(path=exe.name, version=identity, sha256=digest(exe))
    root = args.out.resolve()
    root.mkdir(parents=True)
    print(root, flush=True)
    if args.textures_only:
        report['textures_only'] = True
        cases = ((f'texture-{s}', dict(texture_px=s)) for s in (2048, 4096))
    else:
        cases = perf_scale.workloads() if args.scale else workloads(args.quick)
    run = scale_sample if args.scale else sample
    for index, (name, spec) in enumerate(cases):
        case = report['cases'][name] = dict(spec=spec, samples=[])
        if args.textures_only:
            case['setup'] = prepare_texture(paths[0], root / name, spec['texture_px'])
        for i in range(args.n):
            for version in (versions if (i + index) % 2 == 0 else versions[::-1]):
                folder = f'{name}/{i + 1}/{version}'
                gpu = args.gpu and (not args.scale or 'texture_px' in spec)
                row = dict(version=version, folder=folder, ns={}, process_peak_bytes={}, files={},
                           adapter=None, board_peak_mib=None, vram_status='not measured' if gpu else 'CPU only',
                           render_status='not_verified' if gpu and not (args.scale or args.textures_only) else 'not requested')
                try:
                    if args.textures_only:
                        texture_sample(exes[version], root / folder, spec['texture_px'],
                                       case['setup']['files']['color.png'], row)
                    else:
                        run(exes[version], root / folder, spec, gpu, row)
                    row['status'] = 'pass'
                except (RuntimeError, ValueError, OSError, KeyError, IndexError, sp.SubprocessError) as error:
                    row.update(status='failed', error=str(error))
                row['ram_peak_bytes'] = max(row['process_peak_bytes'].values(), default=None)
                case['samples'].append(row)
                case['comparison'] = compare(case['samples'], args.n, versions)
                print(folder, row['status'], row.get('error', row['ns']), flush=True)
                (root / 'report.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
        if args.textures_only:
            require(digest(root / name / 'color.png') == case['setup']['files']['color.png'],
                    'shared input changed during run')
        print(name, case['comparison']['status'], flush=True)
    for version, exe in exes.items():
        require(digest(exe) == report['binaries'][version]['sha256'], f'{exe} changed during run')
    return int(any(case['comparison']['status'] != 'pass' for case in report['cases'].values()))


if __name__ == '__main__':
    sys.exit(main())
