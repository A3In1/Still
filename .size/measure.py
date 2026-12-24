#!/usr/bin/env python3
"""Sizes inside a cargo target folder. Hard links count once. usage: measure.py target/<profile> [top]"""
import collections, os, re, sys
root = sys.argv[1]; top = int(sys.argv[2]) if len(sys.argv) > 2 else 45
seen, cat, crate, files = set(), collections.Counter(), collections.Counter(), []
for d, dirs, names in os.walk(root):
    for n in names:
        p = os.path.join(d, n); s = os.lstat(p)
        if (s.st_dev, s.st_ino) in seen or not os.path.isfile(p) or os.path.islink(p): continue
        seen.add((s.st_dev, s.st_ino))
        rel = os.path.relpath(p, root); parts = rel.split(os.sep); size = s.st_size
        files.append((size, rel)); cat[parts[0] if len(parts) > 1 else '(top)'] += size
        key = None
        if parts[0] in ('deps', 'build', 'incremental', '.fingerprint') and len(parts) > 1:
            m = re.match(r'(?:lib)?(.+?)-[0-9a-z]{12,}', parts[1]); key = (m[1] if m else parts[1]).replace('-', '_')
            if parts[0] == 'incremental': key = 'incremental:' + key
        else: key = '[' + parts[0] + ']'
        crate[key] += size
mb = lambda b: f'{b/1e6:9.1f}'
print('TOTAL MB', mb(sum(cat.values())), 'files', len(files))
print('\n-- by folder');  [print(mb(v), k) for k, v in cat.most_common(12)]
print('\n-- by crate');   [print(mb(v), k) for k, v in crate.most_common(top)]
print('\n-- biggest files'); [print(mb(s), f) for s, f in sorted(files, reverse=True)[:40]]
