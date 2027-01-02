"""Independent KTX Software, DirectXTex and Basis Universal readers on Mandrel exchange output."""
from pathlib import Path
import json
import subprocess
import tempfile
from struct import pack, unpack_from
import zlib
from rgba import chunk, ramp, read_png

root = Path(__file__).resolve().parents[1]
cli = root / 'target/release/mandrel.exe'
tools = root / 'tmp/exchange-tools'
ktx = tools / 'ktx/bin/ktx.exe'
toktx = tools / 'ktx/bin/toktx.exe'
basis = tools / 'node_modules/basisu/bin/win/x64/basisu.exe'
texconv = tools / 'texconv.exe'
work = Path(tempfile.mkdtemp(prefix='codecs-', dir=root / 'target'))
print(work, flush=True)
report = {}


def run(*args):
    result = subprocess.run(args, cwd=work, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if result.returncode:
        raise RuntimeError((args, result.returncode, result.stdout.decode(errors='replace')))
    return result.stdout


def exchange(source, target, **kwargs):
    (work / 'job.json').write_text(json.dumps(dict(jobs=[dict(input=source, output=target, **kwargs)])))
    return json.loads(run(cli, 'exchange', 'job.json'))['results'][0]


def save(key, data):
    report[key] = data
    print(key, data, flush=True)
    (work / 'report.json').write_text(json.dumps(report, indent=2))


def rgba(file):
    shape, data = read_png((work / file).read_bytes())
    assert shape == (256, 256, 8, 6), shape
    return data


def compare(key, a, b, max_delta):
    assert len(a) == len(b)
    diff = [abs(x-y) for x,y in zip(a,b)]
    save(key,dict(samples=len(diff),changed=sum(x!=0 for x in diff),max_delta=max(diff)))
    assert max(diff) <= max_delta, key


(work / 'rgba.png').write_bytes(ramp(8))
# Drop alpha without compositing. The same integer ramp drives all codecs.
pixels = rgba('rgba.png')
rows = b''.join(bytes(1)+b''.join(pixels[i:i+3] for i in range(y,y+1024,4)) for y in range(0,len(pixels),1024))
(work / 'rgb.png').write_bytes(bytes.fromhex('89504e470d0a1a0a')+chunk(b'IHDR',pack('>IIBBBBB',256,256,8,2,0,0,0))+chunk(b'IDAT',zlib.compress(rows))+chunk(b'IEND',b''))
exchange('rgb.png','red.png',operations=[dict(op='channel',index=0)])
exchange('rgb.png','hdr.exr',sample='float16')
for codec in ['bc1','bc2','bc3','bc4','bc5','bc6h','bc6h_signed','bc7','zlib','zstd','uastc','uastc_zstd','etc1s']:
    source = {'bc1':'rgb.png','bc4':'red.png','bc5':'rgb.png','bc6h':'hdr.exr','bc6h_signed':'hdr.exr'}.get(codec,'rgba.png')
    filename = codec+'.ktx2'
    exchange(source,filename,compression=codec,operations=[dict(op='mipmaps')])
    run(ktx,'validate',filename)
    save(filename,'ktx validate passed')
    if codec in ['uastc','etc1s','uastc_zstd']:
        single=codec+'-one.ktx2'
        exchange(source,single,compression=codec)
        run(ktx,'transcode','--target','rgba8',single,'decoded-'+codec+'.ktx2')
        exchange('decoded-'+codec+'.ktx2','reference.png')
        exchange(single,'mandrel.png')
        compare(codec+' decode',rgba('reference.png'),rgba('mandrel.png'),1)
        if codec!='uastc_zstd':
            exchange(source,codec+'.basis',compression=codec,operations=[dict(op='mipmaps')])
            run(basis,'-validate',codec+'.basis')
            save(codec+'.basis','basisu -validate passed')
        external='external-'+codec+'.ktx2'
        run(toktx,'--t2','--encode',codec.split('_')[0],*(['--zcmp','3'] if codec=='uastc_zstd' else []),external,source)
        run(ktx,'transcode','--target','rgba8',external,'external-ref-'+codec+'.ktx2')
        exchange('external-ref-'+codec+'.ktx2','reference.png')
        exchange(external,'mandrel.png')
        compare('external '+codec,rgba('reference.png'),rgba('mandrel.png'),1)

(work / 'reference').mkdir()
for codec in ['bc6h','bc6h_signed','bc7']:
    hdr=codec!='bc7'
    name=codec+'.dds'
    exchange('hdr.exr' if hdr else 'rgba.png',name,compression=codec)
    run(texconv,'-nologo','-m','1','-ft','dds' if hdr else 'png','-f','R16G16B16A16_FLOAT' if hdr else 'R8G8B8A8_UNORM','-o','reference',name)
    if hdr:
        exchange(name,'mandrel.dds')
        def payload(path):
            b=path.read_bytes()
            assert unpack_from('<2I',b,12)==(256,256)
            offset=148 if b[84:88]==b'DX10' else 128
            assert len(b)-offset==256*256*8
            return memoryview(b)[offset:]
        assert payload(work/'reference'/name)==payload(work/'mandrel.dds')
        save(name,'DirectXTex half words exact')
    else:
        exchange(name,'mandrel.png')
        compare(name,rgba('reference/bc7.png'),rgba('mandrel.png'),0)
