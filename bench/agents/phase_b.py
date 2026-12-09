#!/usr/bin/env python3
"""E5 Phase B: frozen binary, actual ablations, <=2 workers, resumable attempt logs.

Run with the scratch/tokenizer setup in docs/research/bench-yukon.md. No builds.
One-shot is the first attempt of the check-loop episode (zero actual tool calls);
three total evaluations include at most two repairs. ED uses the installed
native CLIs and a confined MCP server with a five-run limit. Unsupported front-end
conditions are never simulated.
"""
from __future__ import annotations

import argparse
from collections import deque
from concurrent.futures import ThreadPoolExecutor, as_completed
import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import signal
import subprocess
import sys
import tempfile
import time

from adapters import Completion, parse_cli_output
from harness import HERE, load_tasks, outputs_match
from runner import base_prompt, extract_code, repair_prompt

SCRATCH = Path(os.environ.get('PTL_PB_SCRATCH', '/root/.cache/ptl-targets/e5'))
MODELS = {
    'gpt-6.1-sol': ['codex', 'exec', '--json', '--ephemeral', '--skip-git-repo-check',
                   '--model', 'gpt-6.1-sol', '-s', 'read-only', '-c',
                   'model_reasoning_effort="high"', '-'],
    'sonnet-5.5': ['claude', '-p', '--output-format', 'json', '--tools', '',
                   '--strict-mcp-config', '--setting-sources', '',
                   '--disable-slash-commands', '--model', 'claude-sonnet-5-5'],
    **{m: ['opencode', 'run', '--format', 'json', '-m', 'opencode-go/' + m]
       for m in ('deepseek-v4-pro', 'kimi-k3', 'glm-5.3')},
    **{m: ['opencode', 'run', '--format', 'json', '-m', 'opencode/' + m]
       for m in ('mimo-v2.6-flash-free', 'nemotron-3.5-lightning-free')},
}
ARMS = ['S1', 'P', 'S4', 'S5-0.8k', 'S5-1.5k', 'S5-2.5k',
        'F0', 'F1', 'F2', 'DG-concise', 'DG-detailed', 'ED-text', 'ED-ptl', 'P-full', 'L-checked']


def sha(s):
    return hashlib.sha256(s.encode() if isinstance(s, str) else s).hexdigest()


def tags(diagnostics, code):
    forms,names=set(),set()
    lines=code.splitlines()
    for d in diagnostics:
        name=str(d.get('code',''))
        if name.startswith(('W51','W52')):
            m=re.search(r':(\d+):(\d+)-(?:([0-9]+):)?([0-9]+)$',d.get('at',''))
            if m:
                l,c,l2,c2=m.groups();l,c,c2=int(l),int(c),int(c2)
                if l<=len(lines):forms.add(lines[l-1][c-1:c2-1] or lines[l-1].strip())
            else:forms.add(d.get('src') or d.get('msg') or name)
        if name in ('E105','E109','E123'):
            quoted=re.findall(r"[`'‘\"]([^`'’\"]+)[`'’\"]",d.get('msg',''))
            if quoted:names.add(quoted[0])
    return sorted(forms),sorted(names)


def kill_family(pid):
    """Stop this subprocess and its private-server descendants, including new sessions."""
    parents={}
    for path in Path('/proc').iterdir():
        if not path.name.isdigit():continue
        try:parents[int(path.name)]=int((path/'stat').read_text().split(') ')[1].split()[1])
        except (OSError,ValueError):pass
    owned={pid}
    while True:
        more={child for child,parent in parents.items() if parent in owned}-owned
        if not more:break
        owned.update(more)
    for child in sorted(owned,reverse=True):
        try:os.kill(child,signal.SIGKILL)
        except ProcessLookupError:pass


def call(argv, cwd, stdin=None, timeout=30, env=None, reject_tools=False):
    p = subprocess.Popen(argv, cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, start_new_session=True,env=env)
    if reject_tools:
        payload=stdin.encode() if isinstance(stdin,str) else stdin
        if payload:p.stdin.write(payload);p.stdin.flush()
        p.stdin.close();p.stdin=None
        output={p.stdout:bytearray(),p.stderr:bytearray()};line_buffer=b''
        deadline=time.monotonic()+timeout;stopped=None
        with selectors.DefaultSelector() as selector:
            for pipe in output:selector.register(pipe,selectors.EVENT_READ)
            while selector.get_map():
                if time.monotonic()>=deadline:
                    stopped='TIMEOUT';kill_family(p.pid);break
                for key,_ in selector.select(min(1,max(0,deadline-time.monotonic()))):
                    chunk=os.read(key.fileobj.fileno(),65536)
                    if not chunk:selector.unregister(key.fileobj);continue
                    output[key.fileobj].extend(chunk)
                    if key.fileobj is p.stdout:
                        line_buffer+=chunk
                        while b'\n' in line_buffer:
                            line,line_buffer=line_buffer.split(b'\n',1)
                            try:event=json.loads(line)
                            except ValueError:continue
                            item=event.get('item',{})
                            forbidden=(event.get('type')=='tool_use' and event.get('part',{}).get('tool')!='finish') or item.get('type') in ('command_execution','file_change','mcp_tool_call','web_search','collab_agent_tool_call')
                            if forbidden:
                                stopped='ONE_SHOT_TOOL_REQUEST';kill_family(p.pid);break
                    if stopped:break
                if stopped:break
        rest_out,rest_err=p.communicate()
        output[p.stdout].extend(rest_out);output[p.stderr].extend(rest_err)
        err=output[p.stderr].decode(errors='replace')+ ('\n'+stopped if stopped else '')
        # An intentional protocol stop is a scored model failure, not infrastructure.
        rc=0 if stopped=='ONE_SHOT_TOOL_REQUEST' else 124 if stopped else p.returncode
        return rc,output[p.stdout].decode(errors='replace'),err
    try:
        out, err = p.communicate(stdin.encode() if isinstance(stdin, str) else stdin, timeout=timeout)
    except subprocess.TimeoutExpired:
        kill_family(p.pid)
        out, err = p.communicate()
        return 124, out.decode(errors='replace'), err.decode(errors='replace') + '\nTIMEOUT'
    return p.returncode, out.decode(errors='replace'), err.decode(errors='replace')


def potato(binary, sub, src, fmt='concise', stdin=None, timeout=30):
    argv = [str(binary), sub, str(src), '--json']
    if sub in ('check', 'test', 'run'):
        argv += ['--format', fmt]
    rc, out, err = call(argv, src.parent, stdin, timeout=timeout)
    try:
        events = [json.loads(s) for s in out.splitlines() if s.strip()]
    except ValueError:
        return {'ok': False, 'protocol_error': True, 'exit': rc, 'stdout': out, 'stderr': err}
    if not events:
        return {'ok': False, 'protocol_error': True, 'exit': rc, 'stderr': err}
    result = events[-1]
    if sub == 'test':
        result = {**result, 'events': events,
                  'diags': [e['failure'] for e in events if e.get('failure')]}
    if result.get('error'):
        result['diags'] = [result['error']]
    return result


def display(js, arm):
    """Filter only the displayed copy: log full compiler diagnostics unchanged."""
    d = json.loads(json.dumps(js))
    def walk(x):
        if isinstance(x, dict):
            if arm in ('F0', 'F1'):
                x.pop('fix', None); x.pop('fixes', None)
            if arm == 'F0': x.pop('hint', None)
            for v in x.values(): walk(v)
        elif isinstance(x, list):
            for v in x: walk(v)
    walk(d)
    return d


def feedback_json(js, arm):
    def bound(x):
        if isinstance(x, str): return x if len(x) <= 600 else x[:600] + f'... ({len(x)-600} characters omitted)'
        if isinstance(x, list): return [bound(v) for v in x[:20]]
        if isinstance(x, dict): return {k: bound(v) for k,v in x.items()}
        return x
    return json.dumps(bound(display(js, arm)), ensure_ascii=False)


def evaluation_feedback(result,arm):
    if result.get('failure') in ('tool_protocol','model_error'):
        return feedback_json({'failure':result['failure'],'details':result.get('feedback','')},arm)
    if not result['compile_ok']:return feedback_json(result['check'],arm)
    def clipped(test):
        d=dict(test)
        for key in ('input','expected','stdout','stderr'):
            s=d.get(key,'')
            if len(s)>600:d[key]=s[:600]+f'\n... ({len(s)-600} characters omitted)'
        return d
    shown={'tests_passed':result['tests_passed'],'tests_total':result['tests_total'],
           'failures':[clipped(t) for t in result['tests'] if not t['ok']][:2]}
    if result.get('embedded_tests') and not result['embedded_tests'].get('ok'):
        shown['embedded_tests']=result['embedded_tests']
    return feedback_json(shown,arm)


def evaluate(binary, lang, code, task, wd, arm):
    wd.mkdir(parents=True, exist_ok=True)
    src = wd / ('main.py' if lang == 'python' else 'main.ptl')
    src.write_text(code)
    fmt = 'detailed' if arm == 'DG-detailed' else 'concise'
    if lang == 'ptl':
        check = potato(binary, 'check', src, fmt)
    else:
        rc, out, err = call(['python3', '-I', '-m', 'py_compile', str(src)], wd)
        check = {'ok': rc == 0, 'diags': [] if rc == 0 else [{'code': 'PY_SYNTAX', 'msg': err}]}
    diags = list(check.get('diags', check.get('diagnostics', [])))
    result = {'pass': False, 'compile_ok': bool(check.get('ok')), 'tests_passed': 0,
              'tests_total': len(task.tests), 'diagnostics': diags, 'run_s': 0.,
              'failure': 'compile', 'check': check, 'tests': []}
    if not check.get('ok'):
        result['feedback'] = feedback_json(check, arm)
        return result
    for test in task.tests:
        start = time.monotonic()
        if lang == 'ptl':
            js = potato(binary, 'run', src, fmt, test.input)
            rc, out, err = js.get('exit', 1), js.get('stdout', ''), js.get('stderr', '')
            ds = js.get('diags', [])
        else:
            rc, out, err = call(['python3', '-I', str(src)], wd, test.input, timeout=30)
            ds = [] if rc == 0 else [{'code': 'PY_RUNTIME', 'msg': err}]
            js = {'ok': rc == 0, 'exit': rc, 'stdout': out, 'diags': ds}
        same, reason = outputs_match(out, test.expected, task.meta)
        ok = rc == 0 and same and js.get('ok', False)
        diags.extend({**d, 'test': test.name} for d in ds)
        result['tests'].append({'test': test.name, 'ok': ok, 'exit': rc, 'stdout': out,
                                'expected': test.expected, 'input': test.input,
                                'error': js.get('error'), 'diags': ds,
                                'reason': reason, 'stderr': err})
        result['run_s'] += time.monotonic() - start
    result['tests_passed'] = sum(t['ok'] for t in result['tests'])
    result['pass'] = result['tests_passed'] == result['tests_total']
    if lang == 'ptl' and re.search(r'^test\s+["\']', code, re.M):
        tj = potato(binary, 'test', src, fmt)
        result['embedded_tests'] = tj
        if not tj.get('ok'):
            result['pass'] = False
            diags.extend(tj.get('diags', []))
    result['failure'] = None if result['pass'] else (
        'runtime' if any(t['exit'] != 0 for t in result['tests']) else 'wrong')
    result['feedback'] = evaluation_feedback(result,arm)
    return result


def model_complete(model, prompt, wd):
    wd.mkdir(parents=True, exist_ok=True)
    argv = MODELS[model].copy()
    child_env=None
    if argv[0] == 'opencode':
        # Free models require OpenCode's native toolkit to remain declared.
        # ASK cannot execute without approval; the detached CLI has no approval
        # input. Independently reject every response with any actual tool call.
        rules=[{'action':'*','resource':'*','effect':'ask' if model.endswith('-free') else 'deny'}]
        settings={'snapshots':False,'permissions':rules,
            'agents':{'e5-answer':{'description':'E5 tools-disabled answer',
                'mode':'primary','permissions':rules}}}
        child_env=opencode_env(wd,settings)
        argv+=['--standalone','--agent','e5-answer',prompt]
    t = time.monotonic()
    rc, out, err = call(argv, wd, None if argv[0] == 'opencode' else prompt, timeout=600,env=child_env,reject_tools=True)
    (wd / 'prompt.txt').write_text(prompt)
    (wd / 'stdout.txt').write_text(out)
    (wd / 'stderr.txt').write_text(err)
    text, tin, tout, cost = parse_cli_output(out)
    events = []
    for line in out.splitlines():
        try: events.append(json.loads(line))
        except ValueError: pass
    if argv[0]=='opencode' and (tin is None or tout is None):
        sessions=[e.get('sessionID') for e in events if e.get('sessionID')]
        if sessions:
            try:
                from oc_wrap import usage
                tokens=usage(sessions[-1])
                if tokens['usage']['input_tokens'] or tokens['usage']['output_tokens']:
                    tin,tout=tokens['usage']['input_tokens'],tokens['usage']['output_tokens']
                    cost=tokens['cost_usd']
            except Exception:pass
    tool_calls = sum(1 for e in events if (e.get('type') == 'tool_use' and e.get('part',{}).get('tool')!='finish') or
                     e.get('item', {}).get('type') in ('command_execution','file_change','mcp_tool_call','web_search','collab_agent_tool_call'))
    error = None if rc == 0 else (out[-1500:] + err[-1000:])
    if events and events[-1].get('is_error'): error = events[-1].get('result', 'CLI error')
    provider_errors=[e.get('error') for e in events if e.get('type')=='error']
    if provider_errors:error=json.dumps(provider_errors[-1])
    return Completion(text, tin or 0, tout or 0, time.monotonic() - t,
                      tokens_estimated=tin is None or tout is None,
                      cost_usd=cost, error=error), tool_calls


def opencode_env(wd,settings):
    # The installed v2 standalone agent registry uses global config. Isolate that
    # config per process; leave the user's auth/data directory unchanged.
    home=wd/'xdg-config';config=home/'opencode/opencode.json'
    config.parent.mkdir(parents=True,exist_ok=True)
    config.write_text(json.dumps(settings))
    (wd/'opencode.json').write_text(json.dumps(settings))
    return {**os.environ,'XDG_CONFIG_HOME':str(home),'PWD':str(wd)}


def specs(core, enc):
    # Complete Markdown units, never a chopped code fence. S1 omits only the table;
    # S4 adds the actual table rather than a prose note. Freeze the chosen pages.
    without = re.sub(r'\n## Not Python\n.*?(?=\n## )', '\n', core, flags=re.S)
    pages = {'S1': without, 'S4': core}
    chunks = re.split(r'(?=```ptl[^\n]*\n)', without)
    units = []
    for chunk in chunks:
        if chunk.startswith('```'):
            end = chunk.find('```', 3)
            units.append(chunk[:end + 3] + '\n')
            rest = chunk[end + 3:]
            units.extend(p + '\n' for p in rest.split('\n\n') if p.strip())
        else: units.extend(p + '\n' for p in chunk.split('\n\n') if p.strip())
    # Keep the identity and binding/control-flow examples early at every length.
    priority = sorted(enumerate(units), key=lambda pair: (
        0 if 'write Python 3' in pair[1] else
        1 if 'let limit' in pair[1] else
        2 if 'for i in range(4)' in pair[1] else
        3 if pair[1].startswith('```') else 4, pair[0]))
    for name, limit in [('S5-0.8k', 800), ('S5-1.5k', 1500), ('S5-2.5k', 2500)]:
        if name == 'S5-2.5k' and len(enc.encode(core)) <= limit:
            pages[name] = core
            continue
        selected = []
        for index, unit in priority:
            candidate = '\n'.join(u for _, u in sorted(selected + [(index, unit)]))
            if len(enc.encode(candidate)) <= limit: selected.append((index, unit))
        pages[name] = '\n'.join(u for _, u in sorted(selected))
    return pages


def apply_edits(source, edits):
    """Apply compiler Unicode-scalar spans, including multiline edits, bottom-up."""
    lines = source.splitlines(keepends=True)
    offsets = [0]
    for line in lines: offsets.append(offsets[-1] + len(line))
    parsed = []
    for edit in edits:
        m = re.search(r':(\d+):(\d+)-(?:([0-9]+):)?([0-9]+)$', edit['at'])
        if not m: raise ValueError('unsupported span: ' + edit['at'])
        l, c, l2, c2 = m.groups(); l, c, l2, c2 = int(l), int(c), int(l2 or l), int(c2)
        begin, end = offsets[l - 1] + c - 1, offsets[l2 - 1] + c2 - 1
        if not 0 <= begin <= end <= len(source): raise ValueError('span outside source')
        parsed.append((begin, end, edit['new']))
    parsed.sort()
    if any(a[1] > b[0] for a, b in zip(parsed, parsed[1:])): raise ValueError('overlapping edits')
    for begin, end, new in reversed(parsed): source = source[:begin] + new + source[end:]
    return source


def parse_json_reply(text):
    fences = re.findall(r'```(?:json)?\s*\n(.*?)```', text, re.S)
    return json.loads(fences[-1] if fences else text)


def edit_program(binary, current, text, arm, wd):
    """ED arms perform edits; a rejected edit leaves the candidate unchanged."""
    src = wd / 'main.ptl'
    src.write_text(current)
    try:
        req = parse_json_reply(text)
        if arm == 'ED-ptl':
            req.update(schema='ptl.edit/2', file=str(src), require='parse')
            rc, out, err = call([str(binary), 'edit', '--json'], wd, json.dumps(req))
            reply = json.loads(out)
            return src.read_text(), {'ok': rc == 0 and reply.get('ok', False), 'reply': reply}
        edits = req['edits']
        updated = current
        for e in edits:
            old, new = e['old_text'], e['new_text']
            count = updated.count(old)
            if count != 1: return current, {'ok': False, 'reason': f'text matches {count} times'}
            updated = updated.replace(old, new, 1)
        return updated, {'ok': True}
    except (ValueError, KeyError, TypeError) as e:
        return current, {'ok': False, 'reason': str(e)}


def native_episode(binary, model, arm, task, sample, ctx):
    """Actual installed CLI using only an ephemeral, budget-enforcing MCP server."""
    lang='python' if arm=='P-full' else 'ptl'
    wd=Path(tempfile.mkdtemp(prefix='native-',dir=SCRATCH))
    key=f'{model}/{arm}/{task.id}/{sample}'
    previous=ctx.get('resume',{}).get(key,[])
    prior_runs=max((r['attempt'] for r in previous),default=0)
    prior_calls=sum(r.get('tool_calls',0) for r in previous)
    spec=ctx['pages']['S1'] if lang=='ptl' else 'Python 3; standard library only.'
    cfg={'binary':str(binary),'workdir':str(wd),'task':task.id,'lang':lang,
         'arm':arm,'edit':'guarded' if arm=='ED-ptl' else 'text','spec':spec,
         'initial_runs':prior_runs,'initial_calls':prior_calls}
    if previous:
        saved=previous[-1].get('resume_candidate')
        (wd/('main.py' if lang=='python' else 'main.ptl')).write_text(
            previous[-1]['code'] if saved is None else saved)
    config=wd/'tools-config.json';config.write_text(json.dumps(cfg))
    server=[sys.executable,str(HERE/'phase_b_tools.py'),str(config)]
    names=['ptl_spec','ptl_write','ptl_outline','ptl_show','ptl_explain','ptl_check','ptl_edit','ptl_fix','ptl_run','ptl_test']
    child_env=None
    prompt=('Solve the task using only the potato-e5 MCP tools. Read ptl_spec once, create the candidate '
            'using ptl_write, then check/edit/run until it passes. At most 5 run/test evaluations are allowed; '
            'stop immediately when one passes. Work only on the candidate exposed by these tools. Do not '
            'use shell, file tools, web, skills or other agents. The task is also returned by ptl_spec.\n'+task.spec)
    if previous:
        prompt=('Resume the SAME candidate after an infrastructure interruption. It already exists: '
                'read ptl_spec and ptl_outline; do not call ptl_write. Preserve the existing candidate '
                f'and continue checking/editing/testing. {prior_runs} of 5 evaluations have '
                'already been consumed. Stop immediately when an evaluation passes. Use only the '
                'potato-e5 MCP tools; no shell, file tools, web, skills or other agents. The task is below.\n'
                +task.spec+'\nLast evaluation feedback:\n'+previous[-1]['evaluation']['feedback'])
    if model=='sonnet-5.5':
        mc=wd/'mcp.json';mc.write_text(json.dumps({'mcpServers':{'potato-e5':{'command':server[0],'args':server[1:]}}}))
        argv=['claude','-p','--model','claude-sonnet-5-5','--strict-mcp-config','--mcp-config',str(mc),
              '--tools','','--allowedTools',','.join('mcp__potato-e5__'+n for n in names),
              '--setting-sources','','--disable-slash-commands',
              '--permission-mode','dontAsk','--no-session-persistence','--output-format','stream-json','--verbose',prompt]
    elif model=='gpt-6.1-sol':
        argv=['codex','exec','--model','gpt-6.1-sol','--ephemeral','--ignore-user-config','--skip-git-repo-check',
              '--json','--sandbox','read-only','--disable','shell_tool','--disable','multi_agent',
              '-c','model_reasoning_effort="xhigh"',
              '-c','mcp_servers.potato-e5.command='+json.dumps(server[0]),
              '-c','mcp_servers.potato-e5.args='+json.dumps(server[1:]),
              '-c','mcp_servers.potato-e5.cwd='+json.dumps(str(wd)),
              '-c','mcp_servers.potato-e5.required=true',
              '-c','mcp_servers.potato-e5.enabled_tools='+json.dumps(names),
              '-c','mcp_servers.potato-e5.default_tools_approval_mode="approve"',
              '-c','web_search="disabled"',prompt]
    elif MODELS[model][0]=='opencode':
        # OpenCode v2 schema: mcp.servers and ordered permission rules.
        # A standalone process prevents a shared server retaining another arm's config.
        rules=[{'action':'*','resource':'*','effect':'ask' if model.endswith('-free') else 'deny'},
               {'action':'potato_e5_*','resource':'*','effect':'allow'}]
        settings={
            'snapshots':False,'mcp':{'servers':{'potato_e5':{'type':'local','command':server,
                'cwd':str(wd),'codemode':True,'protocol':'legacy',
                'timeout':{'execution':600000}}}},'permissions':rules,
            'agents':{'e5':{'description':'Confined E5 evaluator','mode':'primary',
                            'permissions':rules}}}
        child_env=opencode_env(wd,settings)
        prompt=prompt.replace('potato-e5','potato_e5')
        prompt+='\nUse OpenCode Code Mode execute to call tools.potato_e5.'+names[0]+'({section:"core"}). The namespace exposes '+', '.join(names)+'. Use tools.search({query:"potato_e5"}) if you need their signatures. Inside execute, call only these MCP tools or search; no other tools.'
        argv=MODELS[model]+['--standalone','--agent','e5',prompt]
    else:
        shutil.rmtree(wd)
        raise ValueError('Native MCP configuration is not implemented for this unavailable CLI model')
    start=time.monotonic()
    try:
        rc,out,err=call(argv,wd,timeout=1800,env=child_env)
        # Claude stream events contain per-message usage and a final cumulative
        # result. Count the final result once, not both views of the same tokens.
        final_results=[]
        for line in out.splitlines():
            try:e=json.loads(line)
            except ValueError:continue
            if e.get('type')=='result':final_results.append(e)
        usage_input=json.dumps(final_results[-1]) if final_results else out
        _,tin,tout,cost=parse_cli_output(usage_input)
        if argv[0]=='opencode' and (tin is None or tout is None):
            sessions=[]
            for line in out.splitlines():
                try:event=json.loads(line)
                except ValueError:continue
                if event.get('sessionID'):sessions.append(event['sessionID'])
            if sessions:
                try:
                    from oc_wrap import usage
                    tokens=usage(sessions[-1])
                    if tokens['usage']['input_tokens'] or tokens['usage']['output_tokens']:
                        tin,tout=tokens['usage']['input_tokens'],tokens['usage']['output_tokens']
                        cost=tokens['cost_usd']
                except Exception:pass
        events=[json.loads(s) for s in (wd/'tools.jsonl').read_text().splitlines()] if (wd/'tools.jsonl').exists() else []
        runs=[e for e in events if 'run' in e]
        forbidden=[];terminal_errors=[]
        for line in out.splitlines():
            try:e=json.loads(line)
            except ValueError:continue
            if e.get('type')=='error':terminal_errors.append(e)
            item=e.get('item',{})
            if item.get('type') in ('command_execution','file_change','web_search','collab_agent_tool_call'):forbidden.append(item['type'])
            if item.get('type')=='mcp_tool_call' and item.get('server')!='potato-e5':forbidden.append(item.get('server','unknown MCP server'))
            message=e.get('message',{})
            for p in message.get('content',[]) if isinstance(message,dict) else []:
                if p.get('type')=='tool_use' and not p.get('name','').startswith('mcp__potato-e5__'):forbidden.append(p.get('name'))
            if e.get('type')=='tool_use':
                tool=e.get('part',{}).get('tool','')
                # OpenCode finish is its response envelope, not an external action.
                state=e.get('part',{}).get('state',{})
                if tool=='execute':
                    nested=state.get('metadata',{}).get('metadata',{}).get('toolCalls',[])
                    forbidden.extend(c.get('tool','unknown') for c in nested
                        if c.get('status')=='completed' and c.get('tool')!='search'
                        and not c.get('tool','').startswith(('potato_e5.','potato_e5_')))
                elif tool and tool!='finish' and not tool.startswith(('potato-e5_','potato_e5_')) and state.get('status')=='completed':
                    forbidden.append(tool)
        initialized=any(e.get('protocol')=='initialize' for e in events)
        error=(err[-1000:] or out[-1500:] or 'native CLI failed') if rc or any(
            e.get('is_error') for e in final_results) or terminal_errors or (not runs and not initialized) else None
        noncompliant=bool(forbidden) or (not runs and initialized and not error)
        actual_runs=bool(runs)
        candidate=wd/('main.py' if lang=='python' else 'main.ptl')
        current=candidate.read_text() if candidate.exists() else ''
        call_count=sum('tool' in e for e in events)
        interrupted=bool(error and actual_runs and not noncompliant and not runs[-1]['evaluation']['pass']
                         and runs[-1]['run']<5)
        if not runs:runs=[{'run':prior_runs+1,'code':current,
            'evaluation':{'pass':False,'tests_passed':0,'tests_total':len(task.tests),
            'failure':'model_error' if error else 'tool_protocol','diagnostics':[],'run_s':0.,'feedback':out[-1500:]+err[-1000:]}}]
        rows=[]
        initial_code=next((e.get('arguments',{}).get('code') for e in events if e.get('tool')=='ptl_write'),None)
        for i,run in enumerate(runs):
            ev=run['evaluation'];ds=ev['diagnostics'];last=i==len(runs)-1
            rows.append({'schema':'ptl.agent-attempt/2','run_id':ctx['run_id'],'model':model,'arm':arm,
                'lang':lang,'mode':'full-agent','task':task.id,'category':task.category,'sample':sample,'attempt':run['run'],
                'episode_key':f'{model}/{arm}/{task.id}/{sample}','pass':ev['pass'] and not noncompliant,
                'tests_passed':ev['tests_passed'],'tests_total':ev['tests_total'],
                'failure':'model_error' if error and not actual_runs else 'tool_protocol' if noncompliant else ev['failure'],'diagnostics':ds,
                'codes':sorted({d['code'] for d in ds}), 'foreign_forms':[], 'unknown_names':[],
                'fix_offered':any(d.get('fixes') for d in ds),
                'fix_applied':last and any(e.get('tool')=='ptl_fix' and e.get('result',{}).get('applied') for e in events),
                'tokens_in':(tin or 0) if last else 0,'tokens_out':(tout or 0) if last else 0,
                'tokens_estimated':tin is None or tout is None,
                'model_error':error if not actual_runs else None,'tool_calls':call_count if last else 0,
                'cost_usd':cost if last else 0,'wall_s':time.monotonic()-start if last else 0,'run_s':ev['run_s'],
                'code':run['code'],'code_hash':sha(run['code']),'first_attempt_code':initial_code if run['run']==1 else None,
                'spec_sha256':sha(spec),'potato_sha256':ctx['binary_hash'],'potato_version':ctx['version'],
                'potato_version_sha256':sha(ctx['version']),
                'evaluation':ev,'native_events':events if last else [],'forbidden_tools':forbidden,
                'edit':{'ok':not any(e.get('tool')=='ptl_edit' and (e.get('isError') or not e.get('result',{}).get('ok',False)) for e in events)} if last else None,
                'cli_stdout':out if (error or noncompliant) and last else None,'cli_stderr':err if (error or noncompliant) and last else None,
                'resume_candidate':current if last else None,
                'native_completion_error':error if actual_runs and last else None,
                'native_marker':bool(error and not actual_runs),
                'episode_complete':last and not interrupted and not (error and not actual_runs)})
        if interrupted:
            # The evaluation is real; only the unavailable continuation is an
            # infrastructure row. Keep the first draft and the remaining budget.
            rows.append({**rows[-1],'attempt':runs[-1]['run']+1,'pass':False,
                'failure':'model_error','model_error':error,'native_marker':True,
                'code':current,'code_hash':sha(current),'diagnostics':[],'codes':[],
                'tests_passed':0,'fix_offered':False,'fix_applied':False,'first_attempt_code':None,
                'evaluation':{'pass':False,'failure':'model_error','feedback':error},
                'tokens_in':0,'tokens_out':0,'cost_usd':0,'wall_s':0,'run_s':0,
                'native_events':[],'tool_calls':0,'episode_complete':False})
        return rows
    finally:shutil.rmtree(wd)


def episode(binary, model, arm, task, sample, ctx):
    equivalent={'DG-concise':'S1','L-checked':'S1','S5-2.5k':'S4'}.get(arm)
    source_key=f'{model}/{equivalent}/{task.id}/{sample}' if equivalent else None
    original=ctx.get('completed',{}).get(source_key) if source_key else None
    if original and ctx['pages'].get(arm,ctx['pages']['S1'])==ctx['pages'].get(equivalent,ctx['pages']['S1']):
        copied=json.loads(json.dumps(original))
        for row in copied:
            row.update(arm=arm,episode_key=f'{model}/{arm}/{task.id}/{sample}',
                       shared_episode=source_key,cost_usd=0,wall_s=0.,run_s=0.)
        return copied
    if arm in ('ED-text','ED-ptl','P-full'):
        return native_episode(binary,model,arm,task,sample,ctx)
    lang = 'python' if arm == 'P' else 'ptl'
    cfg = {'include_spec': lang == 'ptl'}
    spec = ctx['pages'].get(arm, ctx['pages']['S1'])
    base = base_prompt(task, lang, spec, ctx['version'], cfg)
    rows = list(ctx.get('resume', {}).get(f'{model}/{arm}/{task.id}/{sample}', []))
    history = [(r.get('fixed_code', r['code']), r['evaluation']['feedback']) for r in rows]
    previous = rows[-1].get('fixed_code', rows[-1]['code']) if rows else ''
    limit = 3
    used=sum(1+int('fix_round' in r) for r in rows)
    wd = Path(tempfile.mkdtemp(prefix='phase-b-', dir=SCRATCH))
    key = f'{model}/{arm}/{task.id}/{sample}'
    def persist(complete=False):
        directory=ctx.get('checkpoint_dir')
        if not directory or not rows:return
        if complete:rows[-1]['episode_complete']=True
        path=directory/f'{ctx["dataset"]}-{sha(key)}.json'
        temporary=path.with_suffix('.new')
        temporary.write_text(json.dumps({'rows':rows},ensure_ascii=False)+'\n')
        temporary.replace(path)
    try:
        for attempt in range(len(rows) + 1, limit + 1):
            if used>=limit:break
            used+=1
            start = time.monotonic()
            prompt = base if attempt == 1 else repair_prompt(base, history, lang)
            shared = ctx.get('first_drafts',{}).get((model,task.id,sample)) if attempt==1 and arm in ('F0','F1','F2','DG-concise','DG-detailed','L-checked') else None
            if shared:
                comp=Completion(f'```ptl\n{shared["code"]}```',shared['tokens_in'],shared['tokens_out'],0,
                                tokens_estimated=shared['tokens_estimated'],cost_usd=0)
                tools=0
            else: comp, tools = model_complete(model, prompt, wd / f'model-{attempt}')
            edit = None
            if comp.error or tools:
                ev = {'pass': False, 'tests_passed': 0, 'tests_total': len(task.tests),
                      'diagnostics': [], 'run_s': 0., 'failure': 'tool_protocol' if tools else 'model_error',
                      'feedback': comp.error or 'Tools used in a tools-disabled condition'}
                code = extract_code(comp.text,lang) if tools and not comp.error else ''
            else:
                code = extract_code(comp.text, lang)
                if shared and (arm!='DG-detailed' or shared['failure']=='tool_protocol'):
                    ev=json.loads(json.dumps(shared['evaluation']))
                    ev['feedback']=evaluation_feedback(ev,arm)
                    (wd/f'eval-{attempt}').mkdir()
                    (wd/f'eval-{attempt}'/'main.ptl').write_text(code)
                else: ev = evaluate(binary, lang, code, task, wd / f'eval-{attempt}', arm)
            ds = ev['diagnostics']
            fixes = [f for d in ds for f in d.get('fixes', []) if f.get('app') == 'machine']
            forms,names=tags(ds,code)
            row = {'schema': 'ptl.agent-attempt/2', 'run_id': ctx['run_id'], 'model': model,
                   'arm': arm, 'lang': lang, 'task': task.id, 'category': task.category,
                   'sample': sample, 'attempt': attempt, 'episode_key': key,
                   'round':used,
                   'pass': ev['pass'], 'tests_passed': ev['tests_passed'], 'tests_total': ev['tests_total'],
                   'failure': ev['failure'], 'diagnostics': ds, 'codes': sorted({d.get('code') for d in ds if d.get('code')}),
                   'foreign_forms': forms, 'unknown_names': names,
                   'fix_offered': any(d.get('fixes') for d in ds),
                   'fix_exposed': arm not in ('F0','F1'), 'fix_applied': False, 'tokens_in': comp.prompt_tokens,
                   'tokens_out': comp.completion_tokens, 'tokens_estimated': comp.tokens_estimated,
                   'model_error': comp.error, 'tool_calls': tools, 'cost_usd': comp.cost_usd,
                   'wall_s': time.monotonic() - start, 'run_s': ev['run_s'], 'code': code,
                   'code_hash': sha(code), 'first_attempt_code': code if attempt == 1 else None,
                   'spec_sha256': sha(spec if lang == 'ptl' else ''),
                   'potato_version': ctx['version'], 'potato_sha256': ctx['binary_hash'],
                   'potato_version_sha256':sha(ctx['version']),
                   'evaluation': ev, 'edit': edit, 'prompt_sha256': sha(prompt)}
            if shared:
                row['shared_first_draft']=shared['episode_key']
                row['shared_first_tool_requests']=shared.get('tool_calls',0)
                row['run_s']=0. if arm!='DG-detailed' else row['run_s']
            rows.append(row)
            if len(rows) > 1:
                prior = rows[-2]
                for diag in prior['diagnostics']:
                    for fix in diag.get('fixes', []):
                        if fix.get('app') != 'machine': continue
                        try: matched = apply_edits(prior['code'], fix['edits']) == code
                        except (ValueError, KeyError, IndexError): matched = False
                        if matched: row['model_fix_accepted'] = True
            previous = code
            if ev['pass'] or ev['failure'] in ('model_error','tool_protocol'):
                persist(True);break
            feedback = ev['feedback']
            if arm == 'F2' and fixes and used<limit:
                src = wd / f'eval-{attempt}' / 'main.ptl'
                fix = potato(binary, 'fix', src)
                changed = src.read_text()
                row['auto_fix'] = fix
                row['fix_applied'] = bool(fix.get('applied'))
                row['fixed_code'] = changed
                if changed!=code:
                    used+=1;row['fix_round']=used
                    after = evaluate(binary, lang, changed, task, wd / f'fixed-{attempt}', arm)
                    row['fix_evaluation'] = after
                    row['fix_to_pass'] = after['pass']
                else:
                    after=ev;row['fix_no_change']=True
                feedback = after['feedback']+'\n`potato fix` result: ' + feedback_json(fix,arm) + '\nFixed program:\n' + changed
                if after['pass']:
                    # First-try remains the unassisted model draft. Final success includes
                    # this explicitly logged automatic repair; no phantom model tokens.
                    row['pass_after_fix'] = True
                    persist(True)
                    break
                previous = changed
            history.append((previous, feedback))
            persist(used>=limit)
        rows[-1]['episode_complete'] = True
        persist(True)
        return rows[len(ctx.get('resume', {}).get(key, [])):]
    finally:
        shutil.rmtree(wd)


def merge_native_markers(existing,invalid):
    """Fold unscored continuation state into the last real native evaluation."""
    for marker in invalid:
        if not marker.get('native_marker'):continue
        prefix=[r for r in existing if r['episode_key']==marker['episode_key'] and r['failure']!='model_error']
        if not prefix:continue
        last=max(prefix,key=lambda r:r['attempt'])
        last['resume_candidate']=marker.get('resume_candidate',marker['code'])
        last['native_events']=(last.get('native_events') or [])+marker.get('native_events',[])
        for field in ('tokens_in','tokens_out','tool_calls','wall_s','cost_usd'):
            last[field]=(last.get(field) or 0)+(marker.get(field) or 0)
        last['tokens_estimated']=last['tokens_estimated'] or marker['tokens_estimated']
        last.setdefault('native_interruption_history',[]).append(marker['model_error'])


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--out', type=Path, default=HERE / 'results/phaseB')
    ap.add_argument('--models', nargs='+', choices=list(MODELS), default=['sonnet-5.5', 'gpt-6.1-sol'])
    ap.add_argument('--arms', nargs='+', choices=ARMS, default=ARMS)
    ap.add_argument('--set', choices=['test', 'trap', 'ml', 'fresh'], default='test')
    ap.add_argument('--repeat', type=int, default=3)
    ap.add_argument('--tasks', help='explicit task IDs, for harness smoke tests only')
    ap.add_argument('--workers',type=int,choices=(1,2),default=1 if os.environ.get('PTL_PB_SCRATCH') else 2)
    a = ap.parse_args()
    if os.getpriority(os.PRIO_PROCESS, 0) < 10: ap.error('run under nice -n 10')
    if not SCRATCH.exists(): ap.error(f'create authorized scratch {SCRATCH} first')
    os.environ.update(TMPDIR=str(SCRATCH), TIKTOKEN_CACHE_DIR=str(SCRATCH / 'tiktoken-cache'),
                      PYTHONPYCACHEPREFIX=str(SCRATCH/'pycache'),
                      POTATO_NO_SLEEP='1', NO_COLOR='1', PTL_THREADS='1')
    tempfile.tempdir = str(SCRATCH)
    import tiktoken
    enc = tiktoken.get_encoding('o200k_base')
    binary = SCRATCH / 'potato'
    if not binary.exists(): ap.error('freeze potato into scratch before starting')
    rc, core, err = call([str(binary), 'spec'], SCRATCH)
    if rc: ap.error(err)
    pages = specs(core, enc)
    _, version, _ = call([str(binary), '--version'], SCRATCH)
    version = re.search(r'PotatoLang[^\n]+', version).group()
    ctx = {'pages': pages, 'version': version, 'binary_hash': sha(binary.read_bytes())}
    ids = [s for s in (HERE / 'sets' / (a.set + '.txt')).read_text().splitlines() if s and not s.startswith('#')]
    tasks = load_tasks(a.tasks or ','.join(ids))
    if not a.tasks and {t.id for t in tasks} != set(ids): ap.error('task set mismatch')
    a.out.mkdir(parents=True, exist_ok=True)
    ctx['run_id'] = sha(ctx['binary_hash'] + json.dumps(pages, sort_keys=True))[:16]
    specdir = a.out / 'specs'; specdir.mkdir(exist_ok=True)
    for arm, page in pages.items(): (specdir / (arm + '.md')).write_text(page)
    metadata = {'schema': 'ptl.phase-b/1', 'binary_sha256': ctx['binary_hash'], 'version': version,
                'core_tokens': len(enc.encode(core)), 'models': MODELS,'emitted_spec_arm':'S4',
                'evaluation_models':a.models,
                'specs': {arm: {'sha256': sha(page), 'tokens': len(enc.encode(page))} for arm, page in pages.items()},
                'samples': a.repeat,
                'tasks': [s for s in (HERE/'sets/test.txt').read_text().splitlines() if s and not s.startswith('#')],
                'sets': {name: [s for s in (HERE/'sets'/f'{name}.txt').read_text().splitlines() if s and not s.startswith('#')]
                         for name in ('test','trap','ml','fresh') if (HERE/'sets'/f'{name}.txt').exists()},
                'workers': a.workers, 'nice': os.getpriority(os.PRIO_PROCESS, 0),
                'requested_arms':a.arms,'native_source_logging':True,
                'repair_feedback': {'max_string_chars':600,'max_list_items':20,'failing_cases':2},
                'execution_guard_seconds':30,'tensor_threads':1,
                'native_run_budget':5,'native_call_budget':None,'native_continuation_preserves_evaluations':True,
                'reasoning_effort':{'gpt-6.1-sol':{'one_shot_check_loop':'high','full_agent':'xhigh'}},
                'opencode_policy': {'standalone':True,'snapshots':False,
                    'isolated_global_config':True,
                    'one_shot_permissions':'paid: deny; free: ask with no approval input; zero actual calls required',
                    'full_agent_permissions':'allow potato_e5_*; other actions denied or ask with no approval input'},
                'limitations': ['L-indent unsupported: no indent-only front-end flag exists.',
                                'Native full-agent usage is aggregate per episode, not attributed to individual evaluations.',
                                'Nemotron fallback is 30B total/3B active; serving quantization/revision is undisclosed.']}
    meta = a.out / 'manifest.json'
    if meta.exists():
        previous_meta=json.loads(meta.read_text())
        if previous_meta['binary_sha256'] != ctx['binary_hash']:
            ap.error('refusing to mix different frozen binaries')
        metadata['evaluation_models']=sorted(set(previous_meta.get('evaluation_models',[]))|set(a.models))
    meta.write_text(json.dumps(metadata, indent=2) + '\n')
    path = a.out / (a.set + '.jsonl')
    existing = [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []
    checkpoint_dir=a.out/'checkpoints';checkpoint_dir.mkdir(exist_ok=True)
    ctx.update(checkpoint_dir=checkpoint_dir,dataset=a.set)
    known={(r['episode_key'],r['attempt']):r for r in existing}
    recovered=[]
    journals=sorted(checkpoint_dir.glob(a.set+'-*.json'))
    for journal in journals:
        for row in json.loads(journal.read_text())['rows']:
            key=(row['episode_key'],row['attempt'])
            if key in known:
                if known[key]!=row:ap.error('checkpoint conflicts with committed attempt: '+str(key))
            else:known[key]=row;recovered.append(row)
    if recovered:
        existing+=recovered
        path.write_text(''.join(json.dumps(r,ensure_ascii=False)+'\n' for r in existing))
    for journal in journals:journal.unlink()
    ctx['first_drafts']={(r['model'],r['task'],r['sample']):r for r in existing
                         if r['arm']=='S1' and r['attempt']==1 and r['failure']!='model_error'}
    # Archive infrastructure responses; retain and resume their original model drafts.
    invalid = [r for r in existing if r['failure'] == 'model_error']
    if invalid:
        with (a.out/'infrastructure.jsonl').open('a') as audit:
            for r in invalid: audit.write(json.dumps(r, ensure_ascii=False) + '\n')
        merge_native_markers(existing,invalid)
        existing = [r for r in existing if r['failure'] != 'model_error']
        path.write_text(''.join(json.dumps(r, ensure_ascii=False)+'\n' for r in existing))
    ctx['resume'] = {}
    done = {r['episode_key'] for r in existing if r.get('episode_complete')}
    ctx['completed']={key:[r for r in existing if r['episode_key']==key] for key in done}
    for r in existing:
        if r['episode_key'] not in done:
            ctx['resume'].setdefault(r['episode_key'], []).append(r)
    for key, rs in ctx['resume'].items():
        for r in rs:
            # Retain measured first outcomes; presentation is derived from their
            # complete raw evidence, without rerunning or rerolling the first draft.
            r['evaluation']['feedback']=evaluation_feedback(r['evaluation'],r['arm'])
    jobs = [(m, arm, task, sample) for arm in a.arms for sample in range(1, a.repeat + 1)
            for task in tasks for m in a.models
            if f'{m}/{arm}/{task.id}/{sample}' not in done]
    print(f'{len(jobs)} remaining episodes; frozen {ctx["binary_hash"]}; {a.workers} workers', flush=True)
    stop_requested=[False]
    signal.signal(signal.SIGUSR1,lambda *_:stop_requested.__setitem__(0,True))
    with path.open('a') as fh, ThreadPoolExecutor(max_workers=a.workers) as pool:
        # Keep only two submitted jobs: no unbounded queue, and hard infrastructure
        # failures stop the batch without spending thousands of identical retries.
        remaining = deque(jobs)
        blocked = set()
        pending = {}
        def submit():
            if stop_requested[0]:return
            # Prefer another model while one is waiting on a provider. A slow
            # backend must not occupy both workers and stall reachable models.
            active={label[0] for label in pending.values()}
            active_primary=any(MODELS[m][0]!='opencode' for m in active)
            active_open=any(MODELS[m][0]=='opencode' for m in active)
            candidates=[(i,j) for i,j in enumerate(remaining) if j[0] not in blocked]
            preferred=None
            if not active_primary and any(MODELS[j[0]][0]!='opencode' for _,j in candidates):preferred='primary'
            elif not active_open and any(MODELS[j[0]][0]=='opencode' for _,j in candidates):preferred='open'
            if preferred:
                candidates=[(i,j) for i,j in candidates if (MODELS[j[0]][0]=='opencode')==(preferred=='open')]
            if not candidates:return
            eligible=[(i,j) for i,j in candidates if j[0] not in active] or candidates
            index,choice=eligible[0]
            del remaining[index]
            m, arm, task, sample = choice
            f = pool.submit(episode, binary, m, arm, task, sample, ctx)
            pending[f] = (m, arm, task.id, sample)
        for _ in range(a.workers):submit()
        n = 0
        while pending:
            f = next(as_completed(pending))
            label = pending.pop(f)
            rows = f.result()
            for row in rows: fh.write(json.dumps(row, ensure_ascii=False) + '\n')
            fh.flush(); n += 1
            last = rows[-1]
            (checkpoint_dir/f'{a.set}-{sha(last["episode_key"])}.json').unlink(missing_ok=True)
            ctx['completed'][last['episode_key']]=ctx['resume'].get(last['episode_key'],[])+rows
            for row in rows:
                if row['arm']=='S1' and row['attempt']==1:
                    ctx['first_drafts'][(row['model'],row['task'],row['sample'])]=row
            episode_rows=ctx['completed'][last['episode_key']]
            print(f'{n}/{len(jobs)} {label}: first={episode_rows[0]["pass"]} final={last["pass"] or last.get("pass_after_fix", False)} '
                  f'attempts={len(episode_rows)} wall={sum(r["wall_s"] for r in rows):.1f}s', flush=True)
            if last['failure'] == 'model_error':
                blocked.add(last['model'])
                print(f'Infrastructure failure: suspending {last["model"]}; unaffected models continue.', flush=True)
            submit()
    return 2 if stop_requested[0] else 1 if blocked else 0


if __name__ == '__main__':
    raise SystemExit(main())
