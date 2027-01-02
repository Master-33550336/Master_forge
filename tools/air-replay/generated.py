"""Calculate local spelling refusals independently of the receiving reader."""
import json
from random import Random
from direct import V, case
from inputs import raw
from verify import pack
from wire import digest, fields, frame, sample, sequence, TYPES, variants

def spelling(t,v):
    if t.startswith('option('):
        return v is not None and spelling(t[7:-1],v)
    if t.startswith(('list(','set(')):
        return any(spelling(sequence(t)[0],x) for x in v)
    if t not in TYPES:return False
    case=None if TYPES[t]['kind']=='tuple' else v[0]
    args=v if case is None else v[1:]
    if any(spelling(k,x) for (_,k),x in zip(fields(t,case)[1],args,strict=True)): return True
    if t=='dim' and case not in ('literal','length'):
        return all(x[0]=='literal' for x in args if isinstance(x,list))
    if t=='constraint':
        if case in ('equal','conditioned'):
            a,b=args[:2]
            return (pack('dim',a)>pack('dim',b) or
                    case=='equal' and a==b and a[0]=='literal')
        if case=='divisible':
            a,n=args
            return a[0]=='literal' and n>0 and a[1]%n==0
        if case=='within':
            a,(lo,hi)=args
            return lo==hi or (a[0]==lo[0]=='literal' and lo[1]<=a[1] and
                             (hi is None or hi[0]=='literal' and a[1]<=hi[1]))
    if t=='interface':
        return any((c[0]=='within' or c[0]=='equal' and c[2][0]=='literal') and c[1][0]=='length' for c in v[1])
    if t=='length' and case=='open' and v[1]:
        a,b=v[1]
        return a==b and a[0]!='literal'
    if t=='setting_type' and case=='number':
        (kind,),a,b=args
        if kind.startswith(('i','u')) or kind=='bool':
            bits=1 if kind=='bool' else int(kind[1:])
            lo=-(1<<(bits-1)) if kind.startswith('i') else 0
            return (a is not None and a<=lo) or (b is not None and b>=lo+2**bits-1)
    if t in ('start','reset') and case=='literal':
        return not any(bytes.fromhex(args[0][2:]))
    if t in ('region','region_boundary'):
        i=4 if t=='region' else 2
        return any(a==b and a[0] in ('zeros','literal') for a,b in zip(v[i],v[i+1]))
    return False

def generated_cases():
    manifest=json.loads((V/'manifest.json').read_text())['generated']
    rng=Random(manifest['seed'])
    constructors=list(variants())
    stream=bytearray()
    for i in range(100000):
        if i%len(constructors)==0:rng.shuffle(constructors)
        typ,case_name=constructors[i%len(constructors)]
        v=sample(typ,case_name,rng)
        data=raw(typ,v)
        if i<manifest['count']:
            stream.extend(frame([typ.encode(),bytes.fromhex(data)]))
            if i+1==manifest['count']:assert digest(bytes(stream)).hex()==manifest['blake3']
        case('random-'+str(i),'value',typ,'NotCanonical/spelling' if spelling(typ,v) else 'accept',data)
if __name__=='__main__':generated_cases()
