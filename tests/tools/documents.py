#!/usr/bin/env python3
"""Checks that what the documents name is there: links and their anchors, files, and decisions.

    documents.py
"""
import glob
import os
import re
import sys

os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), '../..'))
bad = 0
anchors={}
def slug(h): return re.sub(r'[^\w\- ]','',h.lower()).replace(' ','-')
files=[f for f in glob.glob('*.md')+glob.glob('docs/**/*.md',recursive=True)+glob.glob('specification/**/*.md',recursive=True)+glob.glob('*/README.md') if 'node_modules' not in f]
for f in files: anchors[os.path.normpath(f)]={slug(m) for m in re.findall(r'^#+ (.*)$',open(f).read(),re.M)}
for f in files:
    t=re.sub(r'```.*?```','',open(f).read(),flags=re.S)
    for m in re.finditer(r'\]\(([^)\s]+)\)',t):
        l=m[1]
        if re.match(r'https?:|mailto:|\w+$',l): continue  # `Vec[T](n)` is no link
        p,_,a=l.partition('#'); q=os.path.normpath(os.path.join(os.path.dirname(f),p)) if p else os.path.normpath(f)
        if not os.path.exists(q): print('LINK',f,l); bad+=1
        elif a and q in anchors and a not in anchors[q]: print('ANCHOR',f,l); bad+=1
    if f=='CHANGELOG.md': continue
    for m in re.finditer(r'`((?:docs|tests|compiler|specification|stdlib|benchmarks|examples|selfhost|scripts)/[\w./\-]+)`',t):
        p=m[1].rstrip('.')
        if not os.path.exists(p) and not os.path.exists(os.path.join(os.path.dirname(f),p)): print('FILE',f,p); bad+=1
    for m in re.finditer(r'`(opoka-[a-z-]+/(?:src|tests)/[\w./]+)`',t):
        if not os.path.exists('compiler/crates/'+m[1]): print('CRATE',f,m[1]); bad+=1
tds=set(re.findall(r'^### (TD-\d{3})',open('docs/TECHNICAL_DECISIONS.md').read(),re.M))
for f in files:
    for x in set(re.findall(r'\bTD-\d{3}\b',open(f).read()))-tds: print('TD',f,x); bad+=1
print(len(files),'files',bad,'problems')
sys.exit(bad > 0)
