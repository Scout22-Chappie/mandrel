"""Independent glTF reference for the five game projects, evaluated in binary64.

This is the exchange boundary: inputs are the actual binary32 GLB streams, not
unrounded MGB rows. The game audit separately checks the Q-to-GLB conversion.
"""
from bisect import bisect_right
from itertools import product
from math import acos, hypot, sin
from struct import Struct

from audit import Glb
from mgb_oracle import COUNT, require


# u = binary32 unit roundoff (round to nearest). Four terms per dot, up to
# six hierarchy edges in these projects, plus TRS/quaternion decomposition on
# evaluateScene. Allow 96u for transforms, another 32u for weighted sums,
# morphs and bounds. A one-metre floor covers cancellation near the origin.
# IDs, times, inverse binds, topology and counts compare exactly.
TOLERANCES = dict(unit_roundoff=2**-24, scale='max(1, abs(reference component))',
                  units='metres for positions/translations; unitless for basis, weights and PBR',
                  basis='binary32 TRS interpolation/decomposition + six 4-term hierarchy products; '
                        'bounds include morph and four-influence skinning',
                  multiples=dict(world=96, prefab_matrix=96, roots=96, minimum=128, maximum=128,
                                 world_vertices=128, studio_m=128, half_extents=2, weights=8,
                                 base_color=2, emission=2, metallic=2, roughness=2),
                  otherwise='exact')
TIMES = (0, 0.0625, 0.5, 1, 2)


class Comparison:
    def __init__(self):
        self.errors = {}

    def check(self, expected, measured, path, field=''):
        if isinstance(expected, dict):
            if expected.keys() != measured.keys():
                raise ValueError(f'{path}: fields {expected.keys() ^ measured.keys()}')
            for key, value in expected.items():
                self.check(value, measured[key], f'{path}.{key}', key)
        elif isinstance(expected, list):
            require(len(expected) == len(measured), f'{path}: length {len(measured)} != {len(expected)}')
            for i, (a, b) in enumerate(zip(expected, measured)):
                self.check(a, b, f'{path}[{i}]', field)
        elif field in TOLERANCES['multiples']:
            error = abs(expected - measured)
            limit = TOLERANCES['multiples'][field] * TOLERANCES['unit_roundoff'] * max(1, abs(expected))
            require(error <= limit, f'{path}: {measured} != {expected}, error {error} > {limit}')
            stat = self.errors.setdefault(field, dict(components=0, max_abs=0))
            stat['components'] += 1
            if error > stat['max_abs']:
                stat.update(max_abs=error, path=path, reference=expected, measured=measured, limit=limit)
        else:
            require(measured == expected, f'{path}: {measured!r} != {expected!r}')


def transform(node):
    if 'matrix' in node:
        return list(map(float, node['matrix']))
    x, y, z, w = map(float, node.get('rotation', (0, 0, 0, 1)))
    k = 2 / (x*x + y*y + z*z + w*w)
    a, b, c = map(float, node.get('scale', (1, 1, 1)))
    return [a*(1-k*(y*y+z*z)), a*k*(x*y+w*z), a*k*(x*z-w*y), 0,
            b*k*(x*y-w*z), b*(1-k*(x*x+z*z)), b*k*(y*z+w*x), 0,
            c*k*(x*z+w*y), c*k*(y*z-w*x), c*(1-k*(x*x+y*y)), 0,
            *map(float, node.get('translation', (0, 0, 0))), 1]


def mul(a, b):
    return [sum(a[r+4*k]*b[k+c] for k in range(4)) for c in range(0, 16, 4) for r in range(4)]


def point(m, v):
    x, y, z = v
    return [x*m[i] + y*m[i+4] + z*m[i+8] + m[i+12] for i in range(3)]


def bounds(points):
    first = next(points)
    lo, hi = list(first), list(first)
    for p in points:
        for i in range(3):
            if p[i] < lo[i]:
                lo[i] = p[i]
            if p[i] > hi[i]:
                hi[i] = p[i]
    return lo, hi


def interpolate(times, keys, t, rotation, mode):
    require(mode in ('LINEAR', 'STEP'), f'unexpected fixture interpolation {mode}')
    i = bisect_right(times, t) - 1
    if i < 0:
        return keys[0]
    if i == len(keys)-1 or times[i] == t or mode == 'STEP':
        return keys[i]
    a, b = keys[i:i+2]
    u = (t-times[i]) / (times[i+1]-times[i])
    left, right = 1-u, u
    if rotation:
        # Shortest-arc spherical interpolation of unit quaternions.
        na, nb = hypot(*a), hypot(*b)
        a = [x/na for x in a]
        b = [x/nb for x in b]
        dot = sum(x*y for x, y in zip(a, b))
        if dot < 0:
            b = [-x for x in b]
        if abs(dot) < 1:
            theta = acos(abs(dot))
            left, right = sin(left*theta)/sin(theta), sin(right*theta)/sin(theta)
    return [left*x+right*y for x, y in zip(a, b)]


def material(m):
    pbr = m.get('pbrMetallicRoughness', {})
    slots = [pbr.get('baseColorTexture'), pbr.get('metallicRoughnessTexture'), m.get('normalTexture'),
             m.get('occlusionTexture'), m.get('emissiveTexture')]
    return dict(base_color=list(map(float, pbr.get('baseColorFactor', [1]*4))),
                emission=list(map(float, m.get('emissiveFactor', [0]*3))),
                metallic=float(pbr.get('metallicFactor', 1)), roughness=float(pbr.get('roughnessFactor', 1)),
                alpha_mode=m.get('alphaMode', 'OPAQUE'), double_sided=m.get('doubleSided', False),
                textures=[s['index'] if s else None for s in slots])


class Scene:
    def __init__(self, path, sidecar):
        self.path = path
        self.glb = Glb(path)
        self.doc = self.glb.doc
        self.sidecar = sidecar
        self.roots = [transform(x) for x in sidecar.get('instances', [{}])]
        self.levels = [dict(scene=sidecar.get('scene', self.doc['scene']), distance=0), *sidecar['lods']]
        self.streams = {}
        self.boxes = {}
        self.skins = [dict(joints=s['joints'], skeleton=s.get('skeleton'),
                           inverse_bind=self.rows(s['inverseBindMatrices'])) for s in self.doc.get('skins', [])]
        self.clips = [self.clip(a) for a in self.doc.get('animations', [])]
        self.meshes = [[self.primitive(p) for p in m['primitives']] for m in self.doc['meshes']]
        self.materials = [material(m) for m in self.doc['materials']]
        self.parents = {child: i for i, n in enumerate(self.doc['nodes']) for child in n.get('children', [])}

    def rows(self, index):
        if index not in self.streams:
            acc = self.doc['accessors'][index]
            component = acc['componentType']
            fmt = Struct('<' + COUNT[acc['type']] * {5121: 'B', 5123: 'H', 5125: 'I', 5126: 'f'}[component])
            values = [list(fmt.unpack(raw)) for raw in self.glb.rows(index)]
            if acc.get('normalized'):
                maximum = {5121: 255, 5123: 65535}[component]
                values = [[x/maximum for x in row] for row in values]
            self.streams[index] = values
        return self.streams[index]

    def primitive(self, p):
        attrs = p['attributes']
        streams = self.doc['accessors']
        return dict(material=p.get('material'), vertices=streams[attrs['POSITION']]['count'],
                    triangles=streams[p['indices']]['count']//3, targets=len(p.get('targets', [])),
                    influence_sets=sum(k.startswith('JOINTS_') for k in attrs))

    def clip(self, animation):
        channels = []
        for channel in animation['channels']:
            sampler = animation['samplers'][channel['sampler']]
            times = [x for x, in self.rows(sampler['input'])]
            channels.append(dict(times=times, **channel['target']))
        return dict(channels=channels, duration=max(c['times'][-1] for c in channels))

    def nodes(self, clip, seconds):
        locals_ = [n.copy() for n in self.doc['nodes']]
        if clip is not None:
            animation = self.doc['animations'][clip]
            for ch, target in zip(animation['channels'], self.clips[clip]['channels'], strict=True):
                sampler = animation['samplers'][ch['sampler']]
                keys, times, path = self.rows(sampler['output']), target['times'], target['path']
                if path == 'weights':
                    width = len(keys)//len(times)
                    keys = [[v for v, in keys[i:i+width]] for i in range(0, len(keys), width)]
                locals_[target['node']][path] = interpolate(times, keys, seconds, path == 'rotation',
                                                            sampler.get('interpolation', 'LINEAR'))
        result = [None] * len(locals_)

        def visit(i):
            if result[i] is None:
                node = locals_[i]
                weights = []
                if 'mesh' in node:
                    mesh = self.doc['meshes'][node['mesh']]
                    count = len(mesh['primitives'][0].get('targets', []))
                    weights = list(map(float, node.get('weights', mesh.get('weights', [0]*count))))
                world = transform(node)
                if i in self.parents:
                    world = mul(visit(self.parents[i]), world)
                result[i] = dict(world=world, weights=weights)
            return result[i]['world']

        for i in range(len(result)):
            visit(i)
        return result

    def geometry(self, primitive, world, morph, joints):
        attrs = primitive['attributes']
        index = attrs['POSITION']
        vertices = self.rows(index)
        picks = (0, len(vertices)//2, len(vertices)-1)
        if not joints and not morph:
            # The engine exposes transformed LOCAL AABBs for rigid draws, not
            # tight world-space vertex extrema. Enumerate all eight corners.
            if index not in self.boxes:
                self.boxes[index] = bounds(iter(vertices))
            corners = product(*zip(*self.boxes[index]))
            return bounds(point(world, xyz) for xyz in corners), [point(world, vertices[i]) for i in picks]

        deltas = [(w, self.rows(target['POSITION'])) for w, target in zip(morph, primitive.get('targets', []), strict=True)
                  if w and 'POSITION' in target]
        if joints:
            require('JOINTS_1' not in attrs, 'game oracle expects one influence set')
            indices, weights = self.rows(attrs['JOINTS_0']), self.rows(attrs['WEIGHTS_0'])

        def deformed(i):
            v = vertices[i]
            for w, delta in deltas:
                v = [x+w*d for x, d in zip(v, delta[i])]
            if not joints:
                return point(world, v)
            accum = [0, 0, 0]
            total = sum(weights[i])
            for joint, w in zip(indices[i], weights[i]):
                if w:
                    xyz = point(joints[joint], v)
                    for axis in range(3):
                        accum[axis] += w*xyz[axis]
            return [x/total for x in accum]

        return bounds(deformed(i) for i in range(len(vertices))), [deformed(i) for i in picks]

    def level(self, level, nodes):
        draws = []
        for root in self.roots:
            palettes = [[mul(root, mul(nodes[j]['world'], bind)) for j, bind in zip(s['joints'], s['inverse_bind'])]
                        for s in self.skins]
            pending = list(reversed(self.doc['scenes'][level['scene']]['nodes']))
            while pending:
                i = pending.pop()
                n = self.doc['nodes'][i]
                pending.extend(reversed(n.get('children', [])))
                if 'mesh' not in n:
                    continue
                world = mul(root, nodes[i]['world'])
                joints = palettes[n['skin']] if 'skin' in n else []
                geometries = [self.geometry(p, world, nodes[i]['weights'], joints)
                              for p in self.doc['meshes'][n['mesh']]['primitives']]
                lo, hi = bounds(x for box, _ in geometries for x in box)
                draws.append(dict(node=i, mesh=n['mesh'], skin=n.get('skin'), world=world,
                                  minimum=lo, maximum=hi, world_vertices=[points for _, points in geometries]))
        return dict(draws=draws, **level)

    def pose(self, clip=None, seconds=None):
        nodes = self.nodes(clip, seconds)

        def attached(a):
            local = transform(a)
            frame = mul(nodes[a['node']]['world'], local) if 'node' in a else local
            return dict(node=a.get('node'), name=a['name'], world=[mul(r, frame) for r in self.roots])

        return dict(clip=clip, seconds=seconds, nodes=nodes, levels=[self.level(l, nodes) for l in self.levels],
                    sockets=[attached(a) for a in self.sidecar['sockets']],
                    colliders=[attached(a) for a in self.sidecar['colliders']])

    def reference(self):
        samples = [self.pose()]
        for i in range(len(self.clips)):
            samples.extend(self.pose(i, t) for t in TIMES)
        return dict(roots=self.roots, meshes=self.meshes, skins=self.skins, clips=self.clips,
                    materials=self.materials, samples=samples)

    def counts(self, draws, sidecar):
        primitives = [p for mesh in self.meshes for p in mesh]
        # Imported images are shared by (source, sRGB use), not glTF texture ID.
        images = {(self.doc['textures'][slot]['source'], i in (0, 4)) for m in self.materials
                  for i, slot in enumerate(m['textures']) if slot is not None}
        return dict(scenes=len(self.doc['scenes']), nodes=len(self.doc['nodes']), meshes=len(self.meshes),
                    primitives=len(primitives), materials=len(self.materials), skins=len(self.skins),
                    animations=len(self.clips), cameras=0, lights=0, morph_targets=sum(p['targets'] for p in primitives),
                    vertices=sum(p['vertices'] for p in primitives), triangles=sum(p['triangles'] for p in primitives),
                    textures=len(images), instances=len(draws),
                    drawn_triangles=sum(p['triangles'] for d in draws for p in self.meshes[d['mesh']]),
                    lods=len(sidecar.get('lods', [])), sockets=len(sidecar.get('sockets', [])),
                    anchors=len(sidecar.get('anchors', [])), colliders=len(sidecar.get('colliders', [])),
                    prefab_roots=len(sidecar.get('instances', [{}])))
