# Compares what both compilers say about every wrong program of the test files.
import re,subprocess,os,sys,glob
ROOT=os.path.abspath(os.path.join(os.path.dirname(__file__),'../../..'))
os.makedirs('/tmp/op/msgs',exist_ok=True); os.chdir('/tmp/op/msgs')
A=ROOT+'/compiler/target/release/opc'; X='/tmp/op/opc1r'
T=ROOT+'/compiler/crates/opoka-query/tests/'
progs=[]
for f in ['codes.txt','ownership.txt','features.txt','library.txt']:
    if not os.path.exists(T+f): continue
    for part in re.split(r'^#### ',open(T+f).read(),flags=re.M)[1:]:
        head,body=part.split('\n',1); progs.append((f+': '+head,body))
for f in sorted(glob.glob(ROOT+'/tests/failing/*.op')+glob.glob(ROOT+'/specification/examples/**/*.op',recursive=True)): progs.append((f,open(f).read()))
same=bad=0; msgs=0
for head,body in progs:
    open('p.op','w').write(body)
    env=dict(os.environ,OPC_CACHE='off')
    a=subprocess.run([A,'check','p.op'],capture_output=True,text=True,env=env,timeout=60)
    try: b=subprocess.run([X,'emit','--check','p=p.op'],capture_output=True,text=True,env=env,timeout=60)
    except subprocess.TimeoutExpired: bad+=1; print('TIMEOUT',head); continue
    x=re.sub(r'(?:p\.op:\d+: a hole.*\n)*\n?\d+ problems?(?: and \d+ holes?)? in 1 module.*\n?$','',a.stderr+a.stdout).strip(); y=(b.stderr+b.stdout).strip()
    msgs+=x.count('error[')
    if x==y: same+=1
    else:
        bad+=1
        if bad<=int(sys.argv[1]) if len(sys.argv)>1 else 12:
            xl,yl=x.split('\n'),y.split('\n'); d=next((i for i,(p,q) in enumerate(zip(xl+['<end>'],yl+['<end>'])) if p!=q),0)
            print('DIFF',head,'| rust:',(xl+['<end>'])[d][:160],'| opoka:',(yl+['<end>'])[d][:160], '| exit',b.returncode)
print('programs',len(progs),'same',same,'different',bad,'messages',msgs)
