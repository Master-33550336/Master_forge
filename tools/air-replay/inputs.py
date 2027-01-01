"""Generate a stream of independent test inputs. Run with the vector tools on PYTHONPATH."""
from direct import case, inspections, program_answer, rows
from wire import encode
from verify import pack
from records import exchange
from storage import chain

def raw(t, v):
    b=pack(t,v)
    assert b==encode(t,v)
    return b.hex()

def basic():
    from generated import spelling
    for kind in ('constructors','generated','boundary','meanings','roles','floors','elements','widths','structure','opaque'):
        for i,r in enumerate(rows(kind)):
            name=kind+'-'+str(r.get('id',i))
            t=r.get('type',{'roles':'parameter','opaque':'meaning'}.get(kind))
            if t in ('n','whole'): continue
            if 'value' in r: assert raw(t,r['value'])==r['hex']
            if kind=='structure':
                if 'original' in r:
                    assert r['original']!=r['hex']
                    case(name,'swap',t,'different bytes',r['hex'],r['original'])
                else: case(name,'value',t,r['answer'],r['hex'])
            else:
                refused = kind == 'generated' and spelling(t, r['value'])
                case(name,'value',t,'NotCanonical/spelling' if refused else 'accept',r['hex'])
            if kind == 'floors':
                case(name,'floor',r['asked'],r['held'],r['hex'],r['floor'])
            if 'digest' in r: case(name,'hash',t,r['digest'],r['hex'])
            if kind=='meanings': case(name,'registered',r['id'],'accept',r['hex'])
            if kind=='widths': case(name+'-long','value',t,r['answer'],r['longer'])
    for r in rows('counts'):
        if 'prefix' in r and 'answer' in r:
            # Only the count is supplied here. A nonempty in-range list must ask for more bytes.
            want=r['answer'] if r['answer']!='within count limit' else ('Malformed/short' if r['count'] else 'accept')
            case('counts-'+r['id'],'value',r['type'],want,r['prefix'])
    for r in rows('depth'):
        case('depth-'+r['type']+'-'+str(r['depth']),'program' if 'exchange' in r else 'value',r['type'],r['expected'],r.get('hex',r.get('exchange')))
    inspect = inspections()
    for r in rows('refusals'):
        if r.get('schema')=='air' and 'hex' in r:
            if 'inspect' in r or r['id'] in inspect:
                case(r['id']+'-inspection','inspect','exchange','accept',r['hex'])
            case(r['id'],'program' if r['type']=='exchange' else 'value',r['type'],r['name']+'/'+r['reason'],r['hex'])
    graphs={}
    for r in rows('graphs'):
        name=r['id']
        b=r['exchange'] if 'exchange' in r else raw('exchange',exchange(chain(*r['recipe'][1:])))
        graphs[name]=b
        case(name,'graph',r['root'],r['view'],b)
        if r['use']=='program':
            want = program_answer(r)
            case(name,'program','exchange',want,b)
    for r in rows('bodies'):
        case(r['id'],'inspect','exchange','accept',r['exchange'])
    for r in rows('pairs'):
        assert (r['digests'][0]==r['digests'][1])==(r['answer']=='must be equal')
        if 'inputs' in r:
            t=r['domain']
            for v,h in zip(r['inputs'],r['digests'],strict=True):
                case('pair-'+r['id'],'hash' if r['mode']=='identity' else 'plain',t,h,raw(t,v))
        else:
            for k,h in zip(r.get('graphs') or [r['graph']]*2,r['digests'],strict=True):
                case('pair-'+r['id'],'root','exchange',h,graphs[k])

if __name__=='__main__': basic()
