"""Developer regression. No Mandrel decoding or selection code imported."""
from pathlib import Path
from struct import pack, unpack_from, iter_unpack
from hashlib import sha256
from time import perf_counter_ns
import argparse, json, subprocess, zlib, traceback, ctypes, shutil

def digest(p):
    return sha256(p.read_bytes()).hexdigest()

def attr(k,t,b):
    return k.encode()+b'\0'+t.encode()+b'\0'+pack('<I',len(b))+b

def exr(w,h,px,kind=2,order='GARB',origin=(-7,3)):
    x,y=origin
    box=pack('<4i',x,y,x+w-1,y+h-1)
    channels=b''.join(c.encode()+b'\0'+pack('<4i',kind,0,1,1) for c in order)+b'\0'
    header=pack('<II',20000630,2)+attr('channels','chlist',channels)+attr('compression','compression',bytes(1))
    for key in ['dataWindow','displayWindow']:
        header+=attr(key,'box2i',box)
    header+=attr('lineOrder','lineOrder',bytes(1))+attr('pixelAspectRatio','float',pack('<f',1))
    header+=attr('screenWindowCenter','v2f',bytes(8))+attr('screenWindowWidth','float',pack('<f',1))+b'\0'
    rows=[]
    for j in range(h):
        raw=b''.join(pack('<I' if kind==2 else '<H',p['RGBA'.index(c)]) for c in order for p in px[j*w:(j+1)*w])
        rows.append(pack('<iI',y+j,len(raw))+raw)
    return header+b''.join(pack('<Q',len(header)+8*h+len(rows[0])*j) for j in range(h))+b''.join(rows)

def read_exr(b,kind=2,channels='RGBA'):
    assert unpack_from('<II',b)==(20000630,2)
    pos=8
    fields={}
    while b[pos]:
        k,t,_=b[pos:].split(b'\0',2)
        pos+=len(k)+len(t)+2
        n,=unpack_from('<I',b,pos)
        fields[k]=b[pos+4:pos+4+n]
        pos+=4+n
    assert fields[b'compression']==bytes(1)
    x,y,r,d=unpack_from('<4i',fields[b'dataWindow'])
    w,h=r-x+1,d-y+1
    names=[]
    s=fields[b'channels']
    while s!=b'\0':
        c,s=s.split(b'\0',1)
        assert unpack_from('<4i',s)==(kind,0,1,1)
        names.append(c.decode())
        s=s[16:]
    assert sorted(names)==sorted(channels),names
    out=[]
    rowbytes=2*kind*w*len(names)
    assert len(b)==pos+1+8*h+h*(8+rowbytes)
    for j in range(h):
        off,=unpack_from('<Q',b,pos+1+8*j)
        assert unpack_from('<iI',b,off)==(j+y,rowbytes)
        planes={c:unpack_from('<'+str(w)+('I' if kind==2 else 'H'),b,off+8+k*w*kind*2) for k,c in enumerate(names)}
        out.extend(zip(*(planes[c] for c in channels)))
    return (w,h,x,y),out

def chunk(k,b):
    return pack('>I',len(b))+k+b+pack('>I',zlib.crc32(k+b))

def ramp(bits):
    side=256
    raw=b''.join(b'\0'+b''.join(pack('>4H' if bits==16 else '>4B',i,65535-i,(i*73)%65536,(i*139)%65536) if bits==16 else bytes([i%256,i//256,255-i%256,(i*139)%256]) for i in range(j,j+256)) for j in range(0,65536,256))
    return b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',pack('>IIBBBBB',side,side,bits,6,0,0,0))+chunk(b'IDAT',zlib.compress(raw))+chunk(b'IEND',b'')

def read_png(b):
    assert b[:8]==b'\x89PNG\r\n\x1a\n'
    w,h,bits,kind,comp,fil,inter=unpack_from('>IIBBBBB',b,16)
    assert kind in (0,2,6) and not (comp or fil or inter)
    step={0:1,2:3,6:4}[kind]*bits//8
    raw=b''
    pos=8
    while pos<len(b):
        length,t=unpack_from('>I4s',b,pos)
        data=b[pos+8:pos+8+length]
        assert zlib.crc32(t+data)==unpack_from('>I',b,pos+8+length)[0]
        if t==b'IDAT':raw+=data
        pos+=length+12
    rows=zlib.decompress(raw)
    stride=w*step+1
    assert len(rows)==stride*h
    last=bytearray(stride-1)
    dst=bytearray()
    for i in range(0,len(rows),stride):
        row=bytearray(rows[i+1:i+stride])
        for j in range(len(row)):
            a=row[j-step] if j>=step else 0
            u=last[j]
            c=last[j-step] if j>=step else 0
            v=a+u-c
            d=[0,a,u,(a+u)//2,min((a,u,c),key=lambda n:abs(n-v))][rows[i]]
            row[j]=(row[j]+d)&255
        dst+=row
        last=row
    return (w,h,bits,kind),dst

def equal(a,b):
    assert len(a)==len(b),'length'
    for i,(x,y) in enumerate(zip(a,b)):
        assert x==y,(i,x,y)

def bits(x):
    return unpack_from('<I',pack('<f',x))[0]

def measured(command,root,sequence):
    # Peak working set for the command itself. Device memory includes
    # other processes, so keep the samples rather than attributing deltas.
    class Counters(ctypes.Structure):
        _fields_=[('size',ctypes.c_uint32),('faults',ctypes.c_uint32),('peak',ctypes.c_size_t),('rest',ctypes.c_size_t*7)]
    stats=Counters()
    stats.size=ctypes.sizeof(stats)
    gpu=root/f'gpu{sequence}.csv'
    query=shutil.which('nvidia-smi')
    monitor=None
    with gpu.open('wb') as output:
        if query:
            monitor=subprocess.Popen([query,'--query-gpu=memory.used','--format=csv,noheader,nounits','-lms','250'],stdout=output)
        try:
            start=perf_counter_ns()
            with subprocess.Popen(command,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as proc:
                stdout,stderr=proc.communicate()
                elapsed=(perf_counter_ns()-start)//1000000
                if not ctypes.windll.psapi.GetProcessMemoryInfo(ctypes.c_void_p(int(proc._handle)),ctypes.byref(stats),stats.size):
                    raise ctypes.WinError()
                p=subprocess.CompletedProcess(command,proc.returncode,stdout,stderr)
        finally:
            if monitor is not None:
                monitor.terminate()
                monitor.wait()
    samples=[int(v) for v in gpu.read_text().splitlines() if v.strip().isdigit()]
    return p,dict(wall_ms=elapsed,peak_working_set=stats.peak,device_total_peak_mib=max(samples,default=None),samples=len(samples))

def check_auto(record,ref,folder):
    # Independent, full-resolution storage oracle for the controlled maps.
    # All raw source values in this scene are exact multiples of 2^-32.
    expected={}
    for name,target in record['maps'].items():
        n=target['channels']
        _,truth=read_exr((ref/frozen_filename(ref,name)).read_bytes(),channels='RGBA'[:n])
        unit=1<<32
        budget=unit//(1000000 if name=='height_mm' else 100000)
        nums={unpack_from('<f',pack('<I',v))[0] for px in truth for v in px}
        def accepts(x,format_name):
            if format_name.startswith('unorm'):
                if x<0 or x>1:return False
                scale=(1<<int(format_name[5:]))-1
                y=round(x*scale)/scale
            else:
                if abs(x)>65504:return False
                y=unpack_from('<e',pack('<e',x))[0]
                if x and not y:return False
            return abs(round(x*unit)-round(y*unit))<=budget
        kind=next(k for k in ['unorm8','unorm16','float16','float32'] if k=='float32' or all(accepts(x,k) for x in nums))
        expected[name]=kind
        assert target['sample']==kind,(name,target['sample'],kind)
        payload=(folder/target['file']).read_bytes()
        if kind=='float32':
            _,samples=read_exr(payload,channels='RGBA'[:n])
            equal(samples,truth)
            continue
        if kind=='float16':
            _,samples=read_exr(payload,kind=1,channels='RGBA'[:n])
            pack_word=lambda x:unpack_from('<H',pack('<e',x))[0]
        else:
            (w,h,b,layout),raw=read_png(payload)
            assert (w,h,b)==(256,256,int(kind[5:]))
            samples=list(iter_unpack('>'+str(n)+('H' if b==16 else 'B'),raw))
            pack_word=lambda x:round(x*((1<<b)-1))
        values=[tuple(pack_word(unpack_from('<f',pack('<I',v))[0]) for v in pixel) for pixel in truth]
        equal(samples,values)
    return expected

def frozen_filename(ref,name):
    return json.loads((ref/'manifest.json').read_text())['maps'][name]['file']

def suite(root,invoke,report):
    def transfer(data,kind,ext,label):
        src=root/(label+'.in.'+ext)
        out=root/(label+'.out.'+ext)
        src.write_bytes(data)
        job=root/(label+'.json')
        job.write_text(json.dumps(dict(input=str(src),output=str(out),precision=dict(mode=kind,gpu_bytes=32768))))
        invoke('texture',job)
        return out.read_bytes()
    for n in (8,16):
        b=ramp(n)
        result=transfer(b,'unorm'+str(n),'png','ramp'+str(n))
        assert read_png(b)==read_png(result)
        report['passed'].append('PNG'+str(n)+' exhaustive')
    for k in (1,2):
        for order in ('GBR','GARB'):
            pixels=[(0x80000000,1,i+0x3f000000,0x7f7fffff-i) if k==2 else (0x8000,1,0x3800+i,0x7bff-i) for i in range(35)]
            src=exr(7,5,pixels,k,order)
            dst=transfer(src,'float'+str(16*k),'exr','scan'+str(k)+order)
            channels='RGBA'[:len(order)]
            assert read_exr(src,k,channels)==read_exr(dst,k,channels)
            report['passed'].append('EXR '+str(k)+order)
    # Real file corruption and explicit refusal must leave the old file intact.
    job=root/'invalid.json'
    out=root/'protected.exr'
    out.write_bytes(dst)
    for label,src,mode,limit in [
        ('NaN',exr(1,1,[(0x7fc00000,0,0,0)]),'float32',4096),
        ('infinity',exr(1,1,[(0,0x7f800000,0,0)]),'float32',4096),
        ('truncated',dst[:-1],'float32',4096),
        ('HALF overflow',exr(1,1,[(bits(65536),0,0,0)]),'float16',4096),
        ('budget exhausted',dst,'float32',1)]:
        path=root/'error.exr'
        path.write_bytes(src)
        job.write_text(json.dumps(dict(input=str(path),output=str(out),precision=dict(mode=mode,gpu_bytes=limit))))
        invoke('texture',job,fail='invalid_precision')
        assert out.read_bytes()==dst
        report['faults'].append(label)
    # An imported linear texel is multiplied inside the actual graph.
    # Red and green are adjacent binary32 values on both sides of the multiply.
    seed=(0x3f000000,0x3f000001,bits(8),bits(1))
    (root/'source.exr').write_bytes(exr(1,1,[seed]))
    nodes={'source':dict(op='image',path='source.exr'),'coord':dict(op='local_mm'),
        'look':dict(op='sample',image='source',coord='coord',period=8),
        'gain':dict(op='scalar',value=2),'light':dict(op='multiply',a='look',b='gain'),
        'base':dict(op='linear_color',space='linear_srgb',value=[0.25,0.5,0.75]),
        'rough':dict(op='scalar',value=0.375),'height':dict(op='scalar',value=-0.125)}
    graph=dict(nodes=nodes,outputs=dict(base_color='base',roughness='rough',emissive='light',height_mm='height'))
    spec=dict(studio_yaw_deg=32,materials=[dict(id='metal',color=[45,55,70],roughness=0.375,metallic=0,graph=graph)],
        parts=[dict(part_id='plate',material='metal',shape=dict(type='box',size=[1,1,1]))],
        bake=dict(resolution=256,seed=131,ao_samples=1,ao_radius=0.1,edge_width=0.01,
                  precision=dict(mode='float32',evidence=True,gpu_bytes=4000000)))
    project=root/'plate.json'
    def save():
        project.write_text(json.dumps(spec))
    save()
    (root/'frozen-plate.json').write_bytes(project.read_bytes())
    (root/'frozen-source.exr').write_bytes((root/'source.exr').read_bytes())
    hw=['--adapter','hardware']
    manifest=invoke('bake',project,*hw)
    maps=root/'plate.maps'
    cov=list(iter_unpack('<I',(maps/manifest['statistics']['readback']['coverage']).read_bytes()))
    active=[i for i,(m,) in enumerate(cov) if m]
    assert len(cov)==65536 and len(active)>0 and len(active)==manifest['covered_texels']
    expected=(bits(1),0x3f800001,bits(16),bits(1))
    data=(maps/manifest['maps']['emissive']['file']).read_bytes()
    meta,actual=read_exr(data)
    assert meta==(256,256,0,0)
    equal([actual[i] for i in active],[expected]*len(active))
    raw=list(iter_unpack('<4I',(maps/manifest['statistics']['readback']['emissive']).read_bytes()))
    equal([raw[i][:3] for i in active],[expected[:3]]*len(active))
    for name,channels,truth in [('height_mm','R',(bits(-0.125),)),('base_color','RGBA',tuple(map(bits,[0.25,0.5,0.75,1]))),('roughness','R',(bits(0.375),))]:
        _,v=read_exr((maps/manifest['maps'][name]['file']).read_bytes(),channels=channels)
        equal([v[i] for i in active],[truth]*len(active))
    report['passed'].append('graph multiply and GPU readback '+str(len(active)))
    for label,fault in [('swap',expected[1::-1]+expected[2:]),('clip',tuple([bits(1)]*4)),('half', (bits(1),bits(1),bits(16),bits(1))),('identity',seed),('alpha',(expected[0],expected[1],expected[2],0))]:
        copy=actual.copy()
        copy[active[-1]]=fault
        try:equal(copy,actual)
        except AssertionError:report['faults'].append(label)
        else:raise AssertionError(label)
    asset=root/'asset.mgb'
    invoke('export',project,'-o',asset)
    invoke('export',project,'-o',root/'portable.mobj')
    for line in (root/'portable.mmtl').read_text().splitlines():
        if line.startswith('map_'):assert (root/line.split(' ',1)[1]).is_file()
    blob=asset.read_bytes()
    length,=unpack_from('<I',blob,12)
    doc=json.loads(blob[20:20+length])
    assert doc['asset']['format']=='mandrel-binary-1-linear-1'
    img=next(im for im in doc['images'] if im['semantic']=='emissive')
    view=doc['bufferViews'][img['bufferView']]
    off=28+length+view['byteOffset']
    assert img['mimeType']=='image/x-exr' and blob[off:off+view['byteLength']]==data
    report['passed'].append('embedded payload and relative paths')
    maps.rename(root/'offline')
    def draw(label,channel,*extra):
        dest=root/label
        invoke('render',project,'-o',dest,'--maps-from',asset,'--view','front','--size','65','--pass',channel,*hw,*extra)
        return dest.read_bytes()
    _,v=read_exr(draw('emission.exr','emissive'))
    assert v[32*65+32]==expected,v[32*65+32]
    equal([p for p in v if p[3]],[expected]*sum(p[3]!=0 for p in v))
    report['passed'].append('MGB to emissive adjacent pair')
    _,v=read_exr(draw('hdr.exr','shaded'))
    assert v[32*65+32][2]>=bits(16),v[32*65+32]
    report['passed'].append('pre-tone shaded')
    meta,px=read_png(draw('base.png','base_color','--sample','unorm16'))
    assert meta==(65,65,16,6)
    assert unpack_from('>4H',px,8*(32*65+32))==(16384,32768,49151,65535)
    report['passed'].append('linear PNG16')
    corrupt=bytearray(blob)
    corrupt[off+view['byteLength']-1]^=1
    bad=root/'bad.mgb'
    bad.write_bytes(corrupt)
    invoke('render',project,'-o',root/'bad.exr','--maps-from',bad,*hw,fail='invalid_precision')
    report['faults'].append('embedded payload')
    for policy in ('float32','auto'):
        p=spec['bake']['precision']
        p.pop('gpu_bytes',None)
        p['mode']=policy
        save()
        for j in range(2):
            m=invoke('bake',project,*hw)
            b=(maps/m['maps']['emissive']['file']).read_bytes()
            if policy=='float32':assert b==data
            report['performance'].append(dict(mode=policy,iteration=j,wall_ms=report['runs'][-1]['wall_ms'],ram=report['runs'][-1]['peak_working_set'],device_mib=report['runs'][-1]['device_total_peak_mib'],error_q32=max(x['max_error_q32'] for x in m['maps'].values()),bytes=sum(x['bytes'] for x in m['maps'].values()),formats={k:v['sample'] for k,v in m['maps'].items()}))
    report['passed'].append('whole vs striped')
    report['auto_reference']=check_auto(m,root/'offline',maps)
    report['passed'].append('independent auto samples')
    (root/'source.exr').write_bytes(exr(1,1,[(seed[0],seed[1]+1,*seed[2:])]))
    invoke('render',project,'-o',root/'stale.png',*hw,fail='stale_bake')
    report['faults'].append('same-name changed source')
    spec['bake']['precision']=dict(mode='float32')
    save()
    changed=invoke('bake',project,*hw)
    _,changed_pixels=read_exr((maps/changed['maps']['emissive']['file']).read_bytes())
    changed_expected=(bits(1),0x3f800002,bits(16),bits(1))
    equal([changed_pixels[i] for i in active],[changed_expected]*len(active))
    invoke('render',project,'-o',root/'changed.exr','--view','front','--size','65','--pass','emissive',*hw)
    _,changed_image=read_exr((root/'changed.exr').read_bytes())
    assert changed_image[32*65+32]==changed_expected
    report['passed'].append('one changed source bit through graph and rendering')
    # Bilinear midpoint with an invisible HDR neighbour. The output is a
    # straight-alpha colour, even after multiple mip levels.
    graph['nodes']={
        'src':dict(op='image',path='alpha.exr'),
        'position':dict(op='vector',value=[0.5,0.5,0]),
        'rgb':dict(op='sample',image='src',coord='position',period=1),
        'coverage':dict(op='sample_alpha',image='src',coord='position',period=1)}
    graph['outputs']=dict(base_color='rgb',opacity='coverage')
    spec['bake']['precision']=dict(mode='float32')
    save()
    for hidden in [65536,-16]:
        (root/'alpha.exr').write_bytes(exr(2,1,[(bits(hidden),bits(12),0,0),tuple(map(bits,[0.25,0.5,0.75,1]))]))
        m=invoke('bake',project,*hw)
        assert m['reused_atlases']==[]
        data=(maps/m['maps']['base_color']['file']).read_bytes()
        _,pixels=read_exr(data)
        expected=tuple(map(bits,[0.25,0.5,0.75,0.5]))
        equal([pixels[i] for i in active],[expected]*len(active))
    cached=invoke('bake',project,*hw)
    assert cached['reused_atlases']==['main'] and cached['maps']==m['maps']
    report['passed'].append('hidden RGB independence, opacity, revision invalidation and cache hit')
    invoke('render',project,'-o',root/'alpha-out.exr','--view','front','--size','65','--pass','base_color',*hw)
    _,image=read_exr((root/'alpha-out.exr').read_bytes())
    assert image[32*65+32]==expected
    equal([p for p in image if p[3]],[expected]*sum(p[3]!=0 for p in image))
    report['passed'].append('alpha sampled after mips')
    # Preserve the good cache before damaging a separate test copy.
    maps.rename(root/'alpha-good')
    shutil.copytree(root/'alpha-good',maps)
    # A valid image with a different binding must be caught on cache reuse.
    (maps/m['maps']['base_color']['file']).write_bytes((maps/m['maps']['orm']['file']).read_bytes())
    invoke('bake',project,*hw,fail='invalid_map')
    report['faults'].append('valid same-sized replacement')
    maps.rename(root/'invalid-cache')
    (root/'alpha-good').rename(maps)

def main():
    ap=argparse.ArgumentParser()
    ap.add_argument('exe',type=Path)
    ap.add_argument('directory',type=Path)
    args=ap.parse_args()
    if not __debug__:raise RuntimeError('verification requires assertions')
    root=args.directory.resolve()
    root.mkdir(parents=True)
    exe=args.exe.resolve()
    report=dict(binary=digest(exe),verifier=digest(Path(__file__)),passed=[],runs=[],faults=[],performance=[],independent_review='pending')
    def invoke(*args,fail=None):
        command=list(map(str,[exe,*args]))
        if args[0]=='bake':
            p,measures=measured(command,root,len(report['runs'])+1)
        else:
            start=perf_counter_ns()
            p=subprocess.run(command,capture_output=True)
            measures=dict(wall_ms=(perf_counter_ns()-start)//1000000)
        record=dict(argv=command,code=p.returncode,**measures)
        report['runs'].append(record)
        (root/f"run{len(report['runs'])}.log").write_bytes(p.stdout+b'\n'+p.stderr)
        if fail:
            assert p.returncode!=0 and json.loads(p.stderr)['error']['code']==fail,p.stderr[:1000]
            return
        assert p.returncode==0,p.stderr[:2500]
        output=json.loads(p.stdout)
        if 'adapter' in output:
            a=output['adapter']
            assert a['actual']=='hardware' and '1050 Ti' in a['name'] and a['debug_layer'],a
            record['adapter']=a
        return output
    try:
        suite(root,invoke,report)
        assert digest(exe)==report['binary']
    except BaseException:
        report['failure']=traceback.format_exc()
        raise
    finally:
        report['files']={str(p.relative_to(root)):digest(p) for p in root.rglob('*') if p.is_file()}
        (root/'result.json').write_text(json.dumps(report,indent=2))
        print(report['passed'],report['faults'])
if __name__=='__main__':
    main()
