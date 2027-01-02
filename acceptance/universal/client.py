"""Windows black-box acceptance. See README.md. The engine only runs as mandrel mcp."""
import argparse
from collections import Counter
import ctypes
from fractions import Fraction as F
from hashlib import sha256
import os
from pathlib import Path
import platform
import struct
import subprocess
import sys
import threading
from time import perf_counter_ns
import traceback
import zlib

# Public, standalone acceptance oracles; no engine modules, repository models or third-party packages.
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import exact_json as json
from mgb_oracle import require
from integer_oracle import decode
from cases import Design, TASKS
from case_assets import (edge_spectrum, exchange_input, exact_model, geometry, keys, primitive,
                         read_asset, triangles, verify_edit)


UNSEEN = 'not_verified'
TASK_ERRORS = (OSError, RuntimeError, ValueError, KeyError, TypeError, IndexError, StopIteration,
               ArithmeticError, struct.error, zlib.error)


def write(path, obj):
    path.write_text(json.dumps(obj, indent=2), encoding='utf-8')


def digest(path):
    with path.open('rb') as source:
        h = sha256()
        for data in iter(lambda: source.read(1 << 20), b''):
            h.update(data)
    return h.hexdigest()


class Rejection(RuntimeError):
    def __init__(self, tool, error):
        self.code = error.get('code', '')
        super().__init__(f"{tool}: {self.code}: {error.get('message', error)}")


def classification(exc):
    if isinstance(exc, Rejection):
        if exc.code.startswith('unsupported') or exc.code in ('unknown_tool', 'unknown_operation'):
            return 'unsupported'
        if exc.code in ('adapter_unavailable', 'no_hardware', 'no_hardware_adapter', 'no_adapter', 'd3d_unavailable'):
            return 'blocked_by_environment'
    return 'failed'


class MCP:
    """Single task/phase per process. Keep the wire log, including rejected batches."""
    def __init__(self, args, folder, report, phase):
        self.args, self.folder, self.report, self.phase = args, folder, report, phase

    def __enter__(self):
        self.log = (self.folder/f'{self.phase}.jsonl').open('wb')
        self.err = (self.folder/f'{self.phase}.stderr').open('wb')
        try:
            self.child = subprocess.Popen([self.args.exe, 'mcp'], cwd=self.folder, stdin=subprocess.PIPE,
                                          stdout=subprocess.PIPE, stderr=self.err)
        except OSError:
            self.log.close()
            self.err.close()
            raise
        self.timeout = threading.Timer(self.args.timeout, self.child.kill)
        self.timeout.start()
        return self

    def __exit__(self, typ, value, tb):
        try:
            # PROCESS_MEMORY_COUNTERS, Win64. The handle must still name a live process.
            if self.child.poll() is None:
                mem = (ctypes.c_size_t*9)()
                handle = ctypes.c_void_p(int(self.child._handle))
                ok = ctypes.windll.psapi.GetProcessMemoryInfo(handle, ctypes.byref(mem), ctypes.sizeof(mem))
                if ok:
                    self.report['peak_working_set_bytes'][self.phase] = mem[1]
                elif typ is None:
                    raise ctypes.WinError()
                times = [ctypes.c_uint64() for _ in range(4)]
                if ctypes.windll.kernel32.GetProcessTimes(handle, *(ctypes.byref(t) for t in times)):
                    self.report['cpu_ns'][self.phase] = (times[2].value+times[3].value)*100
                elif typ is None:
                    raise ctypes.WinError()
        finally:
            try:
                self.child.stdin.close()
                rc = self.child.wait()
            finally:
                self.timeout.cancel()
                self.child.stdout.close()
                self.log.close()
                self.err.close()
        if typ is None:
            require(rc == 0, f'MCP process exited with {rc}')

    def call(self, name, **args):
        report = self.report
        seq = len(report['attempts'])+1
        operations = [op['op'] for op in args['commands']] if name == 'studio' else [name]
        attempt = dict(process=self.phase, id=seq, operations=operations, status='failed')
        report['attempts'].append(attempt)
        request = dict(jsonrpc='2.0', id=seq, method='tools/call', params=dict(name=name, arguments=args))
        wire = json.dumps(request, separators=(',', ':')).encode()+b'\n'
        self.log.write(wire)
        t = perf_counter_ns()
        try:
            self.child.stdin.write(wire)
            self.child.stdin.flush()
            raw = self.child.stdout.readline()
            if not raw:
                raise RuntimeError(f'{self.phase} MCP stopped or exceeded {self.args.timeout}s; see stderr')
            self.log.write(raw)
            self.log.flush()
            answer = json.loads(raw)
            require(answer.get('id') == seq and 'result' in answer, f'RPC failure: {answer.get("error")}')
            result = answer['result']
            body = result['structuredContent']
            if result['isError']:
                error = body['error']
                attempt['error'] = error
                raise Rejection(name, error)
            attempt['status'] = 'pass'
            return body
        finally:
            attempt['elapsed_ns'] = perf_counter_ns()-t

    def studio(self, *commands):
        return self.call('studio', commands=commands)['results']

    def export(self, project, output):
        self.call('load', path=project)
        self.call('export', args=['--without-maps', '-o', output])

    def exchange(self, source, outputs, **options):
        jobs = [dict(input=source, output=p) for p in outputs]
        return self.call('exchange', jobs=jobs, **options)


def save_session(mcp, commands, native=False):
    # Both saves must finish their own batch. session_load below runs in a new process.
    mcp.studio(*commands, dict(op='session_save', path='session.json'))
    if native:
        mcp.studio(dict(op='native_save', path='model.json'))
        mcp.export('model.json', 'model.mgb')
    else:
        mcp.studio(dict(op='save', path='model.mgb'))


def native_task(mcp, design, source, changes, expected):
    folder = mcp.folder
    write(folder/'source.json', source)
    write(folder/'target.json', expected)
    mcp.report['inputs'] += ['source.json', 'target.json']
    mcp.report['shape_operations'] = dict(Counter(p['shape']['type'] for p in source['parts']))
    mcp.studio(dict(op='native_open', path='source.json'))
    if design.case == 5:
        # Exercise rollback and a bounded recovery, not an unchanged retry. A missing rejection fails.
        original = mcp.studio(dict(op='native_query'))[0]
        try:
            mcp.studio(dict(op='native_edit', changes=[dict(changes[0], value=-1)]))
        except Rejection:
            mcp.report['attempts'][-1]['expected_invalid_width'] = True
            require(original == mcp.studio(dict(op='native_query'))[0], 'failed edit was not rolled back')
        else:
            raise ValueError('negative width accepted')
    save_session(mcp, [dict(op='native_edit', changes=changes)], native=True)
    if design.case == 5:
        mcp.report['recoveries'] += 1
    mcp.export('target.json', 'target.mgb')


def vertex_mm(result):
    def points(value):
        if isinstance(value, dict):
            for k, v in value.items():
                if k == 'world_mm':
                    yield v
                else:
                    yield from points(v)
        elif isinstance(value, list):
            for v in value:
                yield from points(v)

    point, = points(result)
    require(len(point) == 3, 'missing world coordinates')
    return point


def pose_samples(mcp, key, vertex):
    poses = [dict(time_s=0), *[dict(animation=0, time_s=t) for t in [0, F(1, 2), 1]]]
    results = mcp.studio(*(dict(op='query', key=key, vertices=[vertex], pose=p) for p in poses))
    return [vertex_mm(result) for result in results]


def import_task(mcp, design):
    folder = mcp.folder
    k = design.case
    if k == 2:
        design.sheet(folder)
        path = 'sheet.obj'
    else:
        _, _, stock = design.project()
        write(folder/'stock.json', stock)
        mcp.report['shape_operations'] = dict(Counter(p['shape']['type'] for p in stock['parts']))
        mcp.export('stock.json', 'stock.mgb')
        exchange_input(folder, design)
        mcp.report['inputs'] += ['stock.json', 'stock.mgb', 'fixture.mgb']
        if k in (27, 28):
            path = 'source.glb'
            mcp.exchange('fixture.mgb', [path])
        else:
            path = 'fixture.mgb'
    if path not in mcp.report['inputs']:
        mcp.report['inputs'].append(path)
    mcp.studio(dict(op='open', path=path), dict(op='query_asset_capabilities'),
               dict(op='save', path='before.mgb'))
    before = read_asset(folder/'before.mgb')
    key = design.details.get('target_key', next(keys(before)))
    prim = primitive(before, key)
    faces = triangles(before, prim)
    n = before.doc['accessors'][prim['attributes']['POSITION']]['count']
    if k in (23, 24, 28):
        design.details['original_poses_mm'] = pose_samples(mcp, key, design.details['pose_vertex'])
    if k == 28:
        # Select a triangle crossing the driven morph region, not a stationary cap.
        offsets = list(before.rows(prim['targets'][0]['POSITION']))
        face = next(i for i, f in enumerate(faces) if len({offsets[j] for j in f}) > 1)
        design.details['split_face'] = face
        selected = list(faces[face])
        delta = None
        action = dict(op='rebuild', spec=dict(faces=[face], insert=[dict(face=face, barycentric=[F(1, 4), F(1, 4), F(1, 2)])]))
    else:
        if k in (2, 27):
            xyz = list(before.rows(prim['attributes']['POSITION']))
            corner = xyz[faces[0][0]]
            if k == 2:
                corner = next(xyz[i] for i in faces[0] if xyz[i] not in {xyz[j] for j in faces[1]})
            selected = [i for i, point in enumerate(xyz) if point == corner]
            delta = [0, 0, design.rng.randint(18, 25)] if k == 2 else [1, 0, -2]
        else:
            selected, delta = list(range(n)), [0, design.rng.randint(2, 9), 0]
        action = dict(op='move', motion=dict(kind='translate', delta_mm=delta))
        probe = dict(op='query', key=key, vertices=[selected[0]])
        design.details['original_vertex_mm'] = vertex_mm(mcp.studio(probe)[0])
    region = dict(op='region', key=key, vertices=selected, lock_boundary=False)
    save_session(mcp, [region, action])
    return before, key, selected, delta


def run_exchange(mcp, asset):
    suffixes = ('gLb', 'gltf', 'obj', 'ply', 'stl')
    paths = [f'item-{i}.{suffix}' for i, suffix in enumerate(suffixes)]
    result = mcp.exchange('model.mgb', paths, atomic_batch=True, verify_after_write=True)
    report = mcp.report['exchange'] = []
    baseline = edge_spectrum(asset)
    for path, entry in zip(paths, result['results'], strict=True):
        require(entry['status'] == 'written' and entry['verification'] == 'verified', f'unverified {path}')
        reopened = path+'.mgb'
        mcp.studio(dict(op='open', path=path), dict(op='save', path=reopened))
        candidate = read_asset(mcp.folder/reopened)
        stats = candidate.audit()
        observed = edge_spectrum(candidate)
        require(len(observed) == len(baseline), f'{path}: triangle count changed')
        error = max(abs(x-y) for x, y in zip(baseline, observed))
        require(error <= F(1, 10**7), f'{path}: edge lengths changed outside binary32 allowance')
        report.append(dict(path=path, sha256=digest(mcp.folder/path), reopened=stats, max_squared_edge_error_m2=error,
                           losses=entry.get('losses'), verification=entry['verification'], files=entry['files']))


def validate_poses(mcp, design, edit):
    _, key, _, delta = edit
    points = pose_samples(mcp, key, design.details['pose_vertex'])
    base = design.details['original_poses_mm']
    for a, b in zip(base, points, strict=True):
        for x, y, d in zip(a, b, delta or [0]*3, strict=True):
            require(abs(y-x-d) < F(1, 10000), 'animation drift after edit')
    bind, start, mid, end = points
    require(bind == start and mid != start and end != mid, 'static or invalid pose sequence')
    require(all(abs(2*b-a-c) < F(1, 10000) for a, b, c in zip(start, mid, end)), 'animation midpoint')
    expected2 = (F(125, 4)**2 if design.case != 24 else 0) + (F(125, 8)**2 if design.case != 23 else 0)
    observed2 = sum((b-a)**2 for a, b in zip(start, end))
    require(abs(observed2-expected2) < F(1, 100), 'incorrect animation displacement')
    return points


def replay_model(mcp, asset, native):
    report, folder = mcp.report, mcp.folder
    load = dict(op='session_load', path='session.json')
    if native:
        mcp.studio(load, dict(op='native_save', path='replayed.json'))
        require(json.loads((folder/'model.json').read_bytes()) == json.loads((folder/'replayed.json').read_bytes()),
                'native project replay mismatch')
        mcp.export('replayed.json', 'replayed.mgb')
    else:
        mcp.studio(load, dict(op='save', path='replayed.mgb'))
    replay = read_asset(folder/'replayed.mgb')
    exact_model(asset, replay)
    report['replay'] = dict(status='pass', sha256=replay.sha, byte_exact=asset.sha == replay.sha)


def reload_model(mcp, asset):
    report, folder = mcp.report, mcp.folder
    mcp.studio(dict(op='open', path='model.mgb'), dict(op='query_asset_capabilities'),
               dict(op='query', key=next(keys(asset)), vertices=[0], faces=[0]),
               dict(op='save', path='reloaded.mgb'))
    require(digest(folder/'reloaded.mgb') == asset.sha, 'unchanged MGB reload is not byte-exact')
    report['reload'] = dict(status='pass', byte_exact=True)


def check_fidelity(mcp, asset, design, native, edit):
    report, folder = mcp.report, mcp.folder
    if native:
        target = read_asset(folder/'target.mgb')
        exact_model(asset, target)
        comparison = dict(scope='direct target vs edited project: scene, materials, streams and layout',
                          target_sha256=target.sha)
    elif edit:
        before, key, selected, delta = edit
        comparison = verify_edit(before, asset, key, selected, delta, design.case)
        mcp.studio(dict(op='open', path='model.mgb'))
        if delta is not None:
            relocated = vertex_mm(mcp.studio(dict(op='query', key=key, vertices=[selected[0]]))[0])
            source = design.details['original_vertex_mm']
            error = max(abs(y-x-d) for x, y, d in zip(source, relocated, delta, strict=True))
            require(error < F(1, 10000), 'incorrect world-space movement')
            comparison.update(moved_vertex_mm=relocated, max_axis_error_mm=error)
        if design.case in (23, 24, 28):
            comparison['pose_samples_mm'] = validate_poses(mcp, design, edit)
    else:
        require(report['replay']['status'] == report['reload']['status'] == 'pass',
                'missing extrusion preservation evidence')
        comparison = dict(scope='extrusion: scene, material and stream preservation across replay and reload')
    if design.case == 29:
        run_exchange(mcp, asset)
    report['fidelity'] = dict(status='pass', **comparison)


def review(mcp, asset):
    mcp.studio(dict(op='open', path='model.mgb'))
    active = list(keys(asset))
    # The fixtures have unit-scale rigid node placements. A sphere centred at the scene
    # origin, expanded for all parent translations, fits every rotation of the view.
    radius = F(0)
    parents = {child: i for i, node in enumerate(asset.doc['nodes']) for child in node.get('children', [])}
    radii = {}
    for key in active:
        idx = primitive(asset, key)['attributes']['POSITION']
        if idx not in radii:
            radii[idx] = max(sum(map(abs, v)) for v in asset.rows(idx))
        r = radii[idx]
        i = key['node']
        while i is not None:
            node = asset.doc['nodes'][i]
            r += sum(map(abs, node['matrix'][12:15] if 'matrix' in node else node.get('translation', [])))
            i = parents.get(i)
        radius = max(radius, r)
    size = 192
    scale = F(round(F(9*size, 20000)*10**8/radius), 10**8)
    for yaw, pitch in [(-35, 22), (46, -19), (143, 35)]:
        dest = f'view-{yaw}.png'
        camera = dict(calibrated=True, target_mm=[0, 0, 0], principal_px=[size//2]*2,
                      yaw_deg=yaw, pitch_deg=pitch, roll_deg=0, lens=dict(kind='ortho', px_per_mm=scale))
        spec = dict(keys=active, size=[size, size], camera=camera, adapter='hardware', sheet=dest)
        view = mcp.studio(dict(op='review', spec=spec))[0]
        adapter = view['adapter']
        require(adapter['requested'] == adapter['actual'] == 'hardware' and adapter['name'].strip()
                and view['coverage'] > 0, f'no physical GPU coverage: {adapter}')
        dims, rgba = decode((mcp.folder/dest).read_bytes())
        require(dims == [size*2, size*2], 'review sheet dimensions')
        count = sum(rgba[8*size*y+4*size+3:8*size*(y+1):4].count(255) for y in range(size))
        require(count == view['coverage'], 'PNG mask coverage != reported coverage')
        mcp.report['render']['views'].append(dict(path=dest, sha256=digest(mcp.folder/dest),
                                                  adapter=view['adapter'], coverage=view['coverage'], camera=camera))
    mcp.report['render']['status'] = 'pass'


def fail(report, folder, exc):
    stage = report['checking']
    failure = classification(exc)
    report[stage]['status'] = failure
    report[stage]['reason'] = str(exc)
    report.setdefault('reason', f'{stage}: {exc}')
    report['status'] = 'partial' if report['geometry']['status'] == 'pass' else report['geometry']['status']
    (folder/f'{stage}-failure.txt').write_text(traceback.format_exc(), encoding='utf-8')


def verify(mcp, design, native, edit):
    report = mcp.report
    asset = read_asset(mcp.folder/'model.mgb')
    checks = [('replay', replay_model, (native,)), ('reload', reload_model, ()),
              ('fidelity', check_fidelity, (design, native, edit))]
    if mcp.args.hardware:
        checks.append(('render', review, ()))
    # A failed save/replay comparison must not suppress measurements of the delivered file.
    try:
        report['geometry'] = dict(status='pass', measurements=geometry(asset, design))
    except TASK_ERRORS as exc:
        fail(report, mcp.folder, exc)
    for label, fn, args in checks:
        report['checking'] = label
        try:
            fn(mcp, asset, *args)
        except TASK_ERRORS as exc:
            fail(report, mcp.folder, exc)
            if mcp.child.poll() is not None:
                break
    if 'reason' not in report:
        report['status'] = 'pass'


def task(args, case, blocked):
    folder = args.out/f'{case:02}'
    folder.mkdir()
    seed = args.seed*100+case
    design = Design(case, seed)
    report = dict(case=case, requirement=TASKS[case], seed=seed, conditions=design.details, inputs=[],
                  attempts=[], recoveries=0, peak_working_set_bytes={}, cpu_ns={}, vram=UNSEEN,
                  model=None, checking='geometry',
                  status=UNSEEN, render=dict(status=UNSEEN, views=[]), visual=dict(status=UNSEEN))
    for stage in ['geometry', 'fidelity', 'reload', 'replay']:
        report[stage] = dict(status=UNSEEN)
    start = perf_counter_ns()
    try:
        if blocked:
            report.update(status='blocked_by_environment', reason=blocked)
            report['geometry']['status'] = 'blocked_by_environment'
        else:
            native = case not in (2, 7, 23, 24, 26, 27, 28)
            edit = None
            with MCP(args, folder, report, 'design') as session:
                session.call('configure', mode='full', transport='structured')
                if native:
                    native_task(session, design, *design.project())
                elif case == 7:
                    commands = design.bracket(folder)
                    report['inputs'].append('canvas.png')
                    save_session(session, commands)
                else:
                    edit = import_task(session, design)
            report['model'] = dict(path='model.mgb', sha256=digest(folder/'model.mgb'))
            with MCP(args, folder, report, 'reopen') as session:
                session.call('configure', mode='full', transport='structured')
                verify(session, design, native, edit)
    except TASK_ERRORS as exc:
        fail(report, folder, exc)
    report['elapsed_ns'] = perf_counter_ns()-start
    report['attempt_count'] = len(report['attempts'])
    report['failure_count'] = sum(a['status'] != 'pass' for a in report['attempts'])
    report['operation_counts'] = dict(Counter(op for attempt in report['attempts'] for op in attempt['operations']))
    report['input_sha256'] = {p: digest(folder/p) for p in report['inputs'] if (folder/p).is_file()}
    report['artifact_bytes'] = sum(p.stat().st_size for p in folder.rglob('*') if p.is_file())
    del report['checking']
    write(folder/'report.json', report)
    print(f"{case:02} {report['status']} {report['elapsed_ns']//1_000_000}ms {report.get('reason', '')}", flush=True)
    row = {k: report[k] for k in ['case', 'status', 'elapsed_ns', 'attempt_count', 'failure_count', 'recoveries', 'model']}
    row['stages'] = {k: report[k]['status'] for k in ['geometry', 'fidelity', 'replay', 'reload', 'render', 'visual']}
    row['report'] = f'{case:02}/report.json'
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=Path, default=Path('target/release/mandrel.exe'))
    parser.add_argument('--out', type=Path, required=True, help='new evidence directory (must not exist)')
    parser.add_argument('--seed', type=int, default=6202)
    parser.add_argument('--cases', help='comma-separated case numbers; default all')
    parser.add_argument('--hardware', action='store_true', help='require three physical D3D11 review sheets per case')
    parser.add_argument('--timeout', type=int, default=120, help='wall time limit per MCP process, seconds')
    args = parser.parse_args()
    try:
        cases = [int(n) for n in args.cases.split(',')] if args.cases is not None else list(TASKS)
    except ValueError:
        parser.error('expected numeric --cases, e.g. 1,2,5')
    if len(set(cases)) != len(cases) or not set(cases) <= set(TASKS) or args.timeout < 1:
        parser.error('use distinct case numbers 1 through 30 and a positive timeout')
    args.exe = args.exe.resolve()
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=False)
    blocked = None
    if os.name != 'nt' or ctypes.sizeof(ctypes.c_void_p) != 8:
        blocked = 'Requires 64-bit Windows Python'
    elif not args.exe.is_file():
        blocked = f'Mandrel executable missing: {args.exe}'
    files = [Path(__file__), HERE/'cases.py', HERE/'case_assets.py', *(HERE.parent/f'{p}.py'
             for p in ('mgb_oracle', 'integer_oracle', 'exact_json', 'rational_math'))]
    run = dict(seed=args.seed, cases=cases, hardware=args.hardware, timeout_s=args.timeout,
               python=sys.version, platform=platform.platform(), independent_holdout=UNSEEN,
               client_sha256={p.name: digest(p) for p in files}, executable=str(args.exe))
    if not blocked:
        run.update(executable_sha256=digest(args.exe),
                   version=subprocess.check_output([args.exe, '--version'], timeout=args.timeout).decode().strip())
    write(args.out/'run.json', run)
    results = [task(args, case, blocked) for case in cases]
    counts = dict(Counter(r['status'] for r in results))
    stages = {k: dict(Counter(row['stages'][k] for row in results)) for k in results[0]['stages']}
    write(args.out/'summary.json', dict(counts=counts, stages=stages, tasks=results))
    print(args.out, counts, flush=True)
    return int(counts.get('pass', 0) != len(cases))


if __name__ == '__main__':
    raise SystemExit(main())
