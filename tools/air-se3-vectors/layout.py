"""Stored weight layout records and their ordered load errors."""
from itertools import pairwise
from records import DTYPES
from storage import t, many
from wire import digest, n
from refusals import rejected
from rules import R


def whole(i):
    return n(int(i<0)) + t(abs(i).to_bytes((abs(i).bit_length()+7)//8,'little'))


def layout(dtype, bounds, shape, kind, options, row, twos, stored, logical):
    limits = n(0) if bounds is None else n(1) + b''.join(map(whole,bounds))
    return (t(b'mf-packed-layout/1') + t(b'w') + n(DTYPES.index(dtype)) + limits
            + many(map(n,shape)) + n(kind) + b''.join(map(n,options)) + n(row) + n(twos)
            + digest(stored) + digest(logical))


def layouts(files):
    samples = [
        ('int4','i8',[-8,7],[5],1,[16,2,11,0],0,1,'783f00','f807ff0300'),
        ('ternary','u8',[0,2],[6],1,[3,5,11,0],0,0,'9c00','000102020100'),
        ('indices','u32',[0,1023],[3],2,[10],0,0,'ff030020','ff0300000000000000020000'),
        ('one-bit','u8',[0,1],[2,3],2,[1],1,0,'0502','010001000100'),
        ('high-first','u8',[0,15],[2,1],1,[16,2,11,1],1,0,'1020','0102'),
        ('scalar','f32',None,[],0,[1],0,0,'00000080','00000080'),
        ('plain','u8',[0,255],[2],0,[11],0,0,'00ff','00ff'),
        ('signed-bits','i8',[-4,3],[2],2,[3],0,1,'1c','fc03')]
    for name,dtype,bounds,shape,kind,options,row,twos,stored,logical in samples:
        data = layout(dtype,bounds,shape,kind,options,row,twos,
                      bytes.fromhex(stored),bytes.fromhex(logical))
        files['layouts'].append(dict(id=name,type=dtype,bounds=bounds,shape=shape,
            kind=kind,options=options,row=row,twos=twos,stored=stored,logical=logical,
            hex=data.hex(),blake3=digest(data).hex()))
    expected = ['537236d9bacabab454b91d140a888f71409fc827eaf2764c6798deab9d88c424',
                'ddabc0002bdbc5c2680b2bf51588f361eecf34549a9ab0845c322337dd860c94',
                '81aa63a3c78bf86c3528c711885a8a8940517a01a005fa453644c238eb9744f3']
    assert [r['blake3'] for r in files['layouts'][:3]] == expected
    # Storage §19. Digest appears twice, at two different checks.
    checks = dict(record=R.layout_record,size=R.layout_size,stored=R.layout_digest,
                  word=R.layout_word,filling=R.layout_filling,range=R.layout_range,
                  logical=R.layout_digest)
    order = list(checks)
    for errors in [[k] for k in order]+list(pairwise(order)):
        # Three trits in two bytes. Each check can fail independently:
        # a bad first word, a high spare trit, or an out-of-range last trit.
        first_word = 9 if 'word' in errors else 0
        last_word = 2 + 3*int('filling' in errors)
        stored = bytes([first_word,last_word]) + bytes(int('size' in errors))
        v = layout('u8',[0,1 if 'range' in errors else 2],[3],1,
                   [1 if 'record' in errors else 3,2,11,0],0,0,
                   b'' if 'stored' in errors else stored,
                   bytes([0,0,0 if 'logical' in errors else 2]))
        also = checks[errors[1]] if len(errors)>1 else None
        rejected(files,'layout-'+'-'.join(errors),checks[errors[0]],
                 also=also,**({'controls':['layout-'+k for k in errors]} if also else {}),
                 hex=v.hex(),stored=stored.hex(),stage='packed_layout',defects=list(errors))
