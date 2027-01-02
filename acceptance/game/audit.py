"""Read-only game fixture checks. No Mandrel code, floating point or renderer required."""
from collections import Counter
from fractions import Fraction as F
from hashlib import sha256
from itertools import product
from struct import unpack_from

import exact_json as json
from integer_oracle import decode
from mgb_oracle import COUNT, FIXED, SCALE, WIDTH, require


class Glb:
    def __init__(self, path):
        data = path.read_bytes()
        self.sha = sha256(data).hexdigest()
        magic, version, size, h, tag = unpack_from('<4sIII4s', data)
        require((magic, version, size, tag) == (b'glTF', 2, len(data), b'JSON'), f'{path}: header')
        length, tag = unpack_from('<I4s', data, 20+h)
        require(tag == b'BIN\0' and 28+h+length == size, f'{path}: payload')
        self.doc = json.loads(data[20:20+h])
        self.payload = memoryview(data)[28+h:]

    def rows(self, index):
        a = self.doc['accessors'][index]
        v = self.doc['bufferViews'][a['bufferView']]
        start = v.get('byteOffset', 0)+a.get('byteOffset', 0)
        width = (4 if a['componentType'] == 5126 else WIDTH[a['componentType']])*COUNT[a['type']]
        stride = v.get('byteStride', width)
        for i in range(start, start+stride*a['count'], stride):
            yield self.payload[i:i+width]


def image_bytes(asset):
    for image in asset.doc.get('images', []):
        v = asset.doc['bufferViews'][image['bufferView']]
        start = v.get('byteOffset', 0)
        yield asset.payload[start:start+v['byteLength']]


def meshes(doc):
    return {i: n['mesh'] for i, n in enumerate(doc['nodes']) if 'mesh' in n}


def prim(doc, node):
    return doc['meshes'][doc['nodes'][node]['mesh']]['primitives'][0]


def check_design(case, asset):
    doc = asset.doc
    ids = {n['name']: i for i, n in enumerate(doc['nodes'])}
    require(len(ids) == len(doc['nodes']), 'duplicate node names')
    primitives = [p for m in doc['meshes'] for p in m['primitives']]
    require(all({'POSITION', 'NORMAL', 'TANGENT', 'TEXCOORD_0'} <= p['attributes'].keys()
                for p in primitives), 'native attribute loss')
    channels = set()
    for clip in doc.get('animations', []):
        for ch in clip['channels']:
            target = ch['target']
            channels.add((doc['nodes'][target['node']]['name'], target['path']))
            output = clip['samplers'][ch['sampler']]['output']
            require(len(set(asset.rows(output))) > 1, f'constant channel {target}')

    def shared(suffix, count):
        group = [n for n in doc['nodes'] if n['name'].endswith(suffix)]
        require(len(group) == count and len({n['mesh'] for n in group}) == 1, f'not shared: {suffix}')
        require(len({tuple(n['matrix'][12:15]) for n in group}) == count, f'coincident {suffix}')

    if case == 'A':
        shared('.washer', 6)
        for side in ('left', 'right'):
            require((side+'Shaft', 'rotation') in channels, 'missing shaft movement')
            require(ids[side+'Bearing'] in doc['nodes'][ids[side+'Stand']]['children'] and
                    ids[side+'Stand'] in doc['nodes'][ids['bed']]['children'], 'assembly hierarchy')
        pos = doc['accessors'][prim(doc, ids['bed'])['attributes']['POSITION']]
        require(abs((pos['max'][0]-pos['min'][0])*1000-F(2081, 8)) < F(1, 10**9), 'bed width, mm')
    elif case == 'B':
        shared('.tire', 4)
        require(('hinge', 'rotation') in channels and ids['door'] in doc['nodes'][ids['hinge']]['children'],
                'unarticulated door')
        glass = doc['materials'][prim(doc, ids['canopy'])['material']]
        require(glass['alphaMode'] == 'BLEND' and glass['pbrMetallicRoughness']['baseColorFactor'][3] == F(3, 8),
                'incorrect glazing')
        for name in ('beam0', 'beam1'):
            require(all(doc['materials'][prim(doc, ids[name])['material']]['emissiveFactor']), 'unlit beam')
    elif case == 'D':
        shared('.desk', 18)
        require(len(meshes(doc)) >= 100 and {'partition-1_1', 'partition1_1', 'lintel1', 'lintel-1'} <= ids.keys(),
                'missing rooms')
        require(len({sha256(b).digest() for b in image_bytes(asset)}) == 2, 'interior texture count')
        require(all(unpack_from('>IIBB', raw, 16) == (64, 64, 16, 2) for raw in image_bytes(asset)),
                'expected RGB16 swatches')
        require(all(doc['samplers'][t['sampler']][axis] == 10497
                    for t in doc['textures'] for axis in ('wrapS', 'wrapT')), 'repeat sampler lost')
        used = {doc['materials'][p['material']]['pbrMetallicRoughness'].get('baseColorTexture', {}).get('index')
                for p in primitives}
        require({0, 1} <= used, 'unbound texture')
    else:
        require(all('JOINTS_0' in p['attributes'] and 'WEIGHTS_0' in p['attributes'] for p in primitives),
                'unweighted mesh')
        require(all(doc['nodes'][i]['skin'] == 0 for i in meshes(doc)), 'wrong skin binding')
        skin = doc['skins'][0]
        # All authored bind transforms are pure translations in model space.
        origins = {skin['skeleton']: (0, 0, 0)}
        for i, matrix in zip(skin['joints'], asset.rows(skin['inverseBindMatrices']), strict=True):
            joint = doc['nodes'][i]
            origin = tuple(a+b for a, b in zip(origins[i], joint['translation'], strict=True))
            for child in joint.get('children', []):
                origins[child] = origin
            require(matrix == (1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, *(-x for x in origin), 1),
                    f'wrong inverse bind for {joint["name"]}')
        if case == 'C':
            require({('coat', 'weights'), ('elbowR', 'rotation')} <= channels, 'no garment or arm animation')
            garment = prim(doc, ids['coat'])
            require(any(any(row) for row in asset.rows(garment['targets'][0]['POSITION'])), 'empty morph')
            require(len({p['material'] for p in primitives}) >= 6, 'missing apparel materials')
        else:
            for joint in ['brush', 'hockL', 'hockR', 'carpusL', 'carpusR']:
                require((joint, 'rotation') in channels and ids[joint] in skin['joints'], f'inactive {joint}')
            require(all('foot'+leg+side in ids for side in 'LR' for leg in ('Fore', 'Hind')), 'missing feet')


def check_edit(before, after, key, material):
    # Material edits must not touch the original vertex payload or disturb other bindings.
    require(before.payload == after.payload, 'material edit changed binary data')
    a, b = before.doc, after.doc
    node = key['node']
    original = meshes(a)[node]
    split = list(meshes(a).values()).count(original) > 1
    require((meshes(b)[node] != original) == split, 'wrong instance split')
    require(prim(a, node)['material'] != material, 'edit does not change material')
    for field in ('scene', 'scenes', 'animations', 'skins', 'materials', 'textures', 'images', 'samplers',
                  'accessors', 'bufferViews'):
        require(a.get(field) == b.get(field), f'material edit changed {field}')
    for i, (old, new) in enumerate(zip(a['nodes'], b['nodes'], strict=True)):
        if i != node:
            require(old == new, f'disturbed node {i}')
        else:
            require(dict(old, mesh=new['mesh']) == new, f'disturbed transform {i}')
        if 'mesh' in old:
            expected = dict(prim(a, i), material=material) if i == node else prim(a, i)
            require(expected == prim(b, i), f'wrong material or stream binding on {i}')
    return split


def binary32(word):
    """Exact numerator over 2^128 of a finite, Q-representable glTF component."""
    exponent, fraction = (word >> 23) & 255, word & 0x7fffff
    require(exponent < 255 and word != 0x80000000, 'nonfinite or negative zero')
    significand = fraction + ((1 << 23) if exponent else 0)
    shift = max(1, exponent)-22
    if shift < 0:
        require(not significand % (1 << -shift), 'component below Q resolution')
        value = significand >> -shift
    else:
        value = significand << shift
    return -value if word >> 31 else value


def decoded_q(value):
    """Reconstruct Q127.128 from JSON text, rounding half away from zero.

    A shortest round-tripping decimal such as 0.008 isn't itself dyadic.
    Require the exact same signed numerator, not a decimal tolerance.
    """
    if isinstance(value, F):
        n, rem = divmod(abs(value.numerator)*SCALE, value.denominator)
        magnitude = n + (2*rem >= value.denominator)
        return F(-magnitude if value < 0 else magnitude, SCALE)
    if isinstance(value, list):
        return [decoded_q(x) for x in value]
    if isinstance(value, dict):
        return {k: decoded_q(v) for k, v in value.items()}
    return value


def check_precision(source, glb, report):
    for key in ('scene', 'scenes', 'nodes', 'meshes', 'materials', 'textures', 'samplers', 'skins', 'animations'):
        require(source.doc.get(key) == decoded_q(glb.doc.get(key)), f'GLB changed {key}')
    require(list(image_bytes(source)) == list(image_bytes(glb)), 'GLB image mismatch')
    positions = {p['attributes']['POSITION'] for m in source.doc['meshes'] for p in m['primitives']}
    times = {s['input'] for a in source.doc.get('animations', []) for s in a['samplers']}
    outputs = {s['output'] for a in source.doc.get('animations', []) for s in a['samplers']}
    count = rounded = 0
    errors = []
    for i, (src, dst) in enumerate(zip(source.doc['accessors'], glb.doc['accessors'], strict=True)):
        continuous = src['componentType'] == FIXED
        require(dst['componentType'] == (5126 if continuous else src['componentType']) and
                all(src.get(k) == dst.get(k) for k in ('count', 'type', 'normalized')), f'accessor {i} layout')
        worst = 0
        for row, raw in zip(source.rows(i), glb.rows(i), strict=True):
            for k, x in enumerate(row):
                if not continuous:
                    width = WIDTH[src['componentType']]
                    require(int.from_bytes(raw[k*width:(k+1)*width], 'little') == x, f'integer stream {i}')
                    continue
                n = x.numerator << (129-x.denominator.bit_length())
                actual = binary32(unpack_from('<I', raw, 4*k)[0])
                # Round each Q numerator to 24 significant bits, ties to even.
                step = 1 << max(0, abs(n).bit_length()-24)
                quotient, rem = divmod(n, step)
                expected = (quotient + int(2*rem > step or (2*rem == step and quotient % 2))) * step
                require(actual == expected, f'accessor {i} component {k}: {actual} != {expected}')
                worst = max(worst, abs(actual-n))
                count += 1
                rounded += actual != n
        errors.append(worst)
    require(report['components'] == count and report['rounded'] == rounded and
            int(report['max_error_numerator']) == max(errors), 'precision report disagrees with payload')
    for field, ids in [('max_local_position_m', positions), ('max_animation_time_s', times),
                       ('max_animation_output_component', outputs)]:
        require(decoded_q(report[field])*SCALE == max((errors[i] for i in ids), default=0), f'precision: {field}')
    return dict(components=count, rounded=rounded, worst_q128=max(errors),
                max_position_nm=report['max_local_position_m']*10**9,
                max_time_ns=report['max_animation_time_s']*10**9)


def check_budget(asset, report):
    doc = asset.doc
    uses = Counter(meshes(doc).values())
    streams, primitives = doc['accessors'], [(p, n) for m, n in uses.items() for p in doc['meshes'][m]['primitives']]
    positions = {p['attributes']['POSITION'] for p, _ in primitives}
    weights = {p['attributes']['WEIGHTS_0'] for p, _ in primitives if 'WEIGHTS_0' in p['attributes']}
    rows = (row for w in weights for row in asset.rows(w))
    if isinstance(asset, Glb):
        # These native fixtures pack normalized weights as four little-endian u16s.
        require(all(streams[w]['componentType'] == 5123 and streams[w]['normalized'] for w in weights),
                'wrong weight encoding')
        rows = (unpack_from('<4H', row) for row in rows)
    maximum = max((sum(x > 0 for x in row) for row in rows), default=0)
    require(not weights or maximum >= 2, 'no blended weights')
    dimensions = [unpack_from('>II', raw, 16) for raw in image_bytes(asset)]
    expected = dict(triangles=sum(streams[p['indices']]['count']*n//3 for p, n in primitives),
                    vertices=sum(streams[p['attributes']['POSITION']]['count']*n for p, n in primitives),
                    unique_triangles=sum(streams[p['indices']]['count']//3 for p, _ in primitives),
                    unique_vertices=sum(streams[i]['count'] for i in positions),
                    instances=sum(uses.values()), draw_calls=sum(n for _, n in primitives), submeshes=len(primitives),
                    material_slots=len(doc['materials']), textures=len(doc.get('textures', [])),
                    max_texture_width=max((w for w, _ in dimensions), default=0),
                    max_texture_height=max((h for _, h in dimensions), default=0),
                    bones=len({j for s in doc.get('skins', []) for j in s['joints']}),
                    max_influences_per_vertex=maximum,
                    morph_targets=sum(len(doc['meshes'][m]['primitives'][0].get('targets', [])) for m in uses))
    expected['max_texture_dimension'] = max(expected['max_texture_width'], expected['max_texture_height'])
    metrics = report['metrics']
    require(report['passed'] and not report['violations'], 'unexpected runtime budget violation')
    for name, count in expected.items():
        require(metrics[name] == count, f'budget {name}: {metrics[name]} != {count}')
    require(metrics['gpu_bytes'] == sum(report['gpu_breakdown'].values()) > 0, 'GPU byte accounting')
    return metrics


def check_runtime(packed, standalone, report, limits):
    """Compute v1 payload and per-scene draws independently for these indexed native fixtures."""
    scenes = []
    for scene, glb in enumerate(standalone):
        doc = glb.doc
        drawn = sum(doc['accessors'][prim(doc, i)['indices']]['count']//3 for i in meshes(doc))
        scenes.append(dict(scene=scene, instances=len(meshes(doc)), drawn_triangles=drawn))
    require(report['passed'] and not report['violations'] and report['roots'] == 1 and report['scenes'] == scenes,
            'incorrect per-scene draws or prefab expansion')
    doc = packed.doc
    vertices = indices = geometry = primitives = morphs = 0
    for mesh in doc['meshes']:
        for p in mesh['primitives']:
            attrs = p['attributes']
            n = doc['accessors'][attrs['POSITION']]['count']
            count = doc['accessors'][p['indices']]['count']
            targets = p.get('targets', [])
            # Decoded vertex 68 B, four joint/weight pairs 32 B, float3 per morph channel,
            # uint32 indices and a 12 B subset. Shared accessors do not merge decoded primitives.
            geometry += n*(68+32*('JOINTS_0' in attrs)+12*sum(map(len, targets))) + 4*count + 12
            vertices += n
            indices += count
            primitives += 1
            morphs += len(targets)
    images = len(doc.get('images', []))
    require((report['meshes'], report['primitives'], report['morph_targets'], report['textures']) ==
            (len(doc['meshes']), primitives, morphs, images), 'decoded resource counts')
    metrics = dict(max_vertices=vertices, max_triangles=indices//3, max_nodes=len(doc['nodes']),
                   max_instances=max(s['instances'] for s in scenes),
                   max_drawn_triangles=max(s['drawn_triangles'] for s in scenes),
                   max_texture_bytes=images*64*64*16, max_geometry_bytes=geometry)
    require(report['metrics'] == metrics and all(v <= limits[k] for k, v in metrics.items()),
            f'decoded budget mismatch: expected {metrics}, got {report["metrics"]}')
    return metrics


def matrix_q(obj):
    """Column-major glTF local transform, converted to integer Q numerators."""
    if 'matrix' in obj:
        return [int(decoded_q(v)*SCALE) for v in obj['matrix']]
    x, y, z, w = obj.get('rotation', [0, 0, 0, 1])
    require(abs(x*x+y*y+z*z+w*w-1) < F(1, 10**24), 'non-unit local rotation')
    columns = [(1-2*(y*y+z*z), 2*(x*y+z*w), 2*(x*z-y*w), 0),
               (2*(x*y-z*w), 1-2*(x*x+z*z), 2*(y*z+x*w), 0),
               (2*(x*z+y*w), 2*(y*z-x*w), 1-2*(x*x+y*y), 0)]
    matrix = [v*s for col, s in zip(columns, obj.get('scale', [1]*3), strict=True) for v in col]
    matrix.extend([*obj.get('translation', [0]*3), 1])
    return [int(decoded_q(v)*SCALE) for v in matrix]


def transform(chain, xyz):
    for m in chain:
        xyz = [((m[j]*xyz[0]+m[j+4]*xyz[1]+m[j+8]*xyz[2]) >> 128)+m[j+12] for j in range(3)]
    return xyz


def attachment_node(glb, node):
    """A single rigid influence follows that joint; blended meshes are rest proxies."""
    doc = glb.doc
    if 'skin' not in doc['nodes'][node]:
        return node
    p = prim(doc, node)
    attrs = p['attributes']
    used = {int.from_bytes(row, 'little') for row in glb.rows(p['indices'])}
    joints = set()
    require(doc['accessors'][attrs['JOINTS_0']]['componentType'] == 5121, 'expected u8 joint palette')
    for i, (ids, weights) in enumerate(zip(glb.rows(attrs['JOINTS_0']), glb.rows(attrs['WEIGHTS_0']), strict=True)):
        if i in used:
            joints.update(j for j, w in zip(ids, unpack_from('<4H', weights), strict=True) if w)
            if len(joints) > 1:
                return node
    return doc['skins'][doc['nodes'][node]['skin']]['joints'][joints.pop()]


def check_boxes(glb, collision, metrics, locals_):
    doc = glb.doc
    nodes = doc['nodes']
    parents = {child: i for i, n in enumerate(nodes) for child in n.get('children', [])}
    boxes = collision['colliders']
    require(collision['units'] == 'm' and collision['space'] == 'world' and
            collision['source_triangles'] == metrics['triangles'], 'collider units or triangle count')
    require(len(boxes) == len(meshes(doc)) and {b['node']: b['mesh'] for b in boxes} == meshes(doc),
            'missing or mismatched instance collider')
    def chain(node):
        while node is not None:
            yield matrix_q(nodes[node])
            node = parents.get(node)

    require(len({b['name'] for b in locals_}) == len(boxes), 'missing or duplicate local box names')
    worst = rigid = 0
    for box, local in zip(boxes, locals_, strict=True):
        i = box['node']
        p = prim(doc, i)
        require(box['kind'] == 'box' and box['source_triangles'] == doc['accessors'][p['indices']]['count']//3,
                f'node {i}: invalid collision source')
        frame = list(chain(i))
        lo, hi = [1 << 255]*3, [-(1 << 255)]*3
        for raw in glb.rows(p['attributes']['POSITION']):
            xyz = [binary32(x) for x in unpack_from('<III', raw)]
            xyz = transform(frame, xyz)
            for j, x in enumerate(xyz):
                lo[j], hi[j] = min(lo[j], x), max(hi[j], x)
        # Only skinned bounds include a binary32 inverse-bind translation;
        # every authored joint offset is below 2 m (half-ULP < 60 nm).
        tolerance = F(60, 10**9) if 'skin' in nodes[i] else F(1, 10**24)
        for a, b, x, y in zip(box['min_m'], box['max_m'], lo, hi, strict=True):
            require(a < b and abs(a-F(x, SCALE)) <= tolerance and abs(b-F(y, SCALE)) <= tolerance,
                    f'node {i}: box [{a}, {b}] disagrees with world extrema')
        anchor = attachment_node(glb, i)
        rigid += anchor != i
        require(local['node'] == anchor and local['type'] == 'box' and all(x > 0 for x in local['half_extents']),
                f'node {i}: wrong local collider binding')
        # Compare the entire corner set, not just an enclosing world AABB: an
        # incorrect orientation can give identical extents on a symmetric box.
        attachment = [matrix_q(local), *chain(anchor)]
        extents = [int(decoded_q(v)*SCALE) for v in local['half_extents']]
        corners = set()
        for signs in product((-1, 1), repeat=3):
            point = transform(attachment, [s*v for s, v in zip(signs, extents, strict=True)])
            world = [F(x, SCALE) for x in point]
            nearest = tuple(min((a, b), key=lambda v: abs(v-x)) for a, b, x in
                            zip(box['min_m'], box['max_m'], world, strict=True))
            corners.add(nearest)
            worst = max(worst, *(abs(x-y) for x, y in zip(nearest, world, strict=True)))
        require(len(corners) == 8 and worst < F(1, 10**24), f'node {i}: local box corner drift {worst} m')
    return dict(count=len(boxes), max_error_m=collision['max_error_m'], joint_bound=rigid,
                max_corner_error_m=worst)


def check_lod(source, lod, level, original):
    for key in ('nodes', 'scenes', 'scene', 'animations', 'skins', 'materials', 'textures', 'samplers'):
        require(source.doc.get(key) == lod.doc.get(key), f'LOD changed {key}')
    require(list(image_bytes(source)) == list(image_bytes(lod)), 'LOD texture corruption')
    tracks = {s[k] for a in source.doc.get('animations', []) for s in a['samplers'] for k in ('input', 'output')}
    tracks.update(s['inverseBindMatrices'] for s in source.doc.get('skins', []))
    for i in tracks:
        require(list(source.rows(i)) == list(lod.rows(i)), f'LOD changed animation/bind data {i}')
    faces = removed = 0
    for i, (m, coarse) in enumerate(zip(source.doc['meshes'], lod.doc['meshes'], strict=True)):
        require(m.get('weights') == coarse.get('weights') and m.get('extras') == coarse.get('extras'),
                f'mesh {i}: LOD morph metadata')
        for p, q in zip(m['primitives'], coarse['primitives'], strict=True):
            require(p['material'] == q['material'], f'mesh {i}: LOD material')
            faces += lod.doc['accessors'][q['indices']]['count']//3
            original_rows, surviving_rows = [], []
            for attrs, kept in zip([p['attributes'], *p.get('targets', [])],
                                   [q['attributes'], *q.get('targets', [])], strict=True):
                require(attrs.keys() == kept.keys(), f'mesh {i}: LOD attribute loss')
                for name, index in attrs.items():
                    a, b = source.doc['accessors'][index], lod.doc['accessors'][kept[name]]
                    require(all(a.get(k) == b.get(k) for k in ('componentType', 'type', 'normalized')),
                            f'mesh {i}: LOD encoding {name}')
                    original_rows.append(source.rows(index))
                    surviving_rows.append(lod.rows(kept[name]))
            # Match complete rows together: checking sets per attribute would miss index shuffles.
            prior = zip(*original_rows, strict=True)
            for survivor in zip(*surviving_rows, strict=True):
                require(survivor in prior, f'mesh {i}: LOD fabricated or mismatched row')
            removed += (source.doc['accessors'][p['attributes']['POSITION']]['count'] -
                        lod.doc['accessors'][q['attributes']['POSITION']]['count'])
    require(0 < faces < original and faces == level['triangles'], 'no reduction or wrong LOD count')
    require(removed > 0 and removed == level['attributes']['removed_vertex_rows'], 'LOD vertex accounting')
    require(level['target_reached'] == (faces <= level['target_triangles']), 'LOD target status')
    require(level['geometry_bytes'] > 0 and level['geometric_error_m'] > 0, 'LOD bytes or measured error missing')
    require(level['target_triangles'] == (original+1)//2, 'not a half-ratio target')
    for field in ('mean_geometric_error_m', 'silhouette_deviation_m'):
        require(0 <= level[field] <= level['geometric_error_m'], f'inconsistent LOD {field}')
    require(level['pose_samples'] and level['pose_error_m'] >= 0, 'missing LOD pose measurements')
    if source.doc.get('animations'):
        require(any(s.get('animation') == 0 for s in level['pose_samples']), 'missing animated LOD samples')
    if not level['target_reached']:
        require(level['stop_reason'] and level['rejections'], 'missing simplification stop diagnostics')
    return {k: level[k] for k in ('target_triangles', 'triangles', 'target_reached', 'geometry_bytes',
            'geometric_error_m', 'mean_geometric_error_m', 'silhouette_deviation_m', 'pose_error_m',
            'pose_samples', 'attribute_changes', 'rejections', 'stop_reason') if k in level}


def same_stream(reference, a, packed, b):
    left, right = reference.doc['accessors'][a], packed.doc['accessors'][b]
    require(all(left.get(k) == right.get(k) for k in ('componentType', 'count', 'type', 'normalized')) and
            all(x == y for x, y in zip(reference.rows(a), packed.rows(b), strict=True)),
            f'packed accessor {b} differs from reference {a}')


def check_mesh(lod, old, packed, new):
    a, b = lod.doc['meshes'][old], packed.doc['meshes'][new]
    require(dict(a, primitives=b['primitives']) == b, f'LOD mesh {old}: metadata changed')
    for p, q in zip(a['primitives'], b['primitives'], strict=True):
        require(p.keys() == q.keys() and all(p[k] == q[k] for k in p.keys()-{'indices', 'attributes', 'targets'}),
                f'LOD mesh {old}: changed material or topology mode')
        # Reusing an unchanged mesh may preserve wider indices than the standalone compact file.
        require(all(int.from_bytes(i, 'little') == int.from_bytes(j, 'little') for i, j in
                    zip(lod.rows(p['indices']), packed.rows(q['indices']), strict=True)),
                f'LOD mesh {old}: triangle indices changed')
        for src, dst in zip([p['attributes'], *p.get('targets', [])],
                            [q['attributes'], *q.get('targets', [])], strict=True):
            require(src.keys() == dst.keys(), f'LOD mesh {old}: lost attribute or morph')
            for key, accessor in src.items():
                same_stream(lod, accessor, packed, dst[key])


def check_packed(base, lod, packed):
    """Match each scene to its independently exported GLB, allowing index relocation."""
    src, dst = base.doc, packed.doc
    require(dst['scene'] == 0 and len(dst['scenes']) == 2 and dst['scenes'][0] == src['scenes'][0],
            'wrong default scene')
    for key in ('materials', 'textures', 'samplers', 'extensionsUsed', 'extensionsRequired'):
        require(src.get(key) == dst.get(key), f'packing changed {key}')
    require(list(image_bytes(base)) == list(image_bytes(packed)), 'packed image mismatch')
    for key in ('nodes', 'meshes', 'skins'):
        original = src.get(key, [])
        require(dst.get(key, [])[:len(original)] == original, f'packing changed base {key}')
    for i in range(len(src['accessors'])):
        same_stream(base, i, packed, i)

    # Resolve corresponding nodes by tree position, not names (which may be repeated).
    mapping, mesh_map, skin_map = {}, {}, {}
    stack = list(zip(lod.doc['scenes'][0]['nodes'], dst['scenes'][1]['nodes'], strict=True))
    while stack:
        i, j = stack.pop()
        require(i not in mapping, f'LOD duplicate node {i}')
        mapping[i] = j
        a, b = lod.doc['nodes'][i], dst['nodes'][j]
        require(a.keys() == b.keys() and all(a[k] == b[k] for k in a.keys()-{'children', 'mesh', 'skin'}),
                f'LOD node {i}: changed TRS, weights or identity')
        stack.extend(zip(a.get('children', []), b.get('children', []), strict=True))
        for key, remap in [('mesh', mesh_map), ('skin', skin_map)]:
            if key in a:
                require(remap.setdefault(a[key], b[key]) == b[key], f'LOD node {i}: lost {key} sharing')
    for key, remap in [('nodes', mapping), ('meshes', mesh_map), ('skins', skin_map)]:
        original = set(range(len(src.get(key, []))))
        relocated = set(remap.values())
        require(original == remap.keys() and len(relocated) == len(original) and
                original | relocated == set(range(len(dst.get(key, [])))), f'packed {key} coverage')
    for i, j in mesh_map.items():
        check_mesh(lod, i, packed, j)
    for i, j in skin_map.items():
        s = src['skins'][i]
        require(dst['skins'][j] == dict(s, skeleton=mapping[s['skeleton']], joints=[mapping[k] for k in s['joints']]),
                f'LOD skin {i}: joint or inverse bind changed')
    for a, b in zip(src.get('animations', []), dst.get('animations', []), strict=True):
        require(dict(a, channels=b['channels']) == b, 'animation sampler changed')
        expected = list(a['channels'])
        for channel in a['channels']:
            target = channel['target']
            node = target['node']
            if node != mapping[node]:
                expected.append(dict(channel, target=dict(target, node=mapping[node])))
        order = lambda c: (c['target']['node'], c['target']['path'])
        require(sorted(expected, key=order) == sorted(b['channels'], key=order), 'LOD animation targets changed')
    return mapping


def fingerprint(data):
    value = 14695981039346656037
    for x in data:
        value = (value ^ x)*1099511628211 & ((1 << 64)-1)
    return f'{value:016x}'


def check_readback(folder, spec, result):
    adapter = result['adapter']
    require(adapter['requested'] == adapter['actual'] == 'hardware' and adapter['name'] and
            adapter['vendor_id'] and adapter['device_id'], 'missing physical adapter evidence')
    require(result['parts'] == spec['keys'] and result['order'] == ['clay', 'silhouette', 'depth', 'part_id'],
            'wrong diagnostic channels or scene')
    png = (folder/spec['sheet']).read_bytes()
    size, rgba = decode(png)
    w, h = spec['size']
    require(size == [2*w, 2*h] and fingerprint(rgba) == result['readback_fingerprint'],
            'PNG does not reproduce the four GPU readback planes')
    pixels = memoryview(rgba).cast('I')
    coverage = 0
    ids, depths = set(), set()
    for y in range(h):
        for i in range(y*2*w, y*2*w+w):
            mask = pixels[i+w]
            depth, part = pixels[i+2*w*h], pixels[i+2*w*h+w]
            if not mask:
                require(pixels[i] == depth == part == 0, 'uncovered GPU sample has data')
                continue
            require(mask == 0xffffffff and depth >> 24 == part >> 24 == 255 and
                    1 <= (part & 0xffffff) <= len(spec['keys']), 'bad GPU coverage/depth/part')
            coverage += 1
            ids.add(part & 0xffffff)
            depths.add(depth & 255)
    require(0 < coverage == result['coverage'] < w*h and len(depths) > 1 and len(ids) > 1,
            'blank or inconsistent GPU diagnostics')
    return dict(path=spec['sheet'], png_sha256=sha256(png).hexdigest(), rgba_sha256=sha256(rgba).hexdigest(),
                coverage=coverage, visible_parts=len(ids), depth_codes=len(depths),
                draw_fingerprint=result['draw_fingerprint'], readback_fingerprint=result['readback_fingerprint'])
