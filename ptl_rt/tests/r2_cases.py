#!/usr/bin/env python3
"""Independent CPython 3.13 oracle, at least 20 varied cases per R2 Python name.
Random API tests use CPython Random methods over Philox entropy: Yukon intentionally
uses Philox rather than CPython's MT19937. No implementation calls the Rust library.
"""
import builtins, copy, io, json, math, pathlib, random, sys, time, tomllib, contextlib
assert sys.version_info >= (3, 13), 'R2 acceptance requires CPython 3.13+'
FUNCS={'identity': lambda x:x, 'negative':lambda x:-x, 'even':lambda x:x%2==0, 'add':lambda a,b:a+b, **{n:getattr(builtins,n) for n in ('int','float','bool','str','list','dict','set','tuple','len','abs')}}
def pack(x):
    if callable(x): return {'$func':next(n for n,f in FUNCS.items() if f is x)}
    if isinstance(x,tuple): return {'$tuple':[pack(v) for v in x]}
    if isinstance(x,set): return {'$set':[pack(v) for v in x]}
    if isinstance(x,range): return {'$range':[x.start,x.stop,x.step]}
    if isinstance(x,list): return [pack(v) for v in x]
    if isinstance(x,dict): return {k:pack(v) for k,v in x.items()}
    return x
def unpack(x):
    if isinstance(x,list): return [unpack(v) for v in x]
    if isinstance(x,dict):
        if '$func' in x: return FUNCS[x['$func']]
        if '$set' in x: return set(unpack(x['$set']))
        if '$tuple' in x: return tuple(unpack(x['$tuple']))
        if '$range' in x: return range(*x['$range'])
        return {k:unpack(v) for k,v in x.items()}
    return x
class Philox(random.Random):
    def seed(self,a=0,version=2): self.n=a&((1<<64)-1); self.pos=0; self.gauss_next=None
    def word(self):
        b=self.pos//4; c=[(b>>(32*i))&0xffffffff for i in range(4)]; k=[self.n&0xffffffff,self.n>>32]
        for _ in range(10):
            a=0xD2511F53*c[0]; b=0xCD9E8D57*c[2]
            c=[(b>>32)^c[1]^k[0],b&0xffffffff,(a>>32)^c[3]^k[1],a&0xffffffff]
            k=[(k[0]+0x9E3779B9)&0xffffffff,(k[1]+0xBB67AE85)&0xffffffff]
        result=c[self.pos%4]; self.pos+=1; return result
    def random(self): return ((self.word()>>5)*67108864+(self.word()>>6))/9007199254740992
    def _randbelow(self,n):
        limit=(1<<64)//n*n
        while True:
            x=self.word()<<32|self.word()
            if x<limit: return x%n

def case(name,args=(),kwargs=None,target=None,receiver='',input='',seed=0,fault=None):
    kwargs=kwargs or {}; before_args=pack(tuple(args)); args=unpack(before_args); original=unpack(pack(target)); target=unpack(pack(original)); output=io.StringIO()
    try:
        with contextlib.redirect_stdout(output):
            if receiver: result=getattr(target,name)(*args,**kwargs)
            elif name=='input':
                old=sys.stdin; sys.stdin=io.StringIO(input)
                try: result=builtins.input(*args,**kwargs)
                finally: sys.stdin=old
            elif name.startswith('random.'):
                r=Philox(seed); n=name.split('.')[1]; result=getattr(r,n)(target if n=='shuffle' else args[0],*args[1:],**kwargs) if n=='shuffle' else getattr(r,n)(*args,**kwargs)
            elif name.startswith('time.'):
                if name.endswith('sleep'):
                    if args[0]<0: raise ValueError('negative sleep')
                    result=None
                else: result=0.0
            elif '.' in name:
                module,n=name.split('.'); result=getattr({'math':math,'json':json}[module],n)(*args,**kwargs)
            elif name=='exit': raise SystemExit(args[0] if args else 0)
            else: result=getattr(builtins,name)(*args,**kwargs)
            if name in ('enumerate','zip','reversed','map','filter') or receiver=='dict' and name in ('keys','values','items'): result=list(result)
        expected=repr(result)+'|'+repr(target)+'|'+output.getvalue(); actual_fault=''
    except SystemExit as e: expected='exit:'+str(e.code); actual_fault=''
    except Exception as e:
        if fault: actual_fault=fault
        elif isinstance(e,EOFError): actual_fault='R210'
        elif isinstance(e,json.JSONDecodeError): actual_fault='R219'
        elif isinstance(e,KeyError): actual_fault='R214'
        elif isinstance(e,IndexError): actual_fault='R212' if not target and name in ('pop','random.choice') else 'R205'
        elif isinstance(e,ZeroDivisionError): actual_fault='R201'
        elif isinstance(e,OverflowError): actual_fault='R202'
        elif isinstance(e,TypeError): actual_fault='R206'
        elif isinstance(e,ValueError) and name in ('pow','range'): actual_fault='R213'
        elif isinstance(e,ValueError) and name in ('min','max'): actual_fault='R212'
        elif isinstance(e,ValueError): actual_fault='R211' if name in ('index','remove') else 'R217' if name in ('int','float') else 'R213' if name.startswith('math.') else 'R202' if name.startswith('random.') or name=='time.sleep' else 'R206'
        else: raise
        expected=''
    row=dict(name=name,receiver=receiver,args=before_args['$tuple'],kwargs=pack(kwargs),target=pack(original),input=input,seed=seed,expected=expected,fault=actual_fault)
    print(json.dumps(row,ensure_ascii=True))

# 20 seeds/lengths per entry, plus a separate edge-case block below.
for i in range(20):
    xs=list(range(i%7)); rev=list(reversed(xs)); words=['abc','Été','σςΣ','Straße','İstanbul','\t x \n','',"they're",'ǳABC','123²','\u001c','a\u0301b'][i%12]
    v=[i-10, (i-10)/2, words, xs, {'a':i}, True, False, None, (i,words)][i%9]
    case('print',(v,words,i),{'sep':[' ','|',''][i%3],'end':['\n','!',''][i%3]})
    case('input',('prompt '+str(i)+':',),input='  '+words+'  \n')
    case('len',(words if i%2 else xs,))
    case('range',[(i,),(-i,i),(-i,i,2),(i,-i,-2)][i%4])
    case('enumerate',(xs,),{'start':i-10})
    case('zip',(xs,words),{'strict':i%3==0})
    case('sorted',(rev,),{'key':FUNCS['negative'] if i%2 else None,'reverse':i%3==0})
    case('reversed',(words if i%2 else tuple(xs),))
    case('sum',([1e16,1.0,-1e16] if i%4==0 else [n/4 for n in xs],),{'start':i/2})
    for n in ('min','max'): case(n,(xs,),{'key':FUNCS['negative'] if i%2 else None,'default':i+100})
    case('abs',((i-10)/2 if i%2 else i-10,))
    case('round',[(i/2-5,), (i/2-5,i%5-2)][i%2])
    case('divmod',(i-10,(i%5+1)*(-1 if i%2 else 1)))
    case('pow',(i%7-3,i%5-1))
    case('int',[(str(i-10),),(str(i)+'_0',),(float(i)+.9,),('ff',16)][i%4])
    case('float',[(str(i)+'.25',),(i-10,),('1_000.5',),('inf',)][i%4])
    case('str',(v,)); case('bool',(v,)); case('repr',(v,))
    case('list',(words if i%2 else tuple(xs),))
    case('dict',([(str(n),n) for n in xs],))
    case('set',(xs+xs,)); case('tuple',(words if i%2 else xs,))
    case('ord',(['a','é','🥔','Σ','\n'][i%5],)); case('chr',([0,127,128,0x1f954,0x3a3][i%5],))
    case('any',([n%2==0 for n in xs],)); case('all',([n%2==0 for n in xs],))
    case('map',(FUNCS['add'],xs,rev)); case('filter',(FUNCS['even'],list(range(i%10))))
    case('isinstance',(v,[int,float,str,list,dict,bool,tuple][i%7]))
    case('exit',(i,))
    for n in ('sqrt','exp','log','log2','log10','sin','cos','tan','floor','ceil'): case('math.'+n,(i/4+.25,))
    case('math.atan2',(i-10,i%5-2)); case('math.gcd',(i-10,i%7-3,i*2))
    case('math.hypot',(i, i%5, i%3)); case('math.isclose',(i/3,i/3+1e-10),{'rel_tol':1e-9,'abs_tol':i*1e-11})
    case('random.seed',(i,)); case('random.random',seed=i)
    case('random.randint',(-i,i),seed=i); case('random.uniform',(-i/2,i/2),seed=i)
    case('random.gauss',(i/3,i/7),seed=i)
    case('random.choice',(xs,),seed=i)
    case('random.shuffle',target=xs,seed=i)
    case('random.sample',(list(range(i*5)),i%10),seed=i)
    case('json.loads',(json.dumps(v,ensure_ascii=i%2==0),))
    case('json.dumps',(v,),{'ensure_ascii':i%2==0,'indent':None if i%3 else i%4,'sort_keys':i%2==0})
    case('time.time'); case('time.perf_counter'); case('time.sleep',(i/1000,))
    for n in ('upper','lower','isdigit','isalpha','isalnum','isspace','isupper','islower','title','capitalize'): case(n,target=words,receiver='str')
    for n in ('strip','lstrip','rstrip'): case(n,() if i%2 else ('a É',),target=words,receiver='str')
    case('split',() if i%2 else ('a',i%4-1),target=words,receiver='str')
    case('splitlines',(i%2==0,),target=words+'\r\nx\v\u2028z\n',receiver='str')
    case('join',([words,'x',str(i)],),target='-'* (i%3),receiver='str')
    case('replace',('a','ß',i%4-1),target=words,receiver='str')
    for n in ('startswith','endswith','find','rfind','index','count'): case(n,('a' if i%2 else '',i-10, i%8),target=words,receiver='str')
    case('zfill',(i-3,),target=str(i-10),receiver='str')
    for n in ('center','ljust','rjust'): case(n,(i-3,'é' if i%2 else '*'),target=words,receiver='str')
    case('partition',('a',),target=words,receiver='str')
    for n in ('append','extend','insert','pop','remove','index','count','sort','reverse','clear','copy'):
        aa={'append':(i,),'extend':(rev,),'insert':(i-10,i),'pop':((-1 if i%2 else i),),'remove':(i%4,),'index':(i%4,-i,i),'count':(i%4,)}.get(n,())
        kk={'key':FUNCS['negative'],'reverse':i%2==0} if n=='sort' else {}
        case(n,aa,kk,target=xs,receiver='list')
    for n in ('index','count'): case(n,(i%4,),target=tuple(xs),receiver='tuple')
    dd={str(n):n for n in xs}
    for n in ('get','keys','values','items','pop','setdefault','update','clear','copy'):
        aa={'get':(str(i%4),i),'pop':(str(i%4),i),'setdefault':(str(i%4),i),'update':({'x':i,'0':42},)}.get(n,())
        case(n,aa,target=dd.copy(),receiver='dict')
    for n in ('add','remove','discard','union','intersection','difference'):
        aa=(i%4,) if n in ('add','remove','discard') else (set(rev),[i,i+1])
        case(n,aa,target=set(xs),receiver='set')

# Traps and optional forms; intentionally include i64 boundaries and finite rules.
for name,args,kwargs in [
    ('int',(),{}),('float',(),{}),('str',(),{}),('bool',(),{}),('list',(),{}),('dict',(),{}),('set',(),{}),('tuple',(),{}),
    ('int',('１２٣',),{}),('int',('0xff',0),{}),('int',('0x_ff',16),{}),('int',('01',0),{}),('int',('1__0',),{}),('int',('9223372036854775807',),{}),
    ('float',('１２.٥',),{}),('int',('x',),{}),('float',('x',),{}),('round',(2.5,),{}),('round',(3.5,),{}),('round',(-2.5,),{}),('round',(2.675,2),{}),
    ('min',([],),{}),('max',([],),{}),('sum',([1e16,1,-1e16],),{}),('sum',([.1]*10,),{}),
    ('pow',(3,-1,11),{}),('pow',(-3,5,-11),{}),('dict',(),{'a':1,'b':2}),('zip',([],),{}),('zip',(),{}),('map',(abs,[-1,2,-3]),{}),('filter',(None,[0,1,False,'','x']),{}),
    ('isinstance',(True,(int,float)),{}),('print',(1,2,3),{'sep':'|'}),
    ('math.gcd',(),{}),('math.hypot',(),{}),('math.sqrt',(-1,),{}),('math.log',(8,2),{}),('math.log',(0,),{}),('math.log',(2,1),{}),
    ('json.loads',('{broken}',),{}),('json.loads',('"\\ud83e\\udd54"',),{}),('json.dumps',('\x7f🥔',),{}),('json.dumps',({'b':1,'a':[2,3]},),{'separators':(',',':'),'indent':'\t','sort_keys':True}),
]: case(name,args,kwargs)
for s in ['ΟΣ','AΣ','AΣ\u0301','AΣ\u0301A','ΟΣΑ','ǳABC','\x1c\x1d\x1e\x1f','²','Ⅷ','ǅ','\u0345','\u2007','a\r\nb\r\nc','a\x85b','']:
    for n in ('lower','upper','title','capitalize','isspace','isalpha','isalnum','isdigit','isupper','islower','split','splitlines'): case(n,target=s,receiver='str')
    for n in ('find','rfind','count','startswith','endswith'):
        case(n,('',len(s)+1),target=s,receiver='str')
case('input',input='  spaces stay  \n')
case('input',input='')
case('replace',('','x',2),target='ab',receiver='str')
case('split',(None,0),target='  a b  ',receiver='str')
case('startswith',(('x','a'),),target='abc',receiver='str')
case('update',(),{'x':2,'other':3},target={'a':1},receiver='dict')

for start in [True,False,None,[],(),{'a':1},1]:
    case('sum',([],),{'start':start})
case('sum',([.1]*10,),{'start':True})
case('sum',([[1],[2],[3]],),{'start':[]})
case('sum',([(1,),(2,)],),{'start':()})
for line in ['x\r\n','x\r','x\n','x','']:
    case('input',(123,),input=line)
case('print',(1,2),{'sep':None,'end':None})
# Context-sensitive Unicode and numeric edge probes independent of the table generator.
r=random.Random(20261009)
alphabet='ΟΣΑσςΣǅǳİßﬃaZz 123\u0301\u0345\u2007\x1c\u02b0\u200d\u2019'
for _ in range(100):
    s=''.join(r.choice(alphabet) for _ in range(r.randrange(20)))
    for n in ('lower','upper','title','capitalize','isupper','islower'): case(n,target=s,receiver='str')
    start=r.randrange(-40,40); stop=r.randrange(-40,40); sub=r.choice(['','Σ','a',' '])
    for n in ('find','rfind','count','startswith','endswith'): case(n,(sub,start,stop),target=s,receiver='str')
    case('split',(None,r.randrange(-2,5)),target=s,receiver='str')
for _ in range(100):
    xs=[math.ldexp(r.uniform(-1,1),r.randrange(-1070,1000)) for _ in range(r.randrange(1,8))]
    case('math.hypot',xs)
    case('sum',([r.choice([r.randrange(-100,100),r.uniform(-100,100)]) for _ in range(r.randrange(20))],))
    base=r.randrange(-100,100); exponent=r.randrange(-10,15); modulus=r.choice([n for n in range(-100,100) if n])
    case('pow',(base,exponent,modulus))
for i in range(20):
    case('enumerate',kwargs={'iterable':list(range(i%5)),'start':i-10})
    case('round',kwargs={'number':i/2-5,'ndigits':i%3-1})
    case('math.isclose',kwargs={'a':i/2,'b':i/2+.001,'abs_tol':.0001*i})
    case('random.seed',kwargs={'a':i,'version':2})
    case('random.choice',kwargs={'seq':list(range(i%7))},seed=i)
    case('random.sample',kwargs={'population':['a','b','c'],'k':i%6,'counts':[1,2,3]},seed=i)
for xs in [[5e-324,5e-324], [5e-324,1e-323], [1e-308,1e-308], [1e308,1e308], [0.,-0.], []]: case('math.hypot',xs)
case('range',(0,1,0))
case('pow',(3,2,0))
case('min',kwargs={'key':len})
case('max',kwargs={'default':0})

case('json.dumps',([1,2],),{'separators':None})

for _ in range(30):
    a=set(r.randrange(-1000,1000) for _ in range(50)); b=set(r.randrange(-1000,1000) for _ in range(50)); c=set(r.randrange(-1000,1000) for _ in range(50))
    case('set',(a,))
    for n in ('union','intersection','difference'):
        for right in [(),(b,),(b,c),(list(b),),(list(b),list(c))]: case(n,right,target=a,receiver='set')
