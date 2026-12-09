#!/usr/bin/env python3
"""A4 MCP conformance and tools-only smoke tasks. Run with --potato /path/to/potato.

Scratch uses --scratch or TMPDIR. scripts/mcp-clients.py exercises the installed
Claude Code and Codex clients using isolated, opt-in configurations.
"""
import argparse
import json
import os
from pathlib import Path
import selectors
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]

class Client:
    def __init__(self, potato, cwd, name='a4-conformance'):
        self.process = subprocess.Popen([str(potato), 'mcp'], cwd=cwd, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, bufsize=1)
        self.next_id = 0
        self.send('initialize', dict(protocolVersion='2025-06-18', capabilities={}, clientInfo=dict(name=name, version='1')))
        hello = self.receive()['result']
        assert hello['protocolVersion'] == '2025-06-18'
        assert hello['serverInfo']['name'] == 'potato'
        assert hello['instructions'] == 'Read `ptl_spec` once. Then: outline/show → edit → check → test → profile. Apply `machine` fixes with `ptl_fix`.'
        self.notify('notifications/initialized')
        self.catalog = self.request('tools/list')['tools']
        assert len(self.catalog) == 13
        self.schemas = {tool['name']: tool for tool in self.catalog}
        try:
            import jsonschema
        except ImportError:
            self.validator = None
        else:
            self.validator = jsonschema.Draft202012Validator
            for tool in self.catalog:
                self.validator.check_schema(tool['inputSchema'])
                self.validator.check_schema(tool['outputSchema'])

    def send(self, method, params=None):
        self.next_id += 1
        self.process.stdin.write(json.dumps(dict(jsonrpc='2.0', id=self.next_id, method=method, params=params or {})) + '\n')
        self.process.stdin.flush()

    def receive(self):
        selector = selectors.DefaultSelector()
        selector.register(self.process.stdout, selectors.EVENT_READ)
        assert selector.select(20), 'MCP response deadline exceeded'
        selector.close()
        line = self.process.stdout.readline()
        assert line, f'MCP unexpectedly closed: {self.process.poll()}'
        response = json.loads(line)
        assert response['jsonrpc'] == '2.0'
        assert response['id'] == self.next_id
        return response

    def notify(self, method):
        self.process.stdin.write(json.dumps(dict(jsonrpc='2.0', method=method)) + '\n')
        self.process.stdin.flush()

    def request(self, method, params=None):
        self.send(method, params)
        response = self.receive()
        assert 'error' not in response, response
        return response['result']

    def call(self, name, args, error=False):
        if self.validator and not error:
            self.validator(self.schemas[name]['inputSchema']).validate(args)
        result = self.request('tools/call', dict(name=name, arguments=args))
        if error is not None:
            assert result['isError'] == error, result
        assert result['content'] == [dict(type='text', text=result['content'][0]['text'])]
        structured = result['structuredContent']
        assert json.loads(result['content'][0]['text']) == structured
        if self.validator:
            self.validator(self.schemas[name]['outputSchema']).validate(structured)
        return structured

    def close(self):
        self.process.stdin.close()
        assert self.process.wait(timeout=5) == 0
        assert self.process.stderr.read() == '', 'MCP logged an unexpected diagnostic'
        self.process.stdout.close()
        self.process.stderr.close()

FIXTURE = '''fn square(x: int) -> int
    return x + x
end

print(square(5))

test "square"
    assert square(5) == 25
end
'''

# Each task is solved by edits addressed through the 13 tools, with no shell/text writes.
SMOKE = [
    ('square.ptl', 'Return the square of x, including negative and zero inputs.', '''fn square(x: int) -> int
    return 0
end

test "square"
    assert square(-3) == 9
    assert square(0) == 0
    assert square(5) == 25
end
''', 'fn square', '''fn square(x: int) -> int
    return x * x
end'''),
    ('words.ptl', 'Implement counts(text) as a case-insensitive dictionary of whitespace-separated word frequencies.', '''fn counts(text: str) -> dict[str, int]
    return {}
end

test "counts"
    assert counts("A b a") == {"a": 2, "b": 1}
    assert counts("") == {}
end
''', 'fn counts', '''fn counts(text: str) -> dict[str, int]
    var result = {}
    for word in text.lower().split()
        result[word] = result.get(word, 0) + 1
    end
    return result
end'''),
    ('parse.ptl', 'Implement plus_one(text): return None when parse_int fails, otherwise return the parsed integer plus one.', '''fn plus_one(text: str) -> int | None
    return None
end

test "parse"
    assert plus_one("41") == 42
    assert plus_one("-2") == -1
    assert plus_one("bad") is None
end
''', 'fn plus_one', '''fn plus_one(text: str) -> int | None
    let n = parse_int(text)
    if n is None
        return None
    end
    return n + 1
end'''),
]

def conformance(potato, scratch):
    (scratch / 'main.ptl').write_text(FIXTURE)
    c = Client(potato, scratch)
    assert c.request('ping') == {}
    expected = {'ptl_' + name for name in ['spec', 'explain', 'check', 'scope', 'outline', 'show', 'edit', 'fix', 'fmt', 'run', 'test', 'repl', 'profile']}
    assert set(c.schemas) == expected
    assert c.call('ptl_spec', {})['schema'] == 'ptl.spec/2'
    assert c.call('ptl_spec', {}) == json.loads(subprocess.check_output([str(potato), 'spec', '--json'], cwd=scratch))
    assert c.call('ptl_explain', {'code': 'E107'}) == json.loads(subprocess.check_output([str(potato), 'explain', 'E107', '--json'], cwd=scratch))
    assert c.call('ptl_check', {'paths': ['main.ptl'], 'types': True, 'shapes': True, 'format': 'detailed', 'max_diagnostics': 2})['ok']
    assert c.call('ptl_scope', {'at': 'main.ptl:2:12'})['schema'] == 'ptl.scope/2'
    outline = c.call('ptl_outline', {'file': 'main.ptl'})
    assert outline['items'][0]['sym'] == 'fn square'
    assert outline == json.loads(subprocess.check_output([str(potato), 'outline', 'main.ptl', '--json'], cwd=scratch))
    shown = c.call('ptl_show', {'symbol': 'fn square', 'file': 'main.ptl'})
    assert c.call('ptl_show', {'symbol': 'main.ptl::fn square'}) == shown
    before = (scratch / 'main.ptl').read_bytes()
    rejected = c.call('ptl_edit', {'schema': 'ptl.edit/2', 'file': 'main.ptl', 'edits': [{'replace_symbol': 'fn square', 'if_hash': '000000', 'with': SMOKE[0][4]}]}, error=True)
    assert rejected['diags'][0]['code'] == 'A602'
    assert (scratch / 'main.ptl').read_bytes() == before
    rejected = c.call('ptl_edit', {'schema': 'ptl.edit/2', 'file': 'main.ptl', 'edits': [{'replace_symbol': 'fn square', 'if_hash': shown['hash'], 'with': 'fn square(\nend'}]}, error=True)
    assert rejected['diags'][0]['code'] == 'A603'
    assert (scratch / 'main.ptl').read_bytes() == before
    assert c.call('ptl_edit', {'schema': 'ptl.edit/2', 'file': 'main.ptl', 'require': 'check', 'edits': [{'replace_symbol': 'fn square', 'if_hash': shown['hash'], 'with': SMOKE[0][4]}]})['ok']
    (scratch / 'foreign.ptl').write_text("def twice(x):\n    return x * 2\nend\nprint(twice(3))\n")
    before = (scratch / 'foreign.ptl').read_bytes()
    dry = c.call('ptl_fix', {'paths': ['foreign.ptl'], 'only': ['W510', 'W511'], 'level': 'machine', 'dry_run': True})
    assert dry['applied'] and dry['diff'] and (scratch / 'foreign.ptl').read_bytes() == before
    assert c.call('ptl_fix', {'paths': ['foreign.ptl']})['applied']
    assert not c.call('ptl_fix', {'paths': ['foreign.ptl']})['applied']
    (scratch / 'format.ptl').write_text('let x=1\nprint(x)\n')
    before = (scratch / 'format.ptl').read_bytes()
    assert c.call('ptl_fmt', {'paths': ['format.ptl'], 'check': True})['changed'] == ['format.ptl']
    assert (scratch / 'format.ptl').read_bytes() == before
    assert c.call('ptl_fmt', {'paths': ['format.ptl']})['changed'] == ['format.ptl']
    formatted = c.call('ptl_fmt', {'paths': ['format.ptl']})
    assert formatted['changed'] == []
    assert formatted == json.loads(subprocess.check_output([str(potato), 'fmt', 'format.ptl', '--json'], cwd=scratch))
    run = c.call('ptl_run', {'file': 'main.ptl', 'tier': 'interp', 'timeout_s': 1, 'seed': 0, 'input': ''})
    assert run['ok'] and run['stdout'] == '25\n'
    assert c.call('ptl_run', {'code': 'print(input())', 'input': 'hello\n', 'tier': 'vm'})['stdout'] == 'hello\n'
    run = c.call('ptl_run', {'code': 'print(1 // 0)', 'tier': 'interp'})
    assert not run['ok'] and run['error']['code'] == 'R201' and run['error']['at'].startswith('code.ptl:')
    start = time.monotonic()
    run = c.call('ptl_run', {'code': 'while True\n    pass\nend', 'timeout_s': .03})
    assert run['exit'] == 4 and run['error']['code'] == 'I700'
    assert time.monotonic() - start < 1
    tests = c.call('ptl_test', {'paths': ['main.ptl'], 'filter': 'square', 'fail_fast': True})
    assert tests['summary']['passed'] == 1 and tests['failures'] == []
    (scratch / 'failed.ptl').write_text('test "failure"\n    assert 1 == 2\nend\n')
    failed = c.call('ptl_test', {'paths': ['failed.ptl']})
    assert failed['summary']['failed'] == 1 and len(failed['failures']) == 1
    assert failed['failures'][0]['failure']['left'] == '1'
    assert c.call('ptl_repl', {'session': 'one', 'eval': 'var n = 2'})['changed'] == ['n']
    assert c.call('ptl_repl', {'session': 'one', 'eval': 'n += 3'})['changed'] == ['n']
    assert c.call('ptl_repl', {'session': 'one', 'eval': 'n'})['value'] == '5'
    assert not c.call('ptl_repl', {'session': 'one', 'eval': 'n = 99\nfail("abort")'})['ok']
    assert c.call('ptl_repl', {'session': 'one', 'eval': 'n'})['value'] == '5'
    assert c.call('ptl_repl', {'session': 'two', 'cmd': 'bindings'})['bindings'] == []
    assert 'var n' in c.call('ptl_repl', {'session': 'one', 'cmd': 'export'})['source']
    assert c.call('ptl_repl', {'session': 'two', 'cmd': 'load', 'file': 'format.ptl'})['ok']
    assert c.call('ptl_repl', {'session': 'one', 'cmd': 'reset'})['changed'] == ['n']
    assert c.call('ptl_profile', {'file': 'main.ptl', 'top': 3}, error=True)['diags'][0]['code'] == 'A600'
    (scratch / 'invalid.ptl').write_text('fn broken(\nend\n')
    assert c.call('ptl_outline', {'file': 'invalid.ptl'}, error=True)['diags'][0]['code'] == 'A603'
    assert c.call('ptl_show', {'symbol': 'fn absent', 'file': 'main.ptl'}, error=True)['diags'][0]['code'] == 'A600'
    assert c.call('ptl_scope', {'at': 'missing.ptl:1:1'}, error=True)['diags'][0]['code'] == 'A606'
    assert c.call('ptl_run', {'file': 'main.ptl', 'code': 'print(1)'}, error=True)['diags'][0]['code'] == 'A606'
    assert c.call('ptl_check', {'paths': 'main.ptl'}, error=True)['diags'][0]['code'] == 'A606'
    jit = c.call('ptl_run', {'code': 'print(1)', 'tier': 'jit'}, error=None)
    if jit['schema'] == 'ptl.tool-error/2':
        assert jit['diags'][0]['code'] == 'A606'
    else:
        assert jit['schema'] == 'ptl.run/2' and jit['tier'] == 'jit' and jit['stdout'] == '1\n'
    resources = c.request('resources/list')['resources']
    for resource in resources:
        reply = c.request('resources/read', {'uri': resource['uri']})['contents'][0]
        assert reply['uri'] == resource['uri'] and reply['text']
    assert len(c.request('resources/templates/list')['resourceTemplates']) == 3
    assert json.loads(c.request('resources/read', {'uri': 'ptl://explain/E107'})['contents'][0]['text'])['code'] == 'E107'
    c.send('resources/read', {'uri': 'ptl://examples/../../etc/passwd'})
    assert c.receive()['error']['code'] == -32002
    c.send('tools/call', {'name': 'ptl_migrate', 'arguments': {}})
    assert c.receive()['error']['code'] == -32602
    c.send('absent')
    assert c.receive()['error']['code'] == -32601
    c.notify('notifications/cancelled')
    assert c.request('ping') == {}
    # Three complete guarded-edit/check/test tasks, using tool calls only.
    for file, _, source, symbol, solution in SMOKE:
        (scratch / file).write_text(source)
        c.call('ptl_outline', {'file': file})
        show = c.call('ptl_show', {'symbol': symbol, 'file': file})
        assert c.call('ptl_edit', {'schema': 'ptl.edit/2', 'file': file, 'require': 'check', 'edits': [{'replace_symbol': symbol, 'if_hash': show['hash'], 'with': solution}]})['ok']
        assert c.call('ptl_check', {'paths': [file]})['ok']
        assert c.call('ptl_test', {'paths': [file]})['summary']['ok']
    c.close()
    print('PASS: initialize, 13 tools, schemas, resources, guarded edits, REPL isolation/rollback, limits, error paths, 3 tools-only smoke tasks')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--potato', type=Path, required=True)
    parser.add_argument('--scratch', type=Path)
    args = parser.parse_args()
    potato = args.potato.resolve()
    with tempfile.TemporaryDirectory(prefix='a4-mcp-', dir=args.scratch) as directory:
        conformance(potato, Path(directory))

if __name__ == '__main__':
    main()
