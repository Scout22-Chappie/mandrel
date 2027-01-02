"""Original test inputs. Only the public project, Studio and exchange formats are used."""
from copy import deepcopy
from fractions import Fraction as F
from random import Random
from struct import pack
from zlib import compress, crc32

import exact_json as json
import rational_math as trig


TASKS = {
    1: 'Cube: one solid, six square sides, twelve triangles, one flat material.',
    2: 'Open sheet: bend one corner out of plane; keep four boundary edges and no back cap.',
    3: 'Low-poly pickup: faceted crystal and socket, at most 100 triangles.',
    4: 'Minimalist bench: one slab on two thin end panels, one finish.',
    5: 'Parametric desk: change width, move all four legs, retain fixed inset and depth.',
    6: 'Adjustable chair: change seat height; back, stem and seat follow, base stays fixed.',
    7: 'Mounting bracket: extrude a chamfered plate around multiple through holes.',
    8: 'Machine housing: hollow stepped casing, end bell, longitudinal fins and mounting feet.',
    9: 'Hinge: interleaved hollow knuckles, central pin, opposed leaves and retaining caps.',
    10: 'Pipe: hollow curved run through several stations, changing section and flanged ports.',
    11: 'Freeform product: double-curved thin canopy on two supports and a base.',
    12: 'Asymmetric vessel: sheared hollow wall, closed bottom and off-axis open mouth.',
    13: 'Multiroom plan: perimeter, internal partitions, door openings, lintels and floor.',
    14: 'Curved stairs: rising radial treads, centre post and outer balusters.',
    15: 'Sculpture: two opposing twisted lofts rising from a plinth.',
    16: 'Rock: irregular tapered control hull with a sloping crown and subdivision.',
    17: 'Branches and roots: tapering trunk with several spreading limbs above and below.',
    18: 'Creature: carapace, paired eyes and at least six arched legs.',
    19: 'Winged creature: droplet body, paired swept wings, eyes and tail.',
    20: 'Asymmetric organism: offset lobes of changing aspect and unilateral appendages.',
    21: 'Cloth study: folded, sagging fabric panel with suspension rod; no dynamics required.',
    22: 'Hair study: bundle of individually tapered, curved locks with varied length.',
    23: 'Rigged robot: two joints, inverse binds, normalized weights and moving upper body.',
    24: 'Morph animation: localized expansion with bind, start, midpoint and end samples.',
    25: 'Game beacon: stepped base, four cage posts, luminous-coloured lens and metal cap.',
    26: 'Instance field: at least 100 hierarchical placements sharing one mesh; isolate one edit.',
    27: 'Import GLB: move one geometric corner including UV duplicates, protect the other instance.',
    28: 'Import animated robot GLB: split one face; transfer skin, UV and morph; retain poses.',
    29: 'Batch exchange: GLB, glTF, OBJ, PLY and STL; reopen each and retain triangles.',
    30: 'Gallery: multiple rooms, spiral stairs and freestanding sculpture, three finishes.',
}


def ident(rng):
    return 'p' + format(rng.getrandbits(48), '012x')


def sincos(deg):
    angle = trig.radians(deg)
    return trig.sin(angle), trig.cos(angle)


class Design:
    """Convert a variable grid to metres, then place the assembly via native_edit."""
    def __init__(self, case, seed):
        self.case = case
        self.rng = rng = Random(seed)
        self.names = [ident(rng) for _ in range(3)]
        self.unit = F(rng.randrange(7, 12), 8192)
        self.yaw = rng.choice([-1, 1]) * rng.randrange(9, 80)
        self.sides = rng.choice([12, 16, 20])
        self.parts = []
        self.params = {}
        self.changes = []
        self.details = dict(metres_per_grid_unit=self.unit, yaw_deg=self.yaw, segments=self.sides)

    def length(self, x):
        if isinstance(x, str):
            return x
        if isinstance(x, (tuple, list)):
            return [self.length(a) for a in x]
        return x * self.unit

    def add(self, shape, at=(0, 0, 0), slot=0, angle=(0, 0, 0)):
        self.parts.append(dict(part_id=ident(self.rng), material=self.names[slot],
                               translate=self.length(at), rotate_deg=list(angle), shape=shape))

    def box(self, at, size, slot=0, radius=0, angle=(0, 0, 0)):
        shape = dict(type='box', size=self.length(size))
        if radius:
            shape['bevel'] = dict(radius=self.length(radius), segments=2)
        self.add(shape, at, slot, angle)

    def tube(self, at, radius, height, slot=0, wall=None, sides=None, angle=(0, 0, 0)):
        shape = dict(type='cylinder', radius=self.length(radius), height=self.length(height),
                     segments=sides or self.sides)
        if wall is not None:
            shape['wall'] = self.length(wall)
        self.add(shape, at, slot, angle)

    def loft(self, at, rings, slot=0, angle=(0, 0, 0), twist=0, steps=3):
        # Station: axial height, two widths and two centre offsets, in the same grid.
        sections = [dict(y=self.length(y), size=self.length([w, d]), center=self.length([x, z]),
                         radius=self.length(min(w, d) * F(2, 5)), twist_deg=twist * i)
                    for i, (y, w, d, x, z) in enumerate(rings)]
        # Rounded rectangles have three edges across the shortest straight land
        # (one fifth of the smaller width). Bound the axial advance relative
        # to that land, including drift and the change in half-extent.
        for (y, w, d, x, z), (yn, wn, dn, xn, zn) in zip(rings, rings[1:]):
            advance = yn-y + abs(xn-x) + abs(zn-z) + F(abs(wn-w)+abs(dn-d), 2)
            ratio = advance / min(w, d, wn, dn)
            steps = max(steps, -(-ratio.numerator // ratio.denominator))
        self.add(dict(type='loft', sections=sections, steps=steps, segments=3), at, slot, angle)

    def oval(self, at, size, slot=0, angle=(0, 0, 0)):
        w, h, d = size
        self.loft(at, [((i-3)*F(h, 6), w*F(f, 10), d*F(f, 10), 0, 0)
                       for i, f in enumerate([2, 7, 9, 10, 9, 7, 2])], slot, angle, steps=2)

    def pipe(self, points, radius, slot, up, scale=None, wall=None, angle=(0, 0, 0)):
        section = dict(type='circle', radius=self.length(radius), segments=12)
        if wall:
            section['wall'] = self.length(wall)
        shape = dict(type='generalized_sweep', control=self.length(points), section=section,
                     tolerance=self.length(2), up=up)
        if scale:
            shape['scale'] = [[s, s] for s in scale]
        self.add(shape, slot=slot, angle=angle)

    def patch(self, controls, thickness, slot):
        self.add(dict(type='parametric_surface', control=self.length(controls),
                      thickness=self.length(thickness), tolerance=self.length(2)), slot=slot)

    def rooms(self):
        w = self.rng.randrange(2300, 2751, 50)
        self.box((0, -50, 0), (4*w, 100, 6400), 1)
        for z in [-3150, 3150]:
            self.box((0, 1300, z), (4*w, 2600, 100))
        for x in [-2*w+50, -w, w, 2*w-50]:
            for z in [-1800, 1800]:
                self.box((x, 1300, z), (100, 2600, 2600))
            self.box((x, 2350, 0), (100, 500, 1000))
        for x in [-w, w]:
            self.box((x, 12, 0), (150, 24, 1000), 2)

    def stairs(self, x=0, z=0):
        n = self.rng.randrange(12, 18)
        self.details['treads'] = n
        self.tube((x, n*85, z), 90, n*170+100, 2)
        for i in range(n):
            a = 23*i
            s, c = sincos(a)
            self.box((x+480*c, i*170+65, z+480*s), (820, 70, 250), 1, angle=(0, -a, 0))
            self.tube((x+840*c, i*170+545, z+840*s), 18, 890, 2, sides=8)

    def sculpture(self, x=0, z=0):
        self.tube((x, 60, z), 440, 120, 2)
        for side in [-1, 1]:
            self.loft((x+side*165, 120, z), [(i*180, 150+i*10, 75+i*6, side*dx, 15*i)
                      for i, dx in enumerate([0, 25, 85, 65, 0, -45, 10, 125])],
                      int(side == 1), twist=side*17)

    def parameters(self):
        # The oracle project below uses literals, not the equations under test.
        knob, gap = ident(self.rng), ident(self.rng)
        desk = self.case == 5
        old = 1200 if desk else 410
        new = self.rng.randrange(1450, 1801, 10) if desk else self.rng.randrange(455, 516, 5)
        self.params = {knob: self.length(old), gap: self.length(70 if desk else 200)}
        self.changes = [dict(pointer='/params/'+knob, value=self.length(new))]
        self.details.update(parameter=knob, before=self.length(old), after=self.length(new))
        if desk:
            self.box((0, 750, 0), ('='+knob, 40, 700))
            for s in [-1, 1]:
                x = f'={knob}/2-{gap}' if s > 0 else f'={gap}-{knob}/2'
                for z in [-280, 280]:
                    self.box((x, 365, z), (65, 730, 65), 1)
        else:
            self.tube((0, 30, 0), 260, 60, 1)
            self.tube((0, 150, 0), 48, 180, 1, wall=10)
            self.tube((0, f'=({knob}+{gap})/2', 0), 36, f'={knob}-{gap}', 2)
            self.box((0, '='+knob, 0), (450, 60, 440), 0, 16)
            self.box((0, f'={knob}+{gap}', -210), (445, 420, 48), 0, 16)
        target = deepcopy(self.parts)
        if desk:
            target[0]['shape']['size'][0] = self.length(new)
            for i, leg in enumerate(target[1:]):
                leg['translate'][0] = self.length((new//2-70)*(-1 if i < 2 else 1))
        else:
            target[2]['translate'][1] = self.length(F(new+200, 2))
            target[2]['shape']['height'] = self.length(new-200)
            target[3]['translate'][1] = self.length(new)
            target[4]['translate'][1] = self.length(new+200)
        # Change orientation by rotating the layout around the vertical axis in quarter turns.
        turns = self.rng.choice([1, 2, 3])
        self.details['yaw_deg'] = 90*turns
        for parts in [self.parts, target]:
            for p in parts:
                p['rotate_deg'][1] = 90*turns
                point = p['translate']
                for _ in range(turns):
                    x = point[0]
                    neg = ('=0-('+x[1:]+')') if isinstance(x, str) else -x
                    point[0], point[2] = point[2], neg
        return target

    def project(self):
        k, rng = self.case, self.rng
        if k == 1:
            a = rng.randrange(100, 220)
            self.details['side_m'] = self.length(a)
            self.box((0, 0, 0), (a, a, a))
        elif k == 3:
            self.tube((0, 12, 0), 67, 24, 1, sides=8)
            self.tube((0, 36, 0), 46, 24, 2, sides=8)
            self.tube((0, 99, 0), 42, 102, 0, sides=8, angle=(0, 24, 0))
        elif k == 4:
            width = rng.randrange(850, 1210)
            self.box((0, 400, 0), (width, 40, 360))
            for s in [-1, 1]:
                self.box((s*(width//2-80), 190, 0), (40, 380, 340))
        elif k in (5, 6):
            target = self.parameters()
        elif k == 8:
            profile = [(93, -180), (126, -180), (126, -158), (110, -158),
                       (110, 144), (130, 144), (130, 180), (93, 180)]
            self.add(dict(type='lathe', profile=[dict(r=self.length(r), y=self.length(y))
                                               for r, y in profile], segments=32))
            self.tube((0, -192, 0), 126, 24, 1)
            for a in range(0, 360, 30):
                s, c = sincos(a)
                self.box((118*c, -5, -118*s), (20, 286, 8), 1, angle=(0, a, 0))
            for s in (-1, 1):
                self.box((s*115, -192, 0), (120, 24, 60), 2)
        elif k == 9:
            self.tube((0, 0, 0), 11, 165, 2)
            for i in [-1, 0, 1]:
                self.tube((0, i*54, 0), 22, 52, int(i == 0), wall=10)
                self.box(((54 if i == 0 else -54), i*54, 0), (68, 52, 12), int(i == 0))
            for side in [-1, 1]:
                self.tube((0, side*84, 0), 16, 6, 2)
                self.box((side*115, 0, 0), (54, 160, 12), int(side > 0))
        elif k == 10:
            h = rng.randrange(635, 725)
            points = [[0, 0, 0], [0, 160, 0], [90, 230, 0], [275, 310, 100],
                      [270, 450, 180], [145, h-115, 180], [145, h, 180]]
            self.pipe(points, 23, 0, [1, 0, 0], [1, 1, 1, F(5, 4), F(5, 4), 1, 1], 4)
            for point in (points[0], points[-1]):
                self.tube(point, 38, 15, 1, wall=15)
        elif k == 11:
            self.patch([[[x, 162 + (lift if i in [1, 2] else 0), 90*j-135]
                         for i, x in enumerate([-200, -65, 65, 200])]
                        for j, lift in enumerate([60, 100, 90, 46])], 9, 0)
            for s in [-1, 1]:
                self.box((s*195, 91, 0), (14, 150, 230), 1)
            self.box((0, 8, 0), (425, 16, 290), 2, 5)
        elif k == 12:
            shift = rng.randrange(38, 70)
            source = dict(type='cylinder', radius=self.length(115), height=self.length(300),
                          wall=self.length(10), segments=24)
            lattice = [[[[0, 0, 0], [0, 0, 0]], [[shift, 0, 0], [shift+35, 35, 0]]]
                       for _ in range(2)]
            self.add(dict(type='ffd', source=source, displacements=self.length(lattice)), (0, 160, 0))
            self.tube((0, 5, 0), 115, 10, 1, sides=24)
        elif k in (13, 30):
            self.rooms()
            if k == 30:
                self.stairs(-3500, 1200)
                self.sculpture(3500, -1100)
        elif k == 14:
            self.stairs()
        elif k == 15:
            self.sculpture()
        elif k == 16:
            vertices = [[x*rng.randint(100, 170), y*rng.randint(70, 120), z*rng.randint(90, 150)]
                        for z in [1, -1] for x, y in [(-1, -1), (1, -1), (1, 1), (-1, 1)]]
            loops = [[0, 1, 2, 3], [7, 6, 5, 4], [2, 6, 7, 3], [4, 5, 1, 0],
                     [1, 5, 6, 2], [0, 3, 7, 4]]
            self.add(dict(type='control_cage', positions=self.length(vertices), levels=2,
                          faces=[[i, loop] for i, loop in enumerate(loops)]))
        elif k == 17:
            self.loft((0, 0, 0), [(0, 138, 124, 0, 0), (180, 95, 98, 12, -5),
                                   (510, 60, 58, -19, 6), (820, 16, 17, 15, 0)])
            for a in range(0, 360, 60):
                self.pipe([[0, 70, 0], [80, 32, 0], [185, 20, 0], [rng.randrange(245, 301), -30, 0]],
                          27, 1, [0, 0, 1], [1, 1, F(1, 2), F(1, 4)], angle=(0, a, 0))
                h = 325 + a
                self.pipe([[0, h, 0], [95, h+30, 0], [160, h+88, 0], [186, h+210, 0]],
                          20, 0, [0, 0, 1], [1, 1, F(3, 4), F(1, 4)], angle=(0, a+22, 0))
        elif k in (18, 19):
            self.oval((0, 0, 0), (178, 140, 315))
            rows = rng.randint(3, 5)
            for s in (-1, 1):
                self.oval((s*38, 25, 132), (38, 38, 32), 2)
                if k == 18:
                    for i in range(rows):
                        z = (2*i-rows+1)*24
                        self.pipe([[s*43, 0, z], [s*142, 102, z], [s*193, -45, z], [s*204, -105, z]],
                                  12, 1, [0, 0, 1], [1, 1, F(3, 4), F(1, 2)])
                else:
                    self.loft((s*60, 15, 0), [(0, 46, 135, 0, 0), (115, 32, 240, 0, -6),
                              (220, 22, 188, 0, -50), (330, 10, 40, 0, -143)], 1, (0, 0, -75*s))
            if k == 19:
                self.pipe([[0, 0, -110], [0, -20, -230], [45, -26, -320], [81, 9, -370]],
                          19, 0, [1, 0, 0], [1, 1, F(1, 2), F(1, 4)])
        elif k == 20:
            self.loft((0, 0, 0), [(0, 80, 122, -15, 0), (73, 210, 187, 30, 14),
                      (166, 194, 136, 11, -7), (240, 142, 155, -40, -28), (304, 47, 60, -29, -10)],
                      twist=7)
            for z in [-30, 20]:
                self.pipe([[55, 110, z], [175, 86, z], [212, 153, z], [196, 212, z]],
                          22, 1, [0, 0, 1], [1, 1, F(3, 4), F(1, 4)])
        elif k == 21:
            folds = [0, 38, -45, 44, -32, 39, -45, 38, 0]
            self.patch([[[60*i-240, 420-j*140-(10*j if 2 <= i <= 6 else 0), F(f*(j+1), 4)]
                         for i, f in enumerate(folds)] for j in range(4)], 3, 0)
            self.tube((0, 420, 0), 14, 545, 1, angle=(0, 0, 90))
        elif k == 22:
            n = rng.randint(12, 17)
            for i in range(n):
                drift, h = rng.randint(-18, 18), rng.randint(175, 250)
                self.loft((11*i, 0, 0), [(0, 3, 3, -27+drift, 30), (60, 7, 8, -7, 16),
                          (135, 10, 10, 13, -9), (h, 9, 8, 0, 0)], i % 3, steps=2)
        elif k in (23, 28):
            # A continuous skinnable upper body, plus stationary outriggers and legs.
            self.loft((0, 0, 0), [(0, 139, 105, 0, 0), (90, 164, 135, 0, 0),
                      (142, 114, 90, 0, 0), (181, 92, 78, 0, 0), (218, 152, 125, 0, 0),
                      (265, 143, 113, 0, 0), (294, 76, 75, 0, 0)])
            for s in [-1, 1]:
                self.box((s*97, 52, 0), (40, 114, 62), 1, 6)
                self.box((s*43, -45, 0), (57, 94, 73), 2, 5)
        elif k == 24:
            self.oval((0, 0, 0), (185, 245, 126), 0)
        elif k == 25:
            self.tube((0, 20, 0), 103, 40, 1)
            self.tube((0, 55, 0), 85, 30, 2)
            self.oval((0, 149, 0), (120, 164, 120), 0)
            for x in [-53, 53]:
                for z in [-53, 53]:
                    self.box((x, 148, z), (13, 160, 13), 1)
            self.tube((0, 234, 0), 89, 18, 2)
        elif k in (26, 27):
            self.box((0, 0, 0), (130, 184, 120), radius=9 if k == 26 else 0)
        elif k == 29:
            self.box((0, 0, 0), (318, 151, 83), radius=14)
        else:
            raise ValueError(f'no native project for {k}')

        mats = [dict(id=name, color=[rng.randint(25, 229) for _ in range(3)],
                     metallic=[0, F(7, 8), F(1, 4)][i], roughness=[F(1, 2), F(1, 4), F(3, 4)][i])
                for i, name in enumerate(self.names) if any(p['material'] == name for p in self.parts)]
        project = dict(materials=mats, parts=self.parts)
        if self.params:
            project['params'] = self.params
        else:
            target = deepcopy(self.parts)
            s, c = sincos(self.yaw)
            # Use a common axis for the rigid placement and the part rotations.
            roll = any(p['rotate_deg'][2] for p in target)
            if roll:
                self.details['roll_deg'] = self.details.pop('yaw_deg')
            for i, p in enumerate(target):
                x, y, z = p['translate']
                if roll:
                    p['translate'] = [x*c-y*s, x*s+y*c, z]
                    p['rotate_deg'][2] += self.yaw
                else:
                    p['translate'] = [x*c+z*s, y, z*c-x*s]
                    p['rotate_deg'][1] += self.yaw
                for field in ('translate', 'rotate_deg'):
                    if p[field] != self.parts[i][field]:
                        self.changes.append(dict(pointer=f'/parts/{i}/{field}', value=p[field]))
        self.details['parts'] = len(target)
        self.details['materials'] = len(mats)
        reference = dict(materials=mats, parts=target)
        if self.params:
            # The geometry is still literal. The exporter also carries the
            # evaluated parameter values as scene metadata, checked verbatim.
            reference['params'] = {**self.params, self.details['parameter']: self.details['after']}
        return tuple(trig.project_numbers(v) for v in (project, self.changes, reference))

    def sheet(self, folder):
        a = self.rng.randrange(90, 150)
        points = [(x, y, 0) for x, y in [(-a, -80), (a, -80), (a, 80), (-a, 80)]]
        s, c = sincos(self.yaw)
        rows = ['o '+ident(self.rng)]
        for x, y, z in points:
            xyz = self.length([x*c+z*s, y, z*c-x*s])
            rows.append('v '+' '.join(json.number(F(round(t*10**8), 10**8)) for t in xyz))
        (folder/'sheet.obj').write_text('\n'.join(rows+['f 1 2 3', 'f 1 3 4', '']), encoding='ascii')

    def bracket(self, folder):
        # An unmarked drawing canvas is input only, never a render or visual oracle.
        def chunk(tag, data):
            return pack('>I', len(data))+tag+data+pack('>I', crc32(tag+data))
        header = pack('>IIBBBBB', 320, 240, 8, 2, 0, 0, 0)
        image = b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR', header)
        (folder/'canvas.png').write_bytes(image+chunk(b'IDAT', compress(bytes(961*240)))+chunk(b'IEND', b''))
        rng = self.rng
        part, ref = ident(rng), ident(rng)
        canvas = dict(calibrated=True, target_mm=[0, 0, 0], principal_px=[160, 120],
                      yaw_deg=self.yaw, pitch_deg=0, roll_deg=0,
                      lens=dict(kind='ortho', px_per_mm=rng.choice([1, 2])))
        commands = [dict(op='reference_open', id=ref, image='canvas.png'),
                    dict(op='camera_lock', reference=ref, camera=canvas)]
        rings = [[[26, 52], [40, 38], [280, 38], [294, 52], [294, 188], [280, 202], [40, 202], [26, 188]]]
        for x in rng.choice([[72, 248], [72, 160, 248]]):
            for y in [80, 160]:
                rings.append([[x-14, y-11], [x+14, y-11], [x+14, y+11], [x-14, y+11]])
        ids = []
        for ring in rings:
            ids.append(ident(rng))
            commands.append(dict(op='redline_draw', reference=ref, part=part, id=ids[-1], points_px=ring,
                                 closed=True, required=True, role='hole' if len(ids) > 1 else 'outer'))
        self.details['holes'] = len(rings)-1
        return commands + [dict(op='redline_lock', ids=ids),
                           dict(op='blockout', method='extrude', outer=ids[0], part=part, holes=ids[1:],
                                bind=True, thickness_mm=rng.randrange(6, 14))]
