import os,subprocess,re,sys
ROOT=os.path.abspath(os.path.join(os.path.dirname(__file__),'../../..'))
A=ROOT+'/compiler/target/release/opc'; X='/tmp/op/opc1r'
L=open(sys.argv[1]).read().split('\n')
def bad(ls):
    open('/tmp/op/dam/q.op','w').write('\n'.join(ls))
    try:
        a=subprocess.run([A,'check','q.op'],capture_output=True,cwd='/tmp/op/dam',timeout=20); c=subprocess.run([X,'emit','--check','q=q.op'],capture_output=True,cwd='/tmp/op/dam',timeout=20)
    except subprocess.TimeoutExpired: return False
    x=re.sub(rb'\n?\d+ problems? in 1 module.*\n?$',b'',a.stderr+a.stdout).strip()
    return x!=(c.stderr+c.stdout).strip()
n=max(1,len(L)//2)
while True:
    i=0; ch=False
    while i<len(L):
        t=L[:i]+L[i+n:]
        if t and bad(t): L=t; ch=True
        else: i+=n
    if n==1 and not ch: break
    n=max(1,n//2)
print('\n'.join(L))
