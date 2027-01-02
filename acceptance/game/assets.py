"""Deterministic Mandrel projects. Design coordinates are millimetres, project units metres."""
from fractions import Fraction as F


def metres(values):
    return [F(x, 1000) for x in values]


def material(name, color, roughness, metal=0, **kwargs):
    return dict(id=name, color=color, roughness=F(roughness, 100), metallic=F(metal, 100), **kwargs)


def part(name, finish, at, shape, **kwargs):
    return dict(part_id=name, material=finish, translate=metres(at), shape=shape, **kwargs)


def box(name, finish, at, size, bevel=0, **kwargs):
    shape = dict(type='box', size=metres(size))
    if bevel:
        shape['bevel'] = dict(radius=F(bevel, 1000), segments=3)
    return part(name, finish, at, shape, **kwargs)


def cylinder(name, finish, at, radius, height, wall=None, **kwargs):
    shape = dict(type='cylinder', radius=F(radius, 1000), height=F(height, 1000), segments=32)
    if wall is not None:
        shape['wall'] = F(wall, 1000)
    return part(name, finish, at, shape, **kwargs)


def loft(name, finish, at, rings, **kwargs):
    # Station = height, width, depth, X/Z offset. Bound shoulder travel relative to land width.
    sections = [dict(y=F(y, 1000), size=metres([w, d]), center=metres([x, z]),
                     radius=F(min(w, d), 3000)) for y, w, d, x, z in rings]
    steps = 3
    for (y, w, d, x, z), (ny, nw, nd, nx, nz) in zip(rings, rings[1:]):
        travel = ny-y + abs(nx-x) + abs(nz-z) + F(abs(nw-w)+abs(nd-d), 2)
        steps = max(steps, -(-travel // min(w, d, nw, nd)))
    return part(name, finish, at, dict(type='loft', sections=sections, segments=4, steps=steps), **kwargs)


def oval(name, finish, at, size, **kwargs):
    w, h, d = size
    return loft(name, finish, at, [(F(i*h, 6), F(w*f, 10), F(d*f, 10), 0, 0)
                                  for i, f in enumerate([3, 7, 9, 10, 9, 7, 3], -3)], **kwargs)


def assembly(materials, parts, template, members, placements):
    # Shared local UVs require self-only AO and explicit atlas settings. No bake is requested.
    for m in materials:
        m['self_ao_only'] = True
    instances = [dict(id=name, template=template, share_mesh=True, translate=metres(at), parent=parent)
                 for name, at, parent in placements]
    return dict(materials=materials, parts=parts, templates={template: members}, instances=instances,
                bake=dict(resolution=2048, seed=701, ao_samples=4, ao_radius=F(1, 50), edge_width=F(1, 1000)))


def motion(name, drives):
    return dict(param=name, range=[0, 1], frames=9, seconds=2, precision_mm=F(1, 10), joints=[
        dict(type='revolute', part=p, axis=[0, 1, 0],
             angle=dict(limits=sorted([0, angle]), input=dict(type='driver', ratio=angle)))
        for p, angle in drives])


def mechanism():
    # Opposed indexing heads. The stationary uprights end 1 mm below each rotating spindle.
    materials = [material('iron', [66, 77, 85], 58, 82), material('bronze', [198, 130, 56], 32, 90),
                 material('enamel', [40, 116, 131], 27, 15)]
    parts = [box('bed', 'iron', (0, 0, 0), (F(2081, 8), 16, 144), 3)]
    for sign, side in [(-1, 'left'), (1, 'right')]:
        x = sign*66
        parts.extend([
            loft(side+'Stand', 'enamel', (x, 8, 0), [(0, 94, 98, 0, 0), (9, 94, 98, 0, 0),
                 (19, 68, 74, 0, 0), (44, 55, 65, 0, 0), (54, 64, 68, 0, 0)], parent='bed'),
            cylinder(side+'Bearing', 'bronze', (0, 58, 0), 29, 8, parent=side+'Stand'),
            cylinder(side+'Shaft', 'iron', (x, 83, 0), F(129, 8), 24),
            cylinder(side+'Dial', 'bronze', (0, 15, 0), 42, 6, parent=side+'Shaft'),
            box(side+'Key', 'enamel', (0, 6, 17), (13, 6, 41), 2, parent=side+'Dial')])
    bolts = [cylinder('washer', 'iron', (0, 0, 0), 7, 2),
             cylinder('cap', 'bronze', (0, 4, 0), 5, 6, parent='washer')]
    project = assembly(materials, parts, 'fastener', bolts,
                       [(f'bolt{i}', (x, 9, z), 'bed') for i, (x, z) in
                        enumerate((x, z) for x in (-110, 0, 110) for z in (-60, 60))])
    project['motion'] = motion('indexDial', [('leftShaft', 75), ('rightShaft', -75)])
    return project


def roadster():
    materials = [material('lacquer', [156, 39, 52], 24, 46), material('rubber', [30, 36, 42], 87),
                 material('alloy', [162, 171, 184], 30, 92),
                 material('glazing', [86, 156, 183], 13, opacity=F(3, 8)),
                 material('lamp', [250, 241, 187], 20, emissive=[255, 237, 185])]
    parts = [loft('shell', 'lacquer', (0, 0, 0), [(265, 1320, 3430, 0, -90), (435, 1510, 3960, 0, 0),
             (706, 1650, 4140, 0, 0), (855, 1600, 3760, 0, -90), (942, 1500, 2900, 0, -240)]),
             loft('canopy', 'glazing', (0, 0, 0), [(942, 1470, 2240, 0, -180),
                  (1120, 1400, 1880, 0, -248), (1390, 1290, 1390, 0, -332)]),
             box('roof', 'lacquer', (0, 1420, -332), (1340, 60, 1420), 24),
             box('grille', 'rubber', (0, 615, 2035), (870, 160, 78), 24),
             cylinder('hinge', 'alloy', (940, 670, 590), 24, 480),
             box('door', 'lacquer', (0, 0, -555), (80, 520, 1060), 26, parent='hinge'),
             box('handle', 'alloy', (55, 168, -356), (30, 42, 188), 10, parent='door')]
    for i, x in enumerate((-556, 556)):
        parts.append(box(f'beam{i}', 'lamp', (x, 760, 1924), (324, 105, 105), 31))
    wheels = [cylinder('tire', 'rubber', (0, 0, 0), 342, 210, 103, rotate_deg=[0, 0, 90]),
              cylinder('rim', 'alloy', (0, 0, 0), 239, 204, 43, parent='tire'),
              cylinder('hub', 'alloy', (0, 0, 0), 84, 220, parent='tire')]
    for angle in range(0, 180, 45):
        wheels.append(box(f'spoke{angle}', 'alloy', (0, 0, 0), (400, 66, 32), 8,
                          rotate_deg=[0, angle, 0], parent='tire'))
    project = assembly(materials, parts, 'wheel', wheels,
                       [(f'axle{i}', (x, 342, z), 'shell') for i, (x, z) in
                        enumerate((x, z) for x in (-930, 930) for z in (-1390, 1390))])
    project['motion'] = motion('openDoor', [('hinge', -56)])
    return project


def character(materials, parts, joints, bindings, phases):
    # Mandrel computes capsule weights, bind transforms, joint tracks and split UV vertices.
    domains = {p: names for p, names in bindings.items() if isinstance(names, list)}
    return dict(grade='character', materials=materials, parts=parts, skeleton=[
        dict(id=id_, parent=parent, position=metres(position), rotation=rotation, radius=F(radius, 1000))
        for id_, parent, position, rotation, radius in joints], rigging=dict(domains=domains,
        bindings={p: dict(domain=p) if p in domains else dict(mount=names) for p, names in bindings.items()},
        cycle=dict(seconds=2, frames=16, tracks={name: dict(phase_offset=phase, frequency=1)
                                               for name, phase in phases.items()})))


def courier():
    materials = [material('skin', [175, 121, 93], 54), material('denim', [42, 66, 100], 83),
                 material('wool', [23, 127, 115], 95), material('leather', [76, 45, 27], 40),
                 material('brass', [203, 153, 55], 22, 88), material('felt', [62, 37, 42], 72)]
    joints = [('pelvis', None, (0, 910, 0), [0, 0, 0], 154),
              ('spine', 'pelvis', (0, 1150, 0), [0, 6, 0], 140),
              ('chest', 'spine', (0, 1380, 0), [0, 0, 0], 194),
              ('neck', 'chest', (0, 1500, 0), [0, 0, 0], 71),
              ('head', 'neck', (0, 1570, 0), [5, 0, 0], 105)]
    parts = [loft('coat', 'wool', (0, 0, 0), [(796, 415, 302, 0, 0), (864, 403, 277, 0, 0),
             (1020, 328, 218, 0, 0), (1200, 374, 254, 0, 8), (1350, 455, 283, 0, 8),
             (1400, 454, 234, 0, 0), (1460, 204, 188, 0, 0)]),
             cylinder('collar', 'felt', (0, 1465, 0), 101, 87),
             oval('face', 'skin', (0, 1600, 8), (246, 296, 246)),
             oval('cap', 'felt', (0, 1710, 6), (275, 144, 274)),
             box('clasp', 'brass', (0, 1190, 140), (52, 54, 18), 6)]
    bindings = dict(coat=['pelvis', 'spine', 'chest'], collar='neck', face='head', cap='head', clasp='chest')
    phases = dict(spine=0, head=0)
    for sign, side in [(-1, 'L'), (1, 'R')]:
        shoulder, elbow, wrist, hip, knee, ankle = [key+side for key in
                                                   ('shoulder', 'elbow', 'wrist', 'hip', 'knee', 'ankle')]
        joints.extend([(shoulder, 'chest', (sign*209, 1360, 0), [0, 0, 0], 85),
                       (elbow, shoulder, (sign*350, 1110, 0), [-24, 0, 0], 72),
                       (wrist, elbow, (sign*425, 886, 12), [0, 0, 0], 53),
                       (hip, 'pelvis', (sign*99, 895, 0), [0, 0, 0], 111),
                       (knee, hip, (sign*108, 492, 10), [0, 0, 0], 92),
                       (ankle, knee, (sign*122, 130, 0), [0, 0, 0], 75)])
        phases[elbow] = 0 if sign > 0 else F(1, 2)
        parts.extend([oval('eye'+side, 'felt', (sign*45, 1615, 127), (31, 29, 23)),
                      loft('sleeve'+side, 'wool', (0, 0, 0), [(880, 119, 122, sign*425, 12),
                           (1060, 141, 154, sign*377, 4), (1160, 154, 159, sign*330, 0),
                           (1320, 173, 188, sign*235, 0), (1400, 138, 153, sign*194, 0)]),
                      oval('hand'+side, 'skin', (sign*430, 827, 15), (94, 164, 119)),
                      loft('trouser'+side, 'denim', (0, 0, 0), [(123, 131, 150, sign*122, 0),
                           (302, 166, 189, sign*119, -6), (502, 143, 174, sign*108, 10),
                           (717, 182, 210, sign*103, 0), (912, 189, 215, sign*99, 0)]),
                      box('boot'+side, 'leather', (sign*122, 79, 44), (155, 158, 282), 39)])
        bindings.update({'eye'+side: 'head', 'sleeve'+side: [shoulder, elbow, wrist],
                         'hand'+side: wrist, 'trouser'+side: [hip, knee, ankle], 'boot'+side: ankle})
    project = character(materials, parts, joints, bindings, phases)
    project['morphs'] = [dict(name='inhale', keys=[[0, 0], [1, 1], [2, 0]],
                             stretch=dict(coat=dict(pivot_mm=[0, 1200, 0], scale=[F(65, 64), 1, F(33, 32)])))]
    return project


def reading_rooms():
    materials = [material('plaster', [231, 224, 201], 91), material('walnut', [198, 136, 85], 46),
                 material('steel', [54, 72, 88], 33, 86), material('tweed', [138, 172, 159], 85)]
    parts = [box('foundation', 'walnut', (0, -90, 0), (19200, 180, 7200))]
    for sign in (-1, 1):
        parts.extend([box(f'end{sign}', 'plaster', (sign*9550, 1500, 0), (100, 3000, 7200)),
                      box(f'wall{sign}', 'plaster', (0, 1500, sign*3550), (19000, 3000, 100)),
                      box(f'lintel{sign}', 'plaster', (sign*3200, 2600, 0), (140, 800, 1200))])
        for half in (-1, 1):
            parts.append(box(f'partition{sign}_{half}', 'plaster', (sign*3200, 1500, half*2050),
                             (140, 3000, 2900)))
    members = [box('desk', 'walnut', (0, 735, 0), (1340, 70, 670), 21),
               box('bench', 'tweed', (0, -296, -645), (1120, 95, 345), 35, parent='desk')]
    for sign in (-1, 1):
        members.extend([box(f'support{sign}', 'steel', (sign*538, -385, 0), (76, 630, 528), parent='desk'),
                        box(f'foot{sign}', 'steel', (sign*430, -242, 0), (65, 389, 267), parent='bench')])
    placements = []
    for room in range(3):
        x = (room-1)*6400
        parts.append(loft(f'vessel{room}', 'tweed', (x, 0, 2620), [(0, 530, 530, 0, 0),
                          (270, 720, 720, 0, 0), (560, 630, 630, 0, 0),
                          (830, 311, 311, 0, 0), (940, 455, 455, 0, 0)]))
        for col in (-1, 1):
            for row in range(3):
                placements.append((f'room{room}_{col}_{row}', (x+col*1360, 90, row*1920-1700), 'foundation'))
    return assembly(materials, parts, 'study', members, placements)


def quadruped():
    materials = [material('coat', [184, 97, 58], 82), material('mane', [237, 205, 154], 95),
                 material('paw', [55, 39, 37], 64), material('iris', [35, 45, 38], 12)]
    joints = [('sacrum', None, (0, 552, -291), [0, 0, 0], 145),
              ('withers', 'sacrum', (0, 609, 295), [0, 0, 0], 210),
              ('poll', 'withers', (0, 788, 516), [-8, 0, 0], 140),
              ('brush', 'sacrum', (0, 607, -472), [0, 36, 0], 108),
              ('brushTip', 'brush', (0, 760, -871), [0, 0, 0], 72)]
    phases = dict(brush=0, poll=0)
    parts = [loft('trunk', 'coat', (0, 0, 0), [(363, 199, 632, 0, 0), (441, 318, 827, 0, 35),
             (560, 387, 1008, 0, 0), (680, 338, 898, 0, 6), (742, 217, 626, 0, 24)]),
             oval('ruff', 'mane', (0, 681, 403), (324, 399, 336)),
             oval('skull', 'coat', (0, 830, 561), (305, 302, 338)),
             oval('muzzle', 'mane', (0, 774, 703), (203, 152, 224)),
             oval('nose', 'paw', (0, 795, 810), (87, 65, 57)),
             loft('tail', 'coat', (0, 0, 0), [(559, 112, 176, 0, -441), (643, 165, 286, 0, -579),
                  (722, 159, 259, 0, -760), (831, 83, 119, 0, -906), (882, 42, 49, 0, -947)])]
    bindings = dict(trunk=['sacrum', 'withers'], ruff=['withers', 'poll'], skull='poll', muzzle='poll',
                    nose='poll', tail=['brush', 'brushTip'])
    for sign, side in [(-1, 'L'), (1, 'R')]:
        parts.extend([oval('eye'+side, 'iris', (sign*83, 848, 697), (32, 40, 35)),
                      loft('ear'+side, 'coat', (sign*90, 0, 542), [(913, 107, 71, 0, 0),
                           (981, 90, 58, sign*11, 0), (1068, 29, 31, sign*25, 0)])])
        bindings.update({'ear'+side: 'poll', 'eye'+side: 'poll'})
        for fore, label in [(-1, 'Hind'), (1, 'Fore')]:
            suffix = label+side
            x, z = sign*128, fore*311
            upper = ('scapula' if fore > 0 else 'haunch')+side
            hock = ('carpus' if fore > 0 else 'hock')+side
            foot = 'pad'+suffix
            joints.extend([(upper, 'withers' if fore > 0 else 'sacrum', (x, 537, z), [13, 0, 0], 92),
                           (hock, upper, (x, 257, z-fore*45), [-16, 0, 0], 68),
                           (foot, hock, (x, 72, z), [0, 0, 0], 61)])
            phases[upper] = phases[hock] = 0 if fore == sign else F(1, 2)
            parts.extend([loft('leg'+suffix, 'coat', (x, 0, z), [(48, 69, 96, 0, 0),
                          (168, 75, 90, 0, -fore*20), (264, 91, 101, 0, -fore*45),
                          (403, 132, 167, 0, -fore*9), (565, 151, 190, 0, 0)]),
                          oval('foot'+suffix, 'paw', (x, 47, z+37), (117, 94, 183))])
            bindings.update({'leg'+suffix: [upper, hock, foot], 'foot'+suffix: foot})
    return character(materials, parts, joints, bindings, phases)


PROJECTS = dict(A=mechanism, B=roadster, C=courier, D=reading_rooms, E=quadruped)


def runtime_metadata(case, socket, base):
    """One prefab, one additional visual level. The inspection point is off the joint axis."""
    features = ['gltf', 'glb', 'pbr', 'lods', 'sockets', 'colliders']
    if case == 'D':
        features.append('PNG16')
    else:
        features.append('animation')
    if case in 'CE':
        features.append('skinning')
    if case == 'C':
        features.append('morph_targets')
    # The source holds at most two copies of each mesh. Only one scene is drawn.
    return dict(asset_id=f'game-{case}', asset_type=PROJECTS[case].__name__, scene=0,
                required_features=features, optional_features=['cpu_preview'],
                sockets=[dict(name='inspection', node=socket,
                              translation=[F(1, 32), 0, 0], rotation=[0, 0, 0, 1])],
                budgets=dict(max_vertices=2*base['vertices'], max_triangles=2*base['unique_triangles'],
                             max_drawn_triangles=base['triangles'], max_instances=base['instances'],
                             max_nodes=256, max_geometry_bytes=16*1024*1024,
                             max_texture_bytes=base['textures']*64*64*16),
                collision=dict(kind='box'), lod=dict(distance=10, ratio=F(1, 2)))
