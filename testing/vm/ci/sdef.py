import sys, xml.etree.ElementTree as E
for s in E.parse(sys.argv[1]).iter():
    if s.tag in ('class', 'record-type', 'enumeration', 'command', 'class-extension'):
        print('##', s.tag, s.get('name') or s.get('extends'), '-', s.get('description'))
        for p in s:
            if p.tag in ('property', 'enumerator', 'parameter', 'direct-parameter'):
                t = p.get('type') or ','.join(x.get('type') + ('[]' if x.get('list') else '') for x in p.findall('type'))
                print('  ', p.get('name'), t, p.get('access') or '', '|', (p.get('description') or '')[:120])
