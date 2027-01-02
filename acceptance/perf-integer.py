"""Rotate candidate order each round. Compare the exact saved integer assets."""
from pathlib import Path
import subprocess
import time
import json
import sys
from performance import stats, digest

out=Path(sys.argv[1]).resolve()
out.mkdir(parents=True)
job=json.loads(Path(sys.argv[2]).read_bytes())
bins=[Path(path).resolve() for path in sys.argv[3:]]
reference=None
samples={str(path):[] for path in bins}
for i in range(21):
    for path in bins[i%len(bins):]+bins[:i%len(bins)]:
        name=out / ('model-'+str(i)+'-'+str(bins.index(path))+'.nm.json')
        spec=out/'job.json'
        spec.write_text(json.dumps(dict(job,save=str(name))))
        start=time.perf_counter_ns()
        subprocess.run([path,spec],stdout=subprocess.DEVNULL,check=True)
        elapsed=time.perf_counter_ns()-start
        current=digest(name)
        if reference is None:
            reference=current
        elif reference!=current:
            raise RuntimeError((i,path,'asset mismatch'))
        if i:
            samples[str(path)].append(elapsed)
summary={path:dict(sha256=digest(Path(path)),ns=stats(v)) for path,v in samples.items()}
(out/'report.json').write_text(json.dumps(dict(summary=summary,samples=samples,asset=reference),indent=2))
print(summary)
