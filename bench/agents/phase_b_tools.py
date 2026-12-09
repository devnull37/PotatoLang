#!/usr/bin/env python3
"""Ephemeral, bounded E5 MCP tools for actual native-CLI full-agent episodes.

Every tool is confined to one candidate file. The compiler remains the guarded
edit implementation. Python receives the same check/edit/run budget. Evaluation
events are appended to scratch for the parent; no repository files are writable.
"""
import ast
import json
from pathlib import Path
import sys

from harness import load_tasks
from phase_b import call, edit_program, evaluate, feedback_json, potato, sha


def tool(name,description,properties=None,required=None):
    schema={'type':'object','properties':properties or {},'additionalProperties':False}
    if required:schema['required']=required
    return {'name':name,'description':description,'inputSchema':schema}


class Server:
    def __init__(self,config):
        self.cfg=config;self.wd=Path(config['workdir']);self.src=self.wd/('main.py' if config['lang']=='python' else 'main.ptl')
        self.binary=Path(config['binary']);self.task=load_tasks(config['task'])[0]
        self.runs=int(config.get('initial_runs',0));self.calls=int(config.get('initial_calls',0))
        self.tools=[
            tool('ptl_spec','Read the frozen language specification or a reference section.',
                 {'section':{'type':'string','enum':['core','builtins','ml','errors','tools']}}),
            tool('ptl_write','Create the initial candidate, once. Then use ptl_edit.',{'code':{'type':'string'}},['code']),
            tool('ptl_outline','Read the entire current candidate and symbol hashes.'),
            tool('ptl_show','Read a symbol in the current candidate.',{'symbol':{'type':'string'}},['symbol']),
            tool('ptl_explain','Explain a compiler diagnostic code.',{'code':{'type':'string'}},['code']),
            tool('ptl_check','Statically check the current candidate. Does not spend a run.'),
            tool('ptl_edit', 'Edit the candidate atomically. '+('Text mode: each old_text must match exactly once.'
                 if config['edit']=='text' else 'Guarded mode: real potato edit; replace_symbol requires if_hash from outline.'),
                 {'edits':{'type':'array','items':({'type':'object','properties':{
                     'old_text':{'type':'string'},'new_text':{'type':'string'}},
                     'required':['old_text','new_text'],'additionalProperties':False}
                     if config['edit']=='text' else {'type':'object','properties':{
                     'replace_symbol':{'type':'string','description':'Selector, e.g. fn shift'},
                     'with':{'type':'string','description':'Complete replacement declaration'},
                     'insert_after':{'type':'string'},'text':{'type':'string'},
                     'delete_symbol':{'type':'string'},'if_hash':{'type':'string','description':'Six hex digits from outline'},
                     'old_text':{'type':'string'},'new_text':{'type':'string'},
                     'in':{'type':'string','description':'Symbol selector for a scoped text edit'}},
                     'additionalProperties':False})}},['edits']),
            tool('ptl_fix','Apply compiler machine fixes; Python has no compiler fix service.'),
            tool('ptl_run','Test the current candidate on task cases; returns bounded failures. Maximum 5 runs.'),
            tool('ptl_test','Same task-test evaluation and same shared 5-run budget as ptl_run.'),
        ]

    def log(self,event):
        with (self.wd/'tools.jsonl').open('a') as f:f.write(json.dumps(event,ensure_ascii=False)+'\n')

    def invoke(self,name,args):
        self.calls+=1
        if name=='ptl_spec':
            markdown=self.cfg['spec']
            if args.get('section','core')!='core' and self.cfg['lang']=='ptl':
                rc,markdown,err=call([str(self.binary),'spec','--section',args['section']],self.wd)
                if rc:raise ValueError(err or markdown)
            return {'markdown':markdown,'task':self.task.spec,'runs_left':5-self.runs}
        if name=='ptl_explain':
            if self.cfg['lang']=='python':return {'text':'Python SyntaxError/runtime exceptions identify the source and cause.'}
            rc,out,err=call([str(self.binary),'explain',args['code'],'--json'],self.wd)
            return json.loads(out)
        if name=='ptl_write':
            if self.src.exists():raise ValueError('initial candidate already exists; use ptl_edit')
            self.src.write_text(args['code']);return {'ok':True}
        if not self.src.exists():raise ValueError('create the candidate using ptl_write first')
        if name=='ptl_outline':
            code=self.src.read_text()
            if self.cfg['lang']=='ptl':result=potato(self.binary,'outline',self.src)
            else:
                try:tree=ast.parse(code)
                except SyntaxError:tree=ast.Module(body=[],type_ignores=[])
                result={'items':[{'sym':'fn '+n.name,'hash':sha(ast.get_source_segment(code,n))[:6]}
                                 for n in tree.body if isinstance(n,(ast.FunctionDef,ast.AsyncFunctionDef))]}
            return {**result,'source':code}
        if name=='ptl_show':
            symbol=args['symbol']
            if '::' in symbol or '/' in symbol:raise ValueError('symbol must stay in the candidate')
            if self.cfg['lang']=='python':return {'source':self.src.read_text()}
            rc,out,err=call([str(self.binary),'show',symbol,'--file',str(self.src),'--json'],self.wd)
            return json.loads(out)
        if name=='ptl_check':
            if self.cfg['lang']=='ptl':return potato(self.binary,'check',self.src)
            rc,out,err=call(['python3','-I','-m','py_compile',str(self.src)],self.wd)
            return {'ok':rc==0,'diags':[] if rc==0 else [{'code':'PY_SYNTAX','msg':err}]}
        if name in ('ptl_run','ptl_test'):
            if self.runs>=5:raise ValueError('5-run evaluation budget exhausted')
            self.runs+=1
            code=self.src.read_text()
            ev=evaluate(self.binary,self.cfg['lang'],code,self.task,self.wd/f'run-{self.runs}',self.cfg['arm'])
            self.log({'run':self.runs,'code':code,'evaluation':ev})
            return {'ok':ev['pass'],'tests_passed':ev['tests_passed'],'tests_total':ev['tests_total'],
                    'feedback':ev['feedback'],'runs_left':5-self.runs}
        if self.runs>=5:raise ValueError('candidate is frozen after the fifth run')
        if name=='ptl_edit':
            for edit in args['edits']:
                for key in ('replace_symbol','insert_after','delete_symbol','in'):
                    if key in edit and ('::' in edit[key] or '/' in edit[key]):
                        raise ValueError('edit selectors must stay in the candidate file')
            before=self.src.read_text()
            mode='ED-text' if self.cfg['edit']=='text' else 'ED-ptl'
            # Generic text mode is identical for Python and Yukon.
            if self.cfg['lang']=='python':
                changed=before
                for e in args['edits']:
                    if changed.count(e['old_text'])!=1:raise ValueError('text must match exactly once')
                    changed=changed.replace(e['old_text'],e['new_text'],1)
                self.src.write_text(changed);return {'ok':True}
            code,result=edit_program(self.binary,before,json.dumps(args),mode,self.wd)
            self.src.write_text(code)
            return result
        if name=='ptl_fix':
            if self.cfg['lang']=='python':return {'ok':False,'reason':'Python compiler offers no machine fixes'}
            return potato(self.binary,'fix',self.src)
        raise ValueError('unknown tool: '+name)

    def serve(self):
        for line in sys.stdin:
            try:
                req=json.loads(line)
                if 'id' not in req:continue
                method=req['method'];params=req.get('params',{})
                if method=='initialize':
                    self.log({'protocol':'initialize'})
                    result={'protocolVersion':'2025-06-18','capabilities':{'tools':{}},
                        'serverInfo':{'name':'potato-e5','version':'1'},
                        'instructions':'Read ptl_spec. Create a candidate, check, edit, run. At most 5 runs; no external tools.'}
                elif method=='tools/list':
                    self.log({'protocol':'tools/list'})
                    result={'tools':self.tools}
                elif method=='tools/call':
                    name=params['name'];args=params.get('arguments',{})
                    track_source=name in ('ptl_check','ptl_edit','ptl_fix')
                    before=self.src.read_text() if track_source and self.src.exists() else None
                    try:
                        value=self.invoke(name,args);error=False
                    except (ValueError,KeyError,TypeError) as e:
                        value={'ok':False,'error':str(e)};error=True
                    event={'tool':name,'arguments':args,'result':value,'isError':error}
                    if track_source:
                        event.update(source_before=before,
                                     source_after=self.src.read_text() if self.src.exists() else None)
                    self.log(event)
                    result={'content':[{'type':'text','text':json.dumps(value,ensure_ascii=False)}],
                            'structuredContent':value,'isError':error}
                elif method=='ping':result={}
                else:result={}
                print(json.dumps({'jsonrpc':'2.0','id':req['id'],'result':result}),flush=True)
            except Exception as e:
                print(json.dumps({'jsonrpc':'2.0','id':req.get('id'),'error':{'code':-32603,'message':str(e)}}),flush=True)


if __name__=='__main__':Server(json.loads(Path(sys.argv[1]).read_text())).serve()
