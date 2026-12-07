import json,hashlib,sys
dat=bytes(b^0xFF for b in open(sys.argv[1],"rb").read()); raw_file=open(sys.argv[1],"rb").read()
d=json.load(open(sys.argv[2]))
rec=[r for r in (d if isinstance(d,list) else d.get('recipes',d.get('releases',list(d.values())[0] if isinstance(d,dict) else [])) ) if isinstance(r,dict) and r.get('firmware_id')=='x10-201']
if not rec:
    def walk(o):
        if isinstance(o,dict):
            if o.get('firmware_id')=='x10-201': return o
            for v in o.values():
                r=walk(v)
                if r: return r
        elif isinstance(o,list):
            for v in o:
                r=walk(v)
                if r: return r
    rec=[walk(d)]
r=rec[0]
print('whole',hashlib.sha256(raw_file).hexdigest()==r["source_sha256"],len(dat)==r['source_size'])
for reg in r['plan']['regions']:
    s=reg['source']; raw=dat[s['dat_offset']:s['dat_offset']+s['size']]
    if s['compression']=='raw': print(reg['name'],'raw sha match:',hashlib.sha256(raw).hexdigest()==s['sha256'])
    else: print(reg['name'],s['compression'],'compressed bytes head',raw[:16].hex(),'(decoded hash needs decompressor)')
for e in r['plan']['edits'][:14]:
    # loader region at address 0 -> dat 0x825c
    a=e['address']; w=int.from_bytes(dat[0x825c+a:0x825c+a+4],'little'); print(hex(a),'old match' , w==e['old'], hex(w), e['what'])
