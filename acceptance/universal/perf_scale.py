"""Deterministic full-size MGB height fields and independent CPU query checks."""
from fractions import Fraction
import json
from struct import pack

from acceptance.mgb_oracle import FIXED, SCALE, require


def workloads():
    for x, y in ((100, 50), (250, 200), (1000, 500)):
        faces = 2 * x * y
        yield f'triangles-{faces}', dict(objects=1, triangles=faces, grid=[x, y])
    for n in (100, 1000):
        yield f'objects-{n}', dict(objects=n, triangles=32 * n, grid=[4, 4])
    for side in (2048, 4096):
        yield f'texture-{side}', dict(objects=1, triangles=2, texture_px=side)


def write_grid(path, spec):
    # One indexed primitive per mesh. Independent streams, not a repeated draw count.
    x, y = spec['grid']
    objects = spec['objects']
    vertices = (x + 1) * (y + 1)
    indices = 6 * x * y
    stride = vertices * 96 + indices * 4
    doc = dict(asset=dict(version='2.0', format='mandrel-binary-1'), scene=0,
               scenes=[dict(nodes=list(range(0, objects, 10)))], nodes=[], meshes=[],
               buffers=[dict(byteLength=stride * objects)], bufferViews=[], accessors=[])
    for i in range(objects):
        row, col = divmod(i, 10)
        node = dict(name=f'field_{i}', mesh=i, translation=[6 * col, 0 if col else 6 * row, 0])
        if col == 0 and objects > 1:
            node['children'] = list(range(i + 1, i + 10))
        doc['nodes'].append(node)
        doc['meshes'].append(dict(primitives=[dict(attributes=dict(POSITION=2*i), indices=2*i+1)]))
        doc['bufferViews'].extend([
            dict(buffer=0, byteOffset=i*stride, byteLength=96*vertices, target=34962),
            dict(buffer=0, byteOffset=i*stride+96*vertices, byteLength=4*indices, target=34963)])
        doc['accessors'].extend([
            dict(bufferView=2*i, componentType=FIXED, type='VEC3', count=vertices,
                 min=[0, 0, 0], max=[x, y, 3]),
            dict(bufferView=2*i+1, componentType=5125, type='SCALAR', count=indices)])
    header = json.dumps(doc, separators=(',', ':')).encode()
    header += b' ' * (-len(header) % 4)
    q = [(i * SCALE).to_bytes(32, 'little') for i in range(max(x, y) + 1)]
    with path.open('wb') as out:
        out.write(pack('<4sIII4s', b'MGB\0', 1, 28+len(header)+objects*stride, len(header), b'JSON'))
        out.write(header)
        out.write(pack('<I4s', objects*stride, b'BIN\0'))
        for i in range(objects):
            for v in range(y+1):
                out.write(b''.join(q[u] + q[v] + q[(u ^ v ^ i) & 3] for u in range(x+1)))
            for v in range(y):
                start = v * (x+1)
                out.write(b''.join(pack('<6I', a, a+1, a+x+2, a, a+x+2, a+x+1)
                                   for a in range(start, start+x)))


def check_grid(call, spec, key):
    x, y = spec['grid']
    count = (x + 1) * (y + 1)
    faces = spec['triangles']
    sample = [0, count // 2, count - 1]
    query = dict(op='query', key=key, vertices=sample, faces=[0, faces-1])
    row = call('scan', 'studio', commands=[query])['results'][0]
    require((row['triangles'], row['count']) == (faces, count), 'incorrect mesh dimensions')
    expected = {'0': [0, 1, x+2], str(faces-1): [count-x-3, count-1, count-2]}
    require(row['faces'] == expected, 'index stream boundary mismatch')
    errors = []
    for i, actual in zip(sample, row['vertices'], strict=True):
        v, u = divmod(i, x + 1)
        require(actual['vertex'] == i, 'wrong point ID')
        xyz = [u*1000, v*1000, ((u ^ v) & 3)*1000]
        errors.extend(abs(Fraction(a)-b) for a, b in zip(actual['world_mm'], xyz, strict=True))
    require(max(errors) == 0, f'grid position error: {max(errors)} mm')
    return dict(checked_vertices=len(sample), checked_faces=2, max_component_error_mm=int(max(errors)))


def check_objects(call, spec, result):
    cursor, revision = 0, None
    x, y = spec['grid']
    total = spec['objects']
    elapsed = 0
    worst = 0
    while cursor is not None:
        command = dict(op='scene_query', fields=['mesh', 'world', 'geometry'], limit=256, cursor=cursor)
        if revision is not None:
            command['revision'] = revision
        page = call('page', 'studio', commands=[command])['results'][0]
        elapsed += result['ns'].pop('page')
        require(page['total'] == total, 'wrong object count')
        require(revision in (None, page['revision']), 'revision drift during pagination')
        revision = page['revision']
        end = min(cursor + 256, total)
        for i, item in zip(range(cursor, end), page['items'], strict=True):
            require(item['object_ref'] == item['mesh'] == i, 'lost or aliased object')
            metric, = item['geometry']
            require(metric['triangles'] == 2*x*y and metric['vertices'] == (x+1)*(y+1)
                    and metric['degenerate'] == 0, 'incorrect object geometry')
            row, col = divmod(i, 10)
            origin = [6000*col, 6000*row, 0]
            high = [origin[0]+x*1000, origin[1]+y*1000, 3000]
            for actual, expected in zip([item['world'][12:15], *metric['bounds_mm']],
                                        [origin, origin, high], strict=True):
                worst = max(worst, *(abs(Fraction(a)-b) for a, b in zip(actual, expected, strict=True)))
        cursor = page['cursor']
        require(cursor == (end if end < total else None), 'missing or repeated page')
    result['ns']['scan'] = elapsed
    require(worst == 0, f'world origin/bounds error: {worst} mm')
    return dict(checked_objects=total, max_component_error_mm=int(worst))
