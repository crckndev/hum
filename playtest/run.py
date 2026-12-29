"""Runs every scenario at once, or only the ones named: python playtest/run.py loop queue"""
import os,subprocess,sys
H=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,H); from rig import EXE,N
from scenarios import T
if not os.path.exists(EXE): sys.exit('Build it first: cargo build --profile quick --features dev')
os.makedirs(N,exist_ok=True)
# Takes the place of Spotify's player and passes everything on to the rig.
if not os.path.exists(N+'/soloist.exe'): subprocess.run(['rustc','-O','-o',N+'/soloist.exe',H+'/standin.rs'],check=True)
names=sys.argv[1:] or list(T); runs=[(n,subprocess.Popen([sys.executable,'-u',H+'/scenarios.py',n],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,encoding='utf-8',errors='replace')) for n in names]; bad=0
for n,p in runs:
    try: o=p.communicate(timeout=90)[0]
    except subprocess.TimeoutExpired: p.kill(); o=p.communicate()[0]+'\nFAIL took too long'
    ok='\nPASS ' in '\n'+o; bad+=not ok; print(f"{n}: {o.count('  ok ')} checks, "+('passed' if ok else 'FAILED\n'+o[-1800:]))
sys.exit(bad>0)
