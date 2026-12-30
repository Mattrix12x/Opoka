#!/usr/bin/env python3
"""Judges the answers of round 3: programs that read standard input and write a result.

    python3 judge.py --opc PATH [--repaired] [--fix]        --fix runs `opc fix` first

Each program gets the examples of the task, inputs that are hard on purpose, and random ones, and its output has to be
the one of the short programs in Python below. The prompt did not say that `io.read_all()` gives bytes and can fail, which
is no mistake of the agents, so that line is replaced before anything else. Answers only run in the interpreter.
"""
import argparse,tempfile
import subprocess,sys,random,hashlib,os,re,collections
OPC=''
class E(Exception): pass
def words(t):
    c=collections.Counter(t.split()); o=[f"{n} {w}" for w,n in sorted(c.items(),key=lambda x:(-x[1],x[0].encode()))[:5]]
    return '\n'.join(o+[f"{len(c)} different"])+'\n'
def calc(t):
    env={};out=[]
    M=1<<63
    def lim(v):
        if not -M<=v<M: raise E('overflow')
        return v
    for line in t.split('\n'):
        line=line.strip()
        if not line: continue
        try:
            m=re.match(r'^([A-Za-z]+)\s*=(.*)$',line); name=None;src=line
            if m: name,src=m[1],m[2]
            toks=re.findall(r'\d+|[A-Za-z]+|\S',src);p=[0]
            def pk(): return toks[p[0]] if p[0]<len(toks) else ''
            def nx(): p[0]+=1; return toks[p[0]-1]
            def ex():
                l=te()
                while pk() in('+','-') and pk(): l=(nx(),l,te())
                return l
            def te():
                l=un()
                while pk() in('*','/') and pk(): l=(nx(),l,un())
                return l
            def un():
                if pk()=='-': nx(); return ('n',un())
                k=pk()
                if k=='(':
                    nx(); e=ex()
                    if pk()!=')': raise E('syntax')
                    nx(); return e
                if k.isdigit(): return int(nx())
                if k.isalpha(): return nx()
                raise E('syntax')
            tree=ex()
            if pk(): raise E('syntax')
            def ev(e):
                if isinstance(e,int): return lim(e)
                if isinstance(e,str):
                    if e not in env: raise E('unknown '+e)
                    return env[e]
                if e[0]=='n': return lim(-ev(e[1]))
                a=ev(e[1]);b=ev(e[2])
                if e[0]=='+': return lim(a+b)
                if e[0]=='-': return lim(a-b)
                if e[0]=='*': return lim(a*b)
                if b==0: raise E('division by zero')
                q=abs(a)//abs(b); return lim(q if (a<0)==(b<0) else -q)
            v=ev(tree)
            if name: env[name]=v; out.append(f"{name} = {v}")
            else: out.append(str(v))
        except E as e: out.append(f"error: {e}")
    return ''.join(x+'\n' for x in out)
def bank(t):
    A={};out=[]
    for i,l in enumerate(t.split('\n'),1):
        w=l.split()
        if not w: continue
        try:
            def acc(n):
                if n not in A: raise E('no account '+n)
            def enough(n,a):
                if A[n]<a: raise E('not enough money')
            if w[0]=='open' and len(w)==2:
                if w[1] in A: raise E(w[1]+' exists')
                A[w[1]]=0
            elif w[0]=='put' and len(w)==3: acc(w[1]); A[w[1]]+=int(w[2])
            elif w[0]=='take' and len(w)==3: acc(w[1]); enough(w[1],int(w[2])); A[w[1]]-=int(w[2])
            elif w[0]=='move' and len(w)==4:
                acc(w[1]);acc(w[2]);enough(w[1],int(w[3])); A[w[1]]-=int(w[3]);A[w[2]]+=int(w[3])
            else: raise E('bad command')
        except E as e: out.append(f"line {i}: {e}")
    return ''.join(x+'\n' for x in out+[f"{n} {A[n]//100}.{A[n]%100:02}" for n in sorted(A)])
def maze(t):
    g=t.split(); H,W=len(g),len(g[0]); s=[(r,c) for r in range(H) for c in range(W) if g[r][c]=='S'][0]
    d={s:0};q=[s];end=None
    for r,c in q:
        if g[r][c]=='E': end=d[r,c]
        for n in((r-1,c),(r+1,c),(r,c-1),(r,c+1)):
            if 0<=n[0]<H and 0<=n[1]<W and g[n[0]][n[1]]!='#' and n not in d: d[n]=d[r,c]+1;q.append(n)
    return (f"{end} steps" if end is not None else 'no way')+f"\n{len(d)} cells\n"
def map_(t):
    M={};o=[]
    for l in t.split('\n'):
        w=l.split()
        if not w: continue
        if w[0]=='set': o.append(f"was {M[w[1]]}" if w[1] in M else 'new'); M[w[1]]=int(w[2])
        elif w[0]=='get': o.append(str(M.get(w[1],'none')))
        elif w[0]=='del': o.append(f"gone {M.pop(w[1])}" if w[1] in M else 'none')
        else: o.append(' '.join(f"{k}={M[k]}" for k in sorted(M)) or 'empty')
    return ''.join(x+'\n' for x in o)
def sha(t): return hashlib.sha256(t.encode()).hexdigest()+'\n'
F=dict(words=words,calc=calc,bank=bank,maze=maze,map=map_,sha=sha)
S=dict(words=["b a c a b a"],calc=["x = 2 * (3 + 4)\nx - -1\nx / (7 - 7)\ny + 1\n2 +\n","9223372036854775807 + 1\n\n  a=-7/2\na*a - 1\na = a / 0\na\n((1)\n--3\n1 2\n= 4\n4 $ 2\n-9223372036854775807 - 1\n1 = 2\n"],
 bank=["open bob\nopen ann\nput ann 1205\nmove ann bob 200\ntake bob 500\ntake eve 1\nopen ann\njump\n","open a\nput a 5\nmove a a 3\nmove x y 1\nmove a y 9\nput q 1\nopen\nmove a a 6\n"],
 maze=["S.#.\n..#E\n....\n","S#E\n","SE\n"],map=["set m 1\nset c 2\nset x 3\nset m 5\ndel m\nget c\nget m\nlist\n","list\ndel a\nget a\n"],sha=["abc","","a"*55,"b"*56,"zażółć"*40])
R=random.Random(3)
def gen(t):
    if t=='words': return ''.join(R.choice(['ab','b','ba','c','é','A','zz','q'])+R.choice([' ','\n','\t','  ']) for _ in range(R.randrange(40)))
    if t=='calc':
        def e(d):
            k=R.randrange(7) if d else R.randrange(2)
            return str(R.choice([0,1,2,7,40,10**9,10**18])) if k==0 else R.choice('xyz') if k==1 else '-'+e(d-1) if k==2 else '('+e(d-1)+')' if k==3 else e(d-1)+R.choice([' + ','-','*',' / '])+e(d-1)
        return ''.join((R.choice('xyz')+' = ' if R.random()<.5 else '')+e(3)+(R.choice(['',' )','+']) if R.random()<.1 else '')+'\n' for _ in range(12))
    if t=='bank':
        n=lambda:R.choice(['ann','bob','eve','al'])
        return ''.join(R.choice([f"open {n()}",f"put {n()} {R.randrange(3000)}",f"take {n()} {R.randrange(2000)}",f"move {n()} {n()} {R.randrange(2000)}"])+'\n' for _ in range(25))
    if t=='maze':
        H,W=R.randrange(1,9),R.randrange(2,9);g=[[R.choice('..#') for _ in range(W)] for _ in range(H)]
        a,b=R.sample(range(H*W),2);g[a//W][a%W]='S';g[b//W][b%W]='E';return ''.join(''.join(r)+'\n' for r in g)
    if t=='map':
        k=lambda:R.choice('abcdefgh')
        return ''.join(R.choice([f"set {k()} {R.randrange(-9,99)}",f"set {k()} {R.randrange(99)}",f"get {k()}",f"del {k()}","list"])+'\n' for _ in range(40))
    return ''.join(R.choice('ab ż\n') for _ in range(R.randrange(150)))
T={t:S[t]+[gen(t) for _ in range(12)] for t in F}
def judge(path,t,show=False):
    src=open(path).read()
    if re.search(r'\bunsafe\b|\bextern\b',src): return 'refused'
    c=subprocess.run([OPC,'check',path],capture_output=True,text=True,timeout=60)
    if c.returncode: return 'does not compile'
    bad=0;first=''
    for i in T[t]:
        try: r=subprocess.run([OPC,'run',path],input=i,capture_output=True,text=True,timeout=60)
        except subprocess.TimeoutExpired: return 'too slow'
        if r.returncode or r.stdout!=F[t](i):
            bad+=1; first=first or f"\n   in {i!r}\n   want {F[t](i)!r}\n   got {r.stdout!r} {r.stderr[:300]}"
    return 'RIGHT' if not bad else f"wrong for {bad} of {len(T[t])}"+first
if __name__ == '__main__':
    a = argparse.ArgumentParser()
    a.add_argument('--opc', required=True)
    a.add_argument('--fix', action='store_true')
    a.add_argument('--repaired', action='store_true', help='the second answers')
    a = a.parse_args()
    OPC = os.path.abspath(a.opc)
    here = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'repaired' if a.repaired else 'replies')
    total = 0
    for who in sorted(os.listdir(here)):
        text = open(os.path.join(here, who), encoding='utf-8').read().replace('\r\n', '\n')
        found = {m[1]: p for p in re.split(r'(?m)^(?=//! \d )', text) if (m := re.match(r'//! \d (\w+)', p))}
        for task in F:
            verdict = 'missing'
            if task in found:
                with tempfile.TemporaryDirectory() as d:
                    path = os.path.join(d, task + '.op')
                    open(path, 'w').write(found[task].replace('String = io.read_all();', 'String = io.read_text() catch _ => trap("no text");'))
                    if a.fix:
                        subprocess.run([OPC, 'fix', path], capture_output=True)
                    verdict = judge(path, task)
            total += verdict == 'RIGHT'
            print(f'{who[:-4]:9} {task:6} {verdict}')
    print('right:', total)
