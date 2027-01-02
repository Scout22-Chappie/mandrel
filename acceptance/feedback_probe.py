"""Black-box CLI/MCP protocol checks on the caller's frozen executable."""
import exact_json as json
from fractions import Fraction
import sys
import subprocess
from pathlib import Path

exe,out=map(lambda s:Path(s).resolve(),sys.argv[1:])
out.mkdir(parents=True)
children=[]
def start():
    p=subprocess.Popen([exe,"mcp"],cwd=out,stdin=subprocess.PIPE,stdout=subprocess.PIPE)
    children.append(p)
    return p

checks=[]
def require(name,passed):
    checks.append(dict(name=name,passed=passed))
    if not passed:
        raise AssertionError(name)

def rpc(p,method,params):
    req=dict(jsonrpc="2.0",id=1,method=method,params=params)
    p.stdin.write((json.dumps(req)+"\n").encode())
    p.stdin.flush()
    return json.loads(p.stdout.readline())["result"]

def call(name,args,fail=False,options=None):
    params={"name":name,"arguments":args}
    if options is not None:
        params["_meta"]={"mandrel":options}
    result=rpc(p,"tools/call",params)
    if result["isError"]!=fail:
        raise RuntimeError(str(result)[:400])
    return result["structuredContent"]

p=start()
info=rpc(p,"initialize",{})["serverInfo"]
require("brand",info==dict(name="mandrel",title="Mandrel",version=subprocess.check_output([exe,"--version"]).decode().strip().split()[-1]))
p.stdin.write(b'{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"save","arguments":{"path":"a","path":"b"}}}\n')
p.stdin.flush()
require("duplicate keys",json.loads(p.stdout.readline())["error"]["code"]==-32700)
call("configure",{"transport":"structured"})
require("missing commands",call("studio",{},True)["error"]["code"]=="invalid_tool_input")
require("invalid mode",call("configure",{"mode":"unknown"},True)["error"]["code"]=="invalid_tool_input")
scene=dict(materials=[dict(id="neutral",color=[10,20,30])],parts=[
    dict(part_id=f"p{i}",material="neutral",translate=[i*2,0,0],shape=dict(type="box",size=[1,1,1])) for i in range(9)])
ref=call("new",dict(path="project.json",project=scene))["details"]
page=call("details",dict(reference=ref,pointer="/parts",offset=2,top_k=3,fields=["part_id"]))
require("page metadata",page==dict(items=[dict(part_id=f"p{i}") for i in range(2,5)],next=5,omitted=6,total=9))
require("invalid offset",call("details",dict(reference=ref,pointer="/parts",offset=10),True)["error"]["code"]=="invalid_tool_input")
require("stale precondition",call("save",{},True,{"since_rev":0})["error"]["code"]=="revision_mismatch" and not (out/"project.json").exists())
other=children[0]
p=start()
require("other connection",call("details",dict(reference=ref),True)["error"]["message"]=="different_session")
p=other
for _ in range(33):
    call("inspect",{})
require("eviction",call("details",dict(reference=ref),True)["error"]["message"]=="unknown_or_evicted")
call("save",{})
saved=(out/"project.json").read_bytes()
call("studio",dict(commands=[dict(op="native_open",path="project.json")]))
commands=[dict(op="native_edit",changes=[dict(pointer="/parts/0/translate/0",value=Fraction(i,1024))]) for i in range(64)]
commands.append(dict(op="native_edit",changes=[dict(pointer="/parts/0/shape/size/0",value=-1)]))
e=call("studio",dict(commands=commands),True,{"last":True})
require("last operation failure",e["rolled_back"] and "operation 64" in e["error"]["message"])
r=call("studio",dict(commands=[dict(op="native_query")]),options=dict(mode="full"))
require("rollback",r["results"]==[scene] and (out/"project.json").read_bytes()==saved)
request=dict(commands=[dict(op="preflight")]*5,output=dict(mode="compact",steps=[1,3]))
(out/"job.json").write_text(json.dumps(request))
cli=json.loads(subprocess.check_output([exe,"studio","job.json"],cwd=out))
require("CLI selection",[x["step"] for x in cli["results"]]==[1,3] and "details" not in cli)
for process in children:
    process.stdin.close()
    if process.wait()!=0:
        raise RuntimeError("unclean MCP shutdown")
(out/"checks.json").write_text(json.dumps(checks,indent=2))
print(len(checks),"protocol checks passed")
