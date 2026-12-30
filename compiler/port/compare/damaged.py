import subprocess,os,glob,random,re,sys
ROOT=os.path.abspath(os.path.join(os.path.dirname(__file__),'../../..'))
os.makedirs('/tmp/op/dam',exist_ok=True); os.chdir('/tmp/op/dam')
A=ROOT+'/compiler/target/release/opc'; X='/tmp/op/opc1r'
fs=sorted(glob.glob('/tmp/op/syn/*')); random.Random(int(sys.argv[2])).shuffle(fs); same=bad=msgs=0
for f in fs[:int(sys.argv[1])]:
    b=open(f,'rb').read(); open('p.op','wb').write(b)
    env=dict(os.environ,OPC_CACHE='off')
    try:
        a=subprocess.run([A,'check','p.op'],capture_output=True,env=env,timeout=60)
        c=subprocess.run([X,'emit','--check','p=p.op'],capture_output=True,env=env,timeout=60)
    except subprocess.TimeoutExpired: print('TIMEOUT',f); bad+=1; continue
    x=re.sub(rb'\n?\d+ problems? in 1 module.*\n?$',b'',a.stderr+a.stdout).strip(); y=(c.stderr+c.stdout).strip(); msgs+=x.count(b'error[')
    if x==y: same+=1
    else: bad+=1; print('DIFF',f,a.returncode,c.returncode)
print('same',same,'different',bad,'messages',msgs)
