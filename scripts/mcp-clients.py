#!/usr/bin/env python3
"""Opt-in A4 acceptance using actual Claude Code/Codex clients (three MCP-only tasks).

Requires authenticated clients and network access. Creates no persistent client
configuration. All fixtures, temporary configuration and logs are beneath --scratch.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import sys
sys.dont_write_bytecode = True

from mcp import Client, SMOKE

TOOLS = ['ptl_spec', 'ptl_explain', 'ptl_check', 'ptl_scope', 'ptl_outline', 'ptl_show', 'ptl_edit', 'ptl_fix', 'ptl_fmt', 'ptl_run', 'ptl_test', 'ptl_repl', 'ptl_profile']
PROMPT = '''This is an acceptance test of the opt-in PotatoLang Yukon MCP server.
Use only the potato MCP tools to inspect, edit and verify code. Do not use shell,
apply_patch, file tools, web tools, agents or skills. Work only on the three named
files below, and preserve their test blocks. Read ptl_spec once, then use
outline/show -> hash-guarded edit -> check -> test for every file. All paths are
relative to the MCP server cwd. Solve these tasks:
{tasks}
The source files already exist with placeholder implementations and embedded tests.
Call ptl_test for all three paths at the end and verify all tests pass. Report the
result briefly. Do not change any other file or configure any tool or client.
'''

def client_smoke(client, potato, base, timeout):
    directory = Path(tempfile.mkdtemp(prefix=f'a4-{client}-', dir=base))
    for file, _, source, _, _ in SMOKE:
        (directory / file).write_text(source)
    prompt = PROMPT.format(tasks='\n'.join(f'- {file}: {task}' for file, task, _, _, _ in SMOKE))
    if client == 'claude':
        config = directory / 'mcp.json'
        config.write_text(json.dumps({'mcpServers': {'potato': {'command': str(potato), 'args': ['mcp']}}}))
        command = ['claude', '-p', '--strict-mcp-config', '--mcp-config', str(config), '--tools', '',
                   '--allowedTools', ','.join('mcp__potato__' + tool for tool in TOOLS), '--permission-mode', 'dontAsk',
                   '--no-session-persistence', '--output-format', 'stream-json', '--verbose', prompt]
    else:
        # Per-invocation overrides do not edit the developer's configuration.
        command = ['codex', 'exec', '--ephemeral', '--ignore-user-config', '--skip-git-repo-check', '--json',
                   '--sandbox', 'read-only', '--disable', 'shell_tool', '--disable', 'multi_agent',
                   '-c', f'mcp_servers.potato.command={json.dumps(str(potato))}',
                   '-c', 'mcp_servers.potato.args=["mcp"]',
                   '-c', f'mcp_servers.potato.cwd={json.dumps(str(directory))}',
                   '-c', f'mcp_servers.potato.enabled_tools={json.dumps(TOOLS)}',
                   '-c', 'mcp_servers.potato.tool_timeout_sec=20',
                   '-c', 'mcp_servers.potato.required=true',
                   '-c', 'mcp_servers.potato.default_tools_approval_mode="approve"',
                   '-c', 'web_search="disabled"', prompt]
    log = directory / 'client.jsonl'
    errors = directory / 'client.stderr'
    start = time.monotonic()
    with log.open('w') as output, errors.open('w') as stderr:
        process = subprocess.Popen(command, cwd=directory, stdout=output, stderr=stderr, stdin=subprocess.DEVNULL)
        try:
            result = process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            raise RuntimeError(f'{client} deadline exceeded; logs: {directory}')
    events = [json.loads(line) for line in log.read_text().splitlines() if line.startswith('{')]
    calls = []
    for event in events:
        if client == 'claude':
            for item in event.get('message', {}).get('content', []):
                if item.get('type') == 'tool_use':
                    assert item['name'].startswith('mcp__potato__ptl_'), f'non-MCP tool: {item["name"]}'
                    calls.append(item['name'])
        else:
            item = event.get('item', {})
            if item.get('type') == 'mcp_tool_call' and event.get('type') == 'item.completed':
                assert item.get('server') == 'potato' and item.get('tool') in TOOLS, item
                calls.append(item['tool'])
            assert item.get('type') not in ('command_execution', 'file_change', 'web_search', 'collab_agent_tool_call'), f'non-MCP tool: {item}'
    if result != 0 or not calls:
        # Print only the tail of normal client diagnostics, never client configuration/auth.
        raise RuntimeError(f'{client} failed or made no MCP calls (exit {result}); logs: {directory}\n{errors.read_text()[-1500:]}')
    assert any(call.endswith('ptl_spec') for call in calls), f'{client} did not read the spec'
    assert any(call.endswith('ptl_edit') for call in calls), f'{client} did not use guarded edits'
    assert any(call.endswith('ptl_check') for call in calls), f'{client} did not check'
    assert any(call.endswith('ptl_test') for call in calls), f'{client} did not test'
    # Independently verify the resulting files using the same public MCP interface.
    c = Client(potato, directory, name=f'{client}-acceptance-verifier')
    for file, _, source, _, _ in SMOKE:
        assert (directory / file).read_text().split('test ', 1)[1] == source.split('test ', 1)[1], f'{client} altered tests'
        assert c.call('ptl_check', {'paths': [file]})['ok']
        assert c.call('ptl_test', {'paths': [file]})['summary']['ok']
    c.close()
    report = dict(client=client, ok=True, tasks=3, calls=len(calls), seconds=round(time.monotonic()-start, 2), logs=str(directory))
    print(json.dumps(report))
    return report

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--potato', type=Path, required=True)
    parser.add_argument('--scratch', type=Path, required=True)
    parser.add_argument('--client', choices=['claude', 'codex', 'both'], default='both')
    parser.add_argument('--timeout', type=float, default=300)
    args = parser.parse_args()
    args.scratch.mkdir(parents=True, exist_ok=True)
    for client in ['claude', 'codex'] if args.client == 'both' else [args.client]:
        assert shutil.which(client), f'{client} is not installed'
        client_smoke(client, args.potato.resolve(), args.scratch.resolve(), args.timeout)

if __name__ == '__main__':
    main()
