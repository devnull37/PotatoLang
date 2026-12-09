#!/usr/bin/env python3
"""Generate docs/codes.md and spec/errors.md from the single diagnostic registry.

python3 scripts/codes.py          regenerate
python3 scripts/codes.py --check  reject stale generated pages (also checked by cargo test)
Requires Python 3.11+ (stdlib tomllib); no dependencies.
"""
import argparse
from pathlib import Path
import sys
import tomllib

ROOT = Path(__file__).resolve().parent.parent

def pages():
    codes = tomllib.loads((ROOT / 'potato_lang/codes.toml').read_text())
    full = '# PotatoLang (ptl) Yukon: diagnostic codes\n\n<!-- Generated from potato_lang/codes.toml by scripts/codes.py. Do not edit. -->\n\nCodes never change meaning. `potato explain CODE [--json]` returns the same explanation.\n\n'
    short = '# PotatoLang (ptl) Yukon: error codes\n\n<!-- Generated from potato_lang/codes.toml by scripts/codes.py. Do not edit. -->\n\nOne line per code. `potato explain CODE` gives why, wrong/right examples and fix kinds.\n\n'
    groups = dict(E='syntax and names', R='runtime faults', T='types', X='tensors', W='warnings', A='agent interface', I='limits and internal', P='performance notes')
    group = None
    for code, c in codes.items():
        full += f'## {code} — {c["title"]}\n\n{c["summary"]}\n\n{c["why"]}\n\n'
        if c.get('status', 'active') != 'active':
            full += f'Status: {c["status"]}. No wrong program emits this code.\n\n'
        full += f'Wrong:\n\n```text\n{c["wrong"]}\n```\n\nRight:\n\n```text\n{c["right"]}\n```\n\n'
        full += f'Fix kinds: {", ".join(c["fix_kinds"]) or "none"}.\n\n'
        if c.get('related'): full += f'Related: {", ".join(c["related"])}.\n\n'
        if code[0] != group:
            group = code[0]
            short += f'## {group} — {groups[group]}\n\n'
        short += f'- {code} {c["summary"]}\n'
    return {'docs/codes.md': full, 'spec/errors.md': short}

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    stale = []
    for path, text in pages().items():
        dest = ROOT / path
        if args.check:
            if not dest.exists() or dest.read_text() != text: stale.append(path)
        else:
            dest.write_text(text)
    if stale:
        print('stale generated files: ' + ', '.join(stale), file=sys.stderr)
        return 1
    return 0

if __name__ == '__main__':
    sys.exit(main())
