"""Isolated Windows MCP performance replay. No third party Python modules."""
import argparse
import collections
import ctypes
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import time


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def stats(seq):
    data = sorted(seq)
    return dict(n=len(seq), p50=data[(len(seq)-1)//2], p95=data[(95*len(seq)-1)//100], total=sum(seq))


def peak(process):
    # PROCESS_MEMORY_COUNTERS, 64-bit Windows
    class Counters(ctypes.Structure):
        _fields_ = [('size', ctypes.c_uint32), ('faults', ctypes.c_uint32),
                    ('peak', ctypes.c_size_t), ('rest', ctypes.c_size_t * 7)]
    c = Counters()
    c.size = ctypes.sizeof(c)
    if not ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.c_void_p(int(process._handle)), ctypes.byref(c), c.size):
        raise ctypes.WinError()
    return c.peak


def project(shapes):
    return dict(materials=[dict(id='metal', color=[142, 87, 77])], studio_yaw_deg=32,
                parts=[dict(part_id=f'p{i}', material='metal', translate=[i*4, 0, 0], shape=s)
                       for i, s in enumerate(shapes)])


def workloads(train):
    box = dict(type='box', size=[2, 2, 2])
    bevel = dict(box, bevel=dict(radius=0.125, segments=3 if train else 4))
    cage = dict(type='control_cage', positions=[[-1,-1,1],[1,-1,1],[1,1,1],[-1,1,1],
                 [-1,-1,-1],[1,-1,-1],[1,1,-1],[-1,1,-1]], levels=2 if train else 1,
                faces=[[0,[0,1,2,3]],[1,[7,6,5,4]],[2,[1,5,6,2]],[3,[4,5,1,0]],[4,[3,2,6,7]],[5,[0,3,7,4]]])
    panel = dict(type='parametric_surface', thickness=0.1, tolerance=0.025,
                 control=[[[x,y,(int(x in (1,2)) if train else int(y in (1,2)))] for x in range(4)] for y in range(4)])
    tool = dict(type='csg', op='difference' if train else 'union', left=box, right=dict(type='box',size=[1]*3),
                translate=[1,0.093,-0.017])
    bend = dict(type='ffd', source=bevel, displacements=[[[[0,0,0],[1,0.25,0]]]*2]*2)
    for name, shape in [('bevel',bevel),('subdivision',cage),('patch',panel),('boolean',tool),('ffd',bend)]:
        yield name, project([shape])
    edit = project([box])
    edit['ops']=[dict(type='topo_edit', part_id='p0', operator='loop_cut', normal=[0,1,0], offset=0.12 if train else 0.25)]
    yield 'topology', edit


def run(a):
    root=a.out.resolve()
    exe=a.exe.resolve()
    root.mkdir(parents=True)
    env=dict(os.environ, MANDREL_SHADER_CACHE=str(root/'cache'))
    if a.trace:
        env['MANDREL_PERF']='1'
    else:
        env.pop('MANDREL_PERF',None)
    samples=collections.defaultdict(list)
    logs=[]
    def timed(label, fn):
        start=time.perf_counter_ns()
        v=fn()
        samples[label].append(time.perf_counter_ns()-start)
        return v

    def cli(*args):
        p=sp.run([exe,*args],cwd=root,env=env,stdout=sp.PIPE,stderr=log)
        if p.returncode:
            raise RuntimeError((args, p.stdout[-1200:],root/'events.log'))
        return json.loads(p.stdout)

    def session():
        return sp.Popen([exe,'mcp'],cwd=root,env=env,stdin=sp.PIPE,stdout=sp.PIPE,stderr=log)

    def call(p,label,tool,**args):
        msg=dict(jsonrpc="2.0",id=len(logs)+1,method="tools/call",params=dict(name=tool,arguments=args))
        req=json.dumps(msg,separators=(',',':')).encode()+b'\n'
        def rpc():
            p.stdin.write(req)
            p.stdin.flush()
            return p.stdout.readline()
        data=timed(label,rpc)
        row=json.loads(data)['result']
        if row['isError']:
            raise RuntimeError((label,row['structuredContent']))
        result=row['structuredContent']
        if tool in ('render','bake'):
            adapter=result['adapter']
            if adapter['actual']!='hardware':
                raise RuntimeError(adapter)
            adapters.add(adapter['name'])
        logs.append((label,len(req),len(data),result))
        return result

    adapters=set()
    gpu=None
    if a.gpu and shutil.which('nvidia-smi'):
        gpu=sp.Popen(['nvidia-smi','--query-gpu=memory.used','--format=csv,noheader,nounits','-lms','250'],
                     stdout=(root/'vram.csv').open('wb'))
    ram=[]
    try:
        with (root/'events.log').open('wb') as log:
            for i in range(a.n):
                timed('first_start' if not i else 'process_start',lambda: sp.run([exe,'--version'],cwd=root,env=env,check=True,stdout=sp.PIPE))
            shapes=[dict(type='sphere',radius=1,segments=20 if a.train else 24,rings=12),
                    dict(type='cylinder',radius=1,height=2,segments=32),dict(type='box',size=[1,1,1])]
            doc=project(shapes)
            (root/'parts.json').write_text(json.dumps(doc))
            if a.geometry:
                for name,scene in workloads(a.train):
                    file=name+'.json'
                    (root/file).write_text(json.dumps(scene))
                    for i in range(a.n):
                        timed(name,lambda:cli('inspect',file))
            with session() as p:
                call(p,'load','load',path='parts.json')
                for i in range(a.n):
                    call(p,'inspect','inspect')
                    call(p,'move','scene_edit',scope='part',id='p2',field='translate',value=[8,i%2,0])
                    call(p,'shape','scene_edit',scope='part',id='p2',field='shape',value=dict(type='box',size=[i%2+1,1,1]))
                    call(p,'closest','query_surface',kind='closest',a='p0',b='p1')
                    call(p,'export','export',args=['--without-maps','-o',f'parts{i}.mgb'])
                ram.append(peak(p))
            if a.gpu:
                atlas=project([dict(type='box',size=[1,1,2 if a.train else 1])])
                atlas['materials'][0].update(roughness=0.375,self_ao_only=True,graph=dict(
                    nodes=dict(paint=dict(op='color',srgb=[176,95,41])), outputs=dict(base_color='paint')))
                atlas['bake']=dict(resolution=256,seed=413 if a.train else 131,ao_samples=1,ao_radius=0.1,edge_width=0.01)
                (root/'atlas.json').write_text(json.dumps(atlas))
                hw=['--adapter','hardware']
                with session() as p:
                    call(p,'load_atlas','load',path='atlas.json')
                    for i in range(a.n):
                        call(p,'material','material_edit',material='metal',node='paint',value=dict(op='color',srgb=[175+i%2,95,41]))
                    call(p,'undo','undo')
                    call(p,'cold_bake','bake',args=hw)
                    for i in range(a.n):
                        r=call(p,'reuse_bake','bake',args=hw)
                        if r['reused_atlases']!=['main']:
                            raise RuntimeError(r)
                    def draw(p,label,name,view):
                        call(p,label,'render',args=hw+['--view',view,'--size','96','-o',name+'.png'])
                    draw(p,'first_render','first','front')
                    for i in range(a.frames):
                        draw(p,'warm_render',f'frame{i}',['front','iso','right'][i%3])
                    ram.append(peak(p))
                if digest(root/'first.png')!=digest(root/'frame0.png'):
                    raise RuntimeError('same-view mismatch')
                # Reload the exact project used for the bake.
                with session() as p:
                    call(p,'reload','load',path='atlas.json')
                    if a.n>1:
                        call(p,'restore','material_edit',material='metal',node='paint',value=dict(op='color',srgb=[175+(a.n-2)%2,95,41]))
                    draw(p,'disk_render','disk','front')
                    if digest(root/'first.png')!=digest(root/'disk.png'):
                        raise RuntimeError('cross-process mismatch')
                    ram.append(peak(p))
                if a.train:
                    src=next(Path('target').glob('alignment-t05-*/fixture.png'))
                    shutil.copyfile(src,root/'fixture.png')
                    steps=json.loads(Path(__file__).with_name('single-view.json').read_text())
                    steps[7]['adapter']=steps[9]['spec']['adapter']=steps[10]['adapter']='hardware'
                    (root/'fit.json').write_text(json.dumps(steps))
                    timed('fit',lambda:cli('studio','fit.json'))
    finally:
        if gpu:
            gpu.terminate()
            gpu.wait()
    events=collections.defaultdict(list)
    for line in (root/'events.log').read_text(errors='replace').splitlines():
        if line.startswith('mandrel.perf '):
            _,label,value=line.split()
            events[label].append(int(value))
    (root/'rpc.json').write_text(json.dumps(logs))
    files={str(p.relative_to(root)):digest(p) for p in root.rglob('*') if p.suffix in ('.mgb','.png','.exr')}
    result=dict(exe=digest(exe),training=a.train,trace=a.trace,adapters=sorted(adapters),ram_peak_bytes=ram,
                ns={k:stats(v) for k,v in samples.items()},events={k:stats(v) for k,v in events.items()},
                samples=samples,files=files)
    if gpu:
        result['board_peak_mib']=max(map(int,(root/'vram.csv').read_text().split()))
    (root/'report.json').write_text(json.dumps(result,indent=2))
    if a.compare:
        old=json.loads(a.compare.read_text())
        if old['files']!=files or old['adapters']!=result['adapters'] or old['training']!=a.train:
            raise RuntimeError('artifact or adapter mismatch')
        # These source fingerprints intentionally include the implementation files.
        # Preserve raw results and record every changed top-level field.
        prior=json.loads(a.compare.with_name('rpc.json').read_text())
        changes=[]
        for i, ((label,_,_,before),(name,_,_,after)) in enumerate(zip(prior,logs,strict=True)):
            if label!=name:
                raise RuntimeError((label,name))
            for field in before.keys()|after.keys():
                if field not in before or field not in after:
                    raise RuntimeError((label,field))
                if before[field]!=after[field]:
                    changes.append([i,label,field])
                    if field not in ('key','resources','bake_key'):
                        raise RuntimeError((label,field))
        (root/'changed.json').write_text(json.dumps(changes,indent=2))
    print(root, result['ns'],flush=True)


if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('exe',type=Path)
    parser.add_argument('out',type=Path)
    parser.add_argument('--n',type=int,default=10)
    parser.add_argument('--frames',type=int,default=5)
    parser.add_argument('--compare',type=Path)
    for flag in ('gpu','geometry','trace','train'):
        parser.add_argument('--'+flag,action='store_true')
    run(parser.parse_args())
