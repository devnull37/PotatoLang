#!/usr/bin/env python3
"""Print the operations of the cost audit, one `SETUP ;; CALL` per line:

    python3 tests/audit.py | cargo run --release --example audit
"""
import subprocess
IMP={'Q':'import collections','AR':'import array','C':'import collections','O':'import collections'}
defs={'S':"'ab c\\n'*400000",'SA':"'a'*2000000",'SU':"'é→x '*400000",'B':"b'ab c\\n'*400000",'BA':"bytearray(b'ab c\\n'*400000)",'L':'list(range(300000))','LS':'[str(i) for i in range(60000)]','LL':'[[i] for i in range(60000)]','T':'tuple(range(300000))','D':'dict.fromkeys(range(100000),1)','DS':'{str(i):i for i in range(60000)}','ST':'set(range(100000))','FS':'frozenset(range(100000))','Q':'collections.deque(range(300000))','MV':"memoryview(b'ab c\\n'*400000)",'N':'1<<8000000','M':'(1<<4000000)-1','R':'range(10**15)','AR':"array.array('i',range(300000))",'C':'collections.Counter(str(i) for i in range(60000))','O':'collections.OrderedDict((str(i),i) for i in range(60000))','NS':"'7'*4000",'F':'1.5e300'}
ty={'S':'str','SA':'str','SU':'str','B':'bytes','BA':'bytearray','L':'list','LS':'list','LL':'list','T':'tuple','D':'dict','DS':'dict','ST':'set','FS':'frozenset','Q':'collections.deque','MV':'memoryview','N':'int','M':'int','R':'range','AR':'array.array','C':'collections.Counter','O':'collections.OrderedDict'}
def setup(*rs): 
    out=[]
    for r in rs:
        if r in IMP: out.append(IMP[r])
        out.append(f'{r}={defs[r]}')
    return '; '.join(dict.fromkeys(out))
args=['','{x}','1','0','{x},{x}',"'a'","b'a'","'a','bb'","b'a',b'bb'",'1,2','10**9',"None,1","L","LS","{x}[1:]","-1","SA","B","'b','b',5","' '","None"]
import re
def emit(rs,call,extra=''): print((extra+setup(*rs)).replace('\n','\\n'),';;',call)
for r,t in ty.items():
    names=subprocess.run(['python3','-I','-c',f'import collections,array\nprint(*[n for n in dir({t}) if n not in ("__class__","__new__","__init__","__init_subclass__","__subclasshook__","__getattribute__","__setattr__","__delattr__","__getattr__","__dir__","__doc__")])'],capture_output=True,text=True).stdout.split()
    for n in names:
        for a in args:
            need=[r]+[v for v in ('L','LS','SA','B') if v==a and v!=r]
            emit(need,f'r={r}.{n}({a.format(x=r)})')
fn1=['len','sum','min','max','sorted','list','tuple','set','dict','frozenset','str','repr','ascii','bytes','bytearray','hash','any','all','enumerate','reversed','iter','bool','int','float','hex','bin','oct','abs','print','ord','format','memoryview','complex','collections.Counter','collections.deque','json.dumps','json.loads','copy.copy','copy.deepcopy','math.fsum','math.prod','math.gcd','math.lcm','math.isqrt','math.log','math.factorial','math.comb','math.perm','math.dist','math.hypot','hashlib.sha256','hashlib.md5','hashlib.sha3_256','hashlib.blake2b','base64.b64encode','base64.b64decode','base64.b32encode','base64.b16encode','base64.b85encode','base64.a85encode','binascii.hexlify','binascii.unhexlify','binascii.crc32','zlib.crc32','zlib.compress','zlib.decompress','heapq.heapify','heapq.nlargest','heapq.nsmallest','heapq.merge','re.escape','re.compile','functools.partial','random.shuffle','random.choices','random.sample','random.choice','eval','compile','exec','io.StringIO','io.BytesIO','textwrap.wrap','textwrap.dedent','string.capwords','struct.unpack','slice','type','id','callable','isinstance','divmod','pow','round','zip','map','filter','range','chr','vars','dir','getattr','statistics.mean','statistics.median','statistics.stdev','itertools.accumulate','itertools.permutations','itertools.product','bisect.bisect','bisect.insort','csv.reader','html.escape','html.unescape','urllib.parse.quote','urllib.parse.unquote','urllib.parse.urlparse','shlex.split','ast.literal_eval','decimal.Decimal','fractions.Fraction','unicodedata.normalize','difflib.unified_diff','pprint.pformat','pickle.dumps','pickle.loads','uuid.UUID','datetime.datetime.fromisoformat','operator.add','operator.concat','operator.contains','operator.countOf','operator.indexOf','fnmatch.fnmatch','fnmatch.filter','os.path.join','os.path.normpath','pathlib.Path','ipaddress.ip_address','colorsys.rgb_to_hsv','array.array','struct.pack','sys.getsizeof','sys.intern','locale.atof','string.Template','secrets.compare_digest','hmac.compare_digest','reprlib.repr','binascii.b2a_base64','binascii.a2b_base64','quopri.encodestring','json.JSONEncoder().encode','gzip.compress','gzip.decompress','bz2.compress','lzma.compress']
a1=['{r}','{r},{r}','1,{r}','{r},1','str,{r}','None,{r}',"'>',{r}",'{r},3',"'i',{r}","'NFD',{r}"]
for f in fn1:
    m=re.match(r'([a-z0-9_.]+?)\.[A-Za-z0-9_]+(\(|$)',f); imp=''
    if '.' in f: 
        m='.'.join(f.split('(')[0].split('.')[:-1]) 
        m={'json':'json','datetime.datetime':'datetime','collections':'collections'}.get(m,m)
        imp=f'import {m}; '
    for r in ['S','SA','SU','B','L','LS','LL','T','D','DS','ST','N','M','R','Q','MV','AR','BA','NS']:
        for a in a1: emit([r],f'r={f}({a.format(r=r)})',imp)
ops=['{a}+{b}','{a}*3','{a}=={b}','{a}<{b}','{a} in {b}','{a}%{b}','{a}&{b}','{a}|{b}','{a}-{b}','{a}^{b}','{a}//{b}','{a}/{b}','{a}[::2]','{a}[1:]','{a}[::-1]','~{a}','-{a}','{a}**2','{a}>>1','{a}<<1','f"{{{a}}}"','f"{{{a}!r}}"','f"{{{a}:>3000000}}"','[*{a}]','{{*{a}}}','(lambda *a: 0)(*{a})','hash(({a},))','{a}!={b}','x,*y={a}','"%s" % ({a},)','"%d" % ({a},)','"%r" % ({a},)','"{{}}".format({a})',"'ab' in {a}","b'ab' in {a}",'{a} is {b}','not {a}','[x for x in [{a}]]','{a}[0:0]={b}','del {a}[::2]','{a}[::2]={a}[1::2]','{a}+={b}','{a}*=2','{a}|={b}','{a}-={b}','{a}^={b}','{a}&={b}','[{a}]==[{b}]','[{a}]<[{b}]','{{{a}:1}}','sorted([{a},{b}])','max({a},{b})','[{a}].index({b})','[{a}].count({b})','match_({a})','print({a})','assert {a}!={b}, {a}','raise ValueError({a})','globals()[{a}]','setattr(type("Q",(),{{}}),{a},1)','float({a})','int({a},7)','str({a},"utf8")','"".join([{a}]*3)','{a}[-1]','{a}[5]','del {a}']
for o in ops:
    for r in ['S','SA','SU','B','BA','L','LS','LL','T','D','DS','ST','FS','Q','MV','N','M','R','AR','NS']:
        copy={'S':'S2=S[:-1]+"z"','SA':'SA2=SA[:-1]+"z"','SU':'SU2=SU[:-1]+"z"','B':'B2=B[:-1]+b"z"','BA':'BA2=BA[:]','L':'L2=L[:]','LS':'LS2=[*LS]','LL':'LL2=[[i] for i in range(60000)]','T':'T2=T[:-1]+(9,)','D':'D2=dict(D)','DS':'DS2=dict(DS)','ST':'ST2=set(ST)','FS':'FS2=frozenset(ST) if 0 else frozenset(list(FS))','Q':'Q2=Q.copy()','MV':'MV2=memoryview(bytes(MV))','N':'N2=N+3','M':'M2=M//3','R':'R2=range(10**15+1)','AR':'AR2=AR[:]','NS':'NS2=NS+"1"'}[r]
        print((setup(r)+'; '+copy),';;',o.format(a=r,b=r+'2'))
