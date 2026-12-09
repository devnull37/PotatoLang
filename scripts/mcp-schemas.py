#!/usr/bin/env python3
"""A4: generate self-contained MCP schemas from the public CLI envelopes (stdlib only)."""
import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMAS = ROOT / 'schemas'

def obj(properties, required=(), **extra):
    return dict(type='object', properties=properties, required=list(required), additionalProperties=False, **extra)

def array(item):
    return dict(type='array', items=item)

STR = dict(type='string')
BOOL = dict(type='boolean')
PATH = dict(type='string', minLength=1, description='Project-relative file or directory.')
PATHS = dict(paths=array(PATH))

def enum(*values):
    return dict(type='string', enum=list(values))

def integer(minimum=0):
    return dict(type='integer', minimum=minimum)

def expand(value, document):
    if isinstance(value, list):
        return [expand(v, document) for v in value]
    if not isinstance(value, dict):
        return value
    if '$ref' in value:
        file, _, fragment = value['$ref'].partition('#')
        target = json.loads((SCHEMAS / file).read_text()) if file else document
        node = target
        for segment in fragment.lstrip('/').split('/') if fragment else []:
            node = node[segment.replace('~1', '/').replace('~0', '~')]
        return expand(node, target)
    return {k: expand(v, document) for k, v in value.items() if k not in ('$id', '$schema', '$defs')}

def load(name):
    document = json.loads((SCHEMAS / f'{name}-2.schema.json').read_text())
    return expand(document, document)

def outputs():
    diag = {'$ref': 'ptl.diag-2.schema.json'}
    return {
        'ptl.tool-error': obj(dict(schema={'const': 'ptl.tool-error/2'}, ok={'const': False}, diags=array(diag)), ('schema', 'ok', 'diags')),
        'ptl.fmt': obj(dict(schema={'const': 'ptl.fmt/2'}, changed=array(STR)), ('schema', 'changed')),
        'ptl.test-result': obj(dict(schema={'const': 'ptl.test-result/2'}, summary={'$ref': 'ptl.test-2.schema.json'}, failures=array({'$ref': 'ptl.test-2.schema.json'})), ('schema', 'summary', 'failures')),
        # A5 replies intentionally have no top-level schema field.
        'ptl.repl': obj(dict(id={'type': ['string', 'integer', 'null']}, ok=BOOL, value={'type': ['string', 'null']}, stdout=STR, changed=array(STR), error=diag, source=STR, bindings=array(obj(dict(name=STR, value=STR), ('name', 'value')))), ('id', 'ok')),
        'ptl.profile': obj(dict(schema={'const': 'ptl.profile/2'}, ms=integer(), tier=STR,
            hot=array(obj(dict(sym=STR, at=STR, self_pct={'type': 'number'}, total_pct={'type': 'number'}, calls=integer()), ('sym', 'at', 'self_pct', 'total_pct', 'calls'))),
            hot_lines=array(obj(dict(at=STR, src=STR, pct={'type': 'number'}), ('at', 'src', 'pct'))),
            alloc=obj(dict(bytes=integer(), top=array(obj(dict(sym=STR, bytes=integer()), ('sym', 'bytes')))), ('bytes', 'top')),
            kernels=array(obj(dict(op=STR, at=STR, ms={'type': 'number'}, gflops={'type': 'number'}), ('op', 'at', 'ms', 'gflops'))), notes=array(diag)), ('schema', 'ms', 'tier', 'hot', 'hot_lines', 'alloc', 'kernels', 'notes')),
    }

def tools():
    definitions = [
        ('ptl_spec', 'Read the Yukon spec once; optional core, builtins, ml, errors or tools section.', obj(dict(section=enum('core', 'builtins', 'ml', 'errors', 'tools'))), 'ptl.spec', True, True, False),
        ('ptl_explain', 'Explain a stable diagnostic code with checked wrong/right examples.', obj(dict(code=STR), ('code',)), 'ptl.explain', True, True, False),
        ('ptl_check', 'Check all independent problems; optionally include inferred types and shapes.', obj(dict(**PATHS, format=enum('concise', 'detailed'), max_diagnostics=integer(), types=BOOL, shapes=BOOL)), 'ptl.check', True, True, False),
        ('ptl_scope', 'Expected type and typed names in scope at FILE:LINE:COLUMN.', obj(dict(at=STR), ('at',)), 'ptl.scope', True, True, False),
        ('ptl_outline', 'List declarations with selectors, spans, signatures and content hashes.', obj(dict(file=PATH), ('file',)), 'ptl.outline', True, True, False),
        ('ptl_show', 'Show one declaration. Supply file or a path:: selector.', obj(dict(symbol=STR, file=PATH), ('symbol',)), 'ptl.show', True, True, False),
        ('ptl_edit', 'Atomic guarded symbol/text edit; rejects stale hashes and parse/check failures.', load('ptl.edit'), 'ptl.edit-result', False, False, False),
        ('ptl_fix', 'Apply verified fixes, recheck up to five passes; dry_run returns a review diff.', obj(dict(**PATHS, only=array(STR), level=enum('machine', 'maybe'), dry_run=BOOL)), 'ptl.fix', False, False, False),
        ('ptl_fmt', 'Canonical formatting; check previews changed paths without writing.', obj(dict(**PATHS, check=BOOL)), 'ptl.fmt', False, True, False),
        ('ptl_run', 'Run a file or inline code with bounded output, memory and time. User code may write files.', obj(dict(file=PATH, code=STR, input=STR, seed=integer(), timeout_s=dict(type='number', exclusiveMinimum=0, maximum=86400), tier=enum('vm', 'jit', 'interp')), oneOf=[{'required': ['file'], 'not': {'required': ['code']}}, {'required': ['code'], 'not': {'required': ['file']}}]), 'ptl.run', False, False, True),
        ('ptl_test', 'Run tests; return the summary and failures, counting passes only.', obj(dict(**PATHS, filter=STR, fail_fast=BOOL)), 'ptl.test-result', False, False, True),
        ('ptl_repl', 'Transactional in-memory named session: eval or bindings/load/export/reset. Load also needs file.', obj(dict(session=dict(type='string', minLength=1, maxLength=128), eval=STR, cmd=enum('bindings', 'load', 'export', 'reset'), file=PATH), ('session',), oneOf=[{'required': ['eval'], 'not': {'required': ['cmd']}}, {'required': ['cmd'], 'not': {'required': ['eval']}}]), 'ptl.repl', False, False, True),
        ('ptl_profile', 'Ranked hot spots and P8xx notes; reports A600 until the P10 profiler is installed.', obj(dict(file=PATH, top=integer(1)), ('file',)), 'ptl.profile', False, False, True),
    ]
    error = load('ptl.tool-error')
    result = []
    for name, description, inputs, output, readonly, idem, openworld in definitions:
        result.append(dict(name=name, description=description, inputSchema=inputs,
            outputSchema=dict(type='object', anyOf=[load(output), error]),
            annotations=dict(readOnlyHint=readonly, destructiveHint=name in ("ptl_run", "ptl_test", "ptl_repl", "ptl_profile"), idempotentHint=idem, openWorldHint=openworld)))
    return {'tools': result}

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    for name, schema in outputs().items():
        path = SCHEMAS / f'{name}-2.schema.json'
        content = json.dumps({'$schema': 'https://json-schema.org/draft/2020-12/schema', '$id': path.name, **schema}, indent=2) + '\n'
        if args.check:
            assert path.read_text() == content, f'{path} needs regeneration'
        else:
            path.write_text(content)
    content = json.dumps(tools(), indent=2, ensure_ascii=False) + '\n'
    path = ROOT / 'potato_lang/src/mcp/tools.json'
    if args.check:
        assert path.read_text() == content, f'{path} needs regeneration'
    else:
        path.write_text(content)

if __name__ == '__main__':
    main()
