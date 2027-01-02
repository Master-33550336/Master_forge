"""Independent ordered and view bytes for the nested identity bank."""
from records import Region, port, tensor, length, exchange
from wire import encode
from direct import case

def graph(k):
    f=port(tensor('f32'))
    i=port(tensor('i32'))
    yes=Region([f,f])
    yes.finish(yes.row('sub',yes.params,[f]))
    no=Region([f,f])
    no.finish(no.params[1:])
    state=port(['state',tensor('f32',floor='f32')],['state',['recurrent'],2])
    vector=port(tensor('f32',length(0)),'input')
    r=Region([port(f[0],'input'),port(f[0],['parameter',k,0]),i,i,vector,state],1,True,True)
    r.scope[0][0][1]=[['literal',0],['literal',k]]
    x,w,a,b,_,s=r.params
    z,=r.row('const',[],[f],[['literal','0x00000000']])
    n,=r.row('const',[],[f],[['literal','0x0100c07f']])
    u,=r.row('call',[x,w],[f],children=[yes],instance=0)
    v,=r.row('call',[w,x],[f],children=[yes],instance=1)
    choose,=r.row('lt',[x,z],[port(tensor('bool'))])
    out,=r.row('cond',[choose,u,v],[f],children=[yes,no])
    # Two checked operations compete. Only their strict chain is observed.
    r.row('sub',[a,b],[i],strict=True)
    r.row('add',[a,b],[i],strict=True)
    # Count one child operation in addition to eight parent operations.
    for j in range(16+k%113-9):
        out,=r.row(('add','sub','mul')[(k+j)%3],[out,w if j%2 else x],[f])
    return r.finish([out,n,s],[f,f,state],[[5,2]],[['given']],[['zeros']])

def bank(limit=256):
    for seed in (11,29,47,83,101):
        for i in range(limit):
            k=seed*256+i
            g=graph(k)
            assert len(g.rows)+1==16+k%113
            case(k,'nested',g.root,g.view,encode('exchange',exchange(g)).hex())
if __name__=='__main__':
    import sys
    bank(*map(int,sys.argv[1:]))
