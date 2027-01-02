"""Build public exchange fixtures from exported meshes and check active MGB bindings."""
from collections import Counter
from fractions import Fraction as F
from struct import pack, unpack_from

import exact_json as json
from mgb_oracle import Asset, FIXED, SCALE, require
from cases import ident


def read_asset(path):
    return Asset(path.read_bytes())


def keys(asset):
    for i, node in enumerate(asset.doc['nodes']):
        if 'mesh' in node:
            for p in range(len(asset.doc['meshes'][node['mesh']]['primitives'])):
                yield dict(node=i, primitive=p)


def primitive(asset, key):
    mesh = asset.doc['nodes'][key['node']]['mesh']
    return asset.doc['meshes'][mesh]['primitives'][key['primitive']]


def triangles(asset, prim):
    values = (x for x, in asset.rows(prim['indices']))
    return list(zip(values, values, values, strict=True))


def exchange_input(folder, design):
    """No model geometry here. Add scene semantics to Mandrel's original mesh streams."""
    raw = (folder/'stock.mgb').read_bytes()
    asset = Asset(raw)
    length, = unpack_from('<I', raw, 12)
    doc = json.loads(raw[20:20+length])
    buf = bytearray(asset.payload)
    nodes = doc['nodes']
    scene = doc['scenes'][doc.get('scene', 0)]['nodes']
    k, rng = design.case, design.rng
    # The body has the largest tessellated surface. Do not depend on exporter ordering.
    key = max(keys(asset), key=lambda p: doc['accessors'][primitive(asset, p)['attributes']['POSITION']]['count'])
    design.details['target_key'] = key
    node = nodes[key['node']]
    prim = doc['meshes'][node['mesh']]['primitives'][key['primitive']]
    attrs = prim['attributes']

    def q(value):
        return {'$q128': str(int(value*SCALE))}

    def stream(kind, rows, code=FIXED, normalized=False, bounds=False):
        buf.extend(bytes(-len(buf) % 32))
        offset = len(buf)
        for row in rows:
            for value in row:
                if code == FIXED:
                    buf.extend(int(value*SCALE).to_bytes(32, 'little', signed=True))
                else:
                    buf.extend(pack('<H', value))
        acc = dict(bufferView=len(doc['bufferViews']), componentType=code, count=len(rows), type=kind)
        doc['bufferViews'].append(dict(buffer=0, byteOffset=offset, byteLength=len(buf)-offset))
        if normalized:
            acc['normalized'] = True
        if bounds:
            acc['min'] = [q(min(col)) for col in zip(*rows)]
            acc['max'] = [q(max(col)) for col in zip(*rows)]
        doc['accessors'].append(acc)
        return len(doc['accessors'])-1

    if k in (26, 27):
        side = rng.randint(10, 12) if k == 26 else 2
        depth = side if k == 26 else 1
        scene.remove(key['node'])
        for z in range(depth):
            parent = dict(name=ident(rng), children=[], translation=[0, 0, q(F(z, 4))])
            scene.append(len(nodes))
            nodes.append(parent)
            for x in range(side):
                if x or z:
                    parent['children'].append(len(nodes))
                    nodes.append(dict(name=ident(rng), translation=[q(F(x, 4)), 0, 0], children=[len(nodes)+1]))
                    nodes.append(dict(node, name=ident(rng)))
                else:
                    parent['children'].append(key['node'])
        design.details.update(rows=depth, columns=side, instances=side*depth)
    else:
        yy = [v[1] for v in asset.rows(attrs['POSITION'])]
        lo, hi = min(yy), max(yy)
        require(lo < hi, 'flat animation source')
        blend = [round((y-lo)*65535/(hi-lo)) for y in yy]
        sampler_input = stream('SCALAR', [(0,), (1,)], bounds=True)
        clip = dict(name=ident(rng), samplers=[], channels=[])
        doc['animations'] = [clip]

        def animate(index, path, values):
            clip['channels'].append(dict(sampler=len(clip['samplers']), target=dict(node=index, path=path)))
            clip['samplers'].append(dict(input=sampler_input, output=values, interpolation='LINEAR'))

        if k in (23, 28):
            root = len(nodes)
            scene.append(root)
            nodes.extend([dict(name=ident(rng), children=[root+1], translation=[0, 0, 0]),
                          dict(name=ident(rng), translation=[0, q(F(1, 8)), 0])])
            bind = [(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, dy, 0, 1) for dy in [0, F(-1, 8)]]
            doc['skins'] = [dict(skeleton=root, joints=[root, root+1], inverseBindMatrices=stream('MAT4', bind))]
            node['skin'] = 0
            attrs['JOINTS_0'] = stream('VEC4', [(0, 1, 0, 0)]*len(yy), 5123)
            attrs['WEIGHTS_0'] = stream('VEC4', [(65535-b, b, 0, 0) for b in blend], 5123, True)
            animate(root+1, 'translation', stream('VEC3', [(0, F(1, 8), 0), (0, F(5, 32), 0)]))
        if k in (24, 28):
            offsets = [(F(1, 64) if b >= 32768 else 0, 0, 0) for b in blend]
            prim['targets'] = [dict(POSITION=stream('VEC3', offsets, bounds=True))]
            doc['meshes'][node['mesh']]['weights'] = [0]
            animate(key['node'], 'weights', stream('SCALAR', [(0,), (1,)]))
        design.details['pose_vertex'] = yy.index(hi)
    doc['buffers'][0]['byteLength'] = len(buf)
    buf.extend(bytes(-len(buf) % 4))
    header = json.dumps(doc, separators=(',', ':')).encode()
    header += b' ' * (-len(header) % 4)
    with (folder/'fixture.mgb').open('wb') as f:
        f.write(pack('<4sIII4s', b'MGB\0', 1, 28+len(header)+len(buf), len(header), b'JSON'))
        f.write(header)
        f.write(pack('<I4s', len(buf), b'BIN\0'))
        f.write(buf)


def exact_model(first, second):
    # Ignore only external file naming / generator metadata. Check all streams, including unused ones.
    for name in ('nodes', 'meshes', 'materials', 'scenes', 'scene', 'skins', 'animations', 'images',
                 'textures', 'samplers', 'accessors', 'bufferViews', 'buffers'):
        require(first.doc.get(name) == second.doc.get(name), f'{name} changed on regeneration')
    require(first.payload == second.payload, 'binary payload changed on regeneration')


def topology(asset, prim):
    positions = [tuple(int(x*SCALE) for x in point) for point in asset.rows(prim['attributes']['POSITION'])]
    faces = triangles(asset, prim)
    edges = Counter()
    for face in faces:
        a, b, c = [positions[t] for t in face]
        u, v = [b[i]-a[i] for i in range(3)], [c[i]-a[i] for i in range(3)]
        require(any(u[i]*v[i-1] != u[i-1]*v[i] for i in range(3)), 'zero-area triangle')
        for p, q in [(a, b), (b, c), (c, a)]:
            edges[(p, q) if p < q else (q, p)] += 1
    vertices = len(set(positions))
    return dict(triangles=len(faces), welded_vertices=vertices, boundary=sum(n == 1 for n in edges.values()),
                nonmanifold=sum(n > 2 for n in edges.values()), euler=vertices-len(edges)+len(faces))


def edge_spectrum(asset):
    # Rigid placements preserve squared edge lengths; static formats can reorder faces and split seams.
    lengths = []
    for key in keys(asset):
        prim = primitive(asset, key)
        xyz = list(asset.rows(prim['attributes']['POSITION']))
        for a, b, c in triangles(asset, prim):
            for p, q in [(a, b), (b, c), (c, a)]:
                lengths.append(sum((x-y)**2 for x, y in zip(xyz[p], xyz[q])))
    return sorted(lengths)


def geometry(asset, design):
    k = design.case
    metrics = asset.audit()
    active = list(keys(asset))
    unique = {(asset.doc['nodes'][key['node']]['mesh'], key['primitive']): primitive(asset, key) for key in active}
    require(unique, 'no active surfaces')
    shapes = [topology(asset, prim) for prim in unique.values()]
    one = shapes[0]
    metrics.update(active_primitives=len(active), unique_primitives=len(unique), topology=shapes)
    if k != 2:
        require(all(not s['boundary'] and not s['nonmanifold'] for s in shapes), 'open or nonmanifold solid')
    if 'parts' in design.details and k not in (26, 27):
        require(len(active) == design.details['parts'], 'component count differs from design')
        materials = {prim['material'] for prim in unique.values()}
        require(len(materials) == design.details['materials'], 'lost material binding')
        for i in materials:
            require(0 <= i < len(asset.doc['materials']), 'material out of range')
    if k == 1:
        require(one == dict(triangles=12, welded_vertices=8, boundary=0, nonmanifold=0, euler=2), 'cube topology')
        vertices = set(asset.rows(next(iter(unique.values()))['attributes']['POSITION']))
        lengths = sorted(sum((x-y)**2 for x, y in zip(a, b)) for a in vertices for b in vertices if a < b)
        edge2 = design.details['side_m']**2
        for value, factor in zip(lengths, [1]*12+[2]*12+[3]*4, strict=True):
            require(abs(value-factor*edge2) <= F(1, 10**10), 'cube distance spectrum')
    elif k == 2:
        require(one['boundary'] == 4 and one['triangles'] == 2 and one['euler'] == 1, 'sheet closed or torn')
        root, a, b, c = set(asset.rows(next(iter(unique.values()))['attributes']['POSITION']))
        u, v, w = [[x-y for x, y in zip(p, root)] for p in (a, b, c)]
        require(sum(u[i]*(v[i-2]*w[i-1]-v[i-1]*w[i-2]) for i in range(3)) != 0, 'sheet still flat')
    elif k == 3:
        require(metrics['triangles'] <= 100, 'low-poly budget exceeded')
    elif k == 7:
        require(one['euler'] == 2-2*design.details['holes'] and not one['boundary'] and not one['nonmanifold'],
                'bracket through-hole topology')
    elif k in (8, 9, 10, 12):
        required_bores = {8: 1, 9: 3, 10: 3, 12: 1}[k]
        require(sum(s['euler'] == 0 for s in shapes) == required_bores, 'missing through bore')
    elif k in (26, 27):
        require(len(active) == design.details['instances'] and len(unique) == 2, 'instance isolation')
    return metrics


def verify_edit(before, after, key, selected, delta, case):
    """Compare logical attributes independently of accessor numbering and copy-on-write layout."""
    old, new = primitive(before, key), primitive(after, key)
    old_faces, new_faces = triangles(before, old), triangles(after, new)
    split = case == 28
    for field in ['materials', 'scenes', 'skins', 'animations', 'textures', 'images', 'samplers']:
        require(before.doc.get(field) == after.doc.get(field), 'modified '+field)
    for i, (a, b) in enumerate(zip(before.doc['nodes'], after.doc['nodes'], strict=True)):
        if i == key['node']:
            a, b = dict(a, mesh=0), dict(b, mesh=0)
        require(a == b, f'changed node {i}')
    checked = set()
    for other in keys(before):
        if other != key:
            a, b = primitive(before, other), primitive(after, other)
            require(a == b, 'rebound protected primitive')
            for stream in [a['indices'], *a['attributes'].values()]:
                if stream not in checked:
                    require(list(before.rows(stream)) == list(after.rows(stream)), 'changed protected data')
                    checked.add(stream)
    for clip in before.doc.get('animations', []):
        for sampler in clip['samplers']:
            for stream in [sampler['input'], sampler['output']]:
                require(list(before.rows(stream)) == list(after.rows(stream)), 'animation stream changed')
    for skin in before.doc.get('skins', []):
        inv = skin['inverseBindMatrices']
        require(list(before.rows(inv)) == list(after.rows(inv)), 'changed inverse bind matrices')
    require(old.get('material') == new.get('material'), 'material changed')
    n = before.doc['accessors'][old['attributes']['POSITION']]['count']
    if split:
        require(len(new_faces) == len(old_faces)+2 and sum(n in f for f in new_faces) == 3, 'face not split')
        remaining = Counter(old_faces)
        remaining.subtract([tuple(selected)])
        require(Counter(f for f in new_faces if n not in f) == remaining, 'outside faces changed')
        require('TEXCOORD_0' in old['attributes'] and 'WEIGHTS_0' in old['attributes'] and old.get('targets'),
                'input lacks required transfer streams')
    else:
        require(old_faces == new_faces, 'translation changed faces')
    attrs = []
    for block, (a, b) in enumerate(zip([old['attributes'], *old.get('targets', [])],
                                       [new['attributes'], *new.get('targets', [])], strict=True)):
        require(a.keys() == b.keys(), 'attribute set changed')
        for name in a:
            rows, result = list(before.rows(a[name])), list(after.rows(b[name]))
            require(len(result) == n+int(split), 'vertex count mismatch')
            attrs.append(f'{block}:{name}')
            if not split and block == 0 and name == 'POSITION':
                for i in selected:
                    change = [y-x for x, y in zip(rows[i], result[i])]
                    require(abs(sum(v*v for v in change)-sum(F(d, 1000)**2 for d in delta)) < F(1, 10**11),
                            'unexpected local displacement')
                    rows[i] = result[i]
            require(rows == result[:n], f'changed source values in block {block} {name}')
            if split and (name in ('POSITION', 'TEXCOORD_0')):
                expected = [F(x+y+2*z, 4) for x, y, z in zip(*(rows[i] for i in selected))]
                require(all(abs(x-y) < F(1, 10**10) for x, y in zip(result[n], expected)),
                        f'barycentric transfer mismatch: {block} {name}')
    if split:
        # Weight slots may be re-sorted. Compare the per-joint influence instead.
        def weight(asset, prim, index):
            streams = prim['attributes']
            joints = list(asset.rows(streams['JOINTS_0']))[index]
            weights = list(asset.rows(streams['WEIGHTS_0']))[index]
            return sum(w for j, w in zip(joints, weights) if j == 1)
        x, y, z = (weight(before, old, i) for i in selected)
        require(abs(4*weight(after, new, n)-x-y-2*z) <= 4, 'joint transfer')
    return dict(checked_attributes=attrs, protected_vertices=n if split else n-len(selected),
                vertices_added=int(split), faces_added=2*int(split))
