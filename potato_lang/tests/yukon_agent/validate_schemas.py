#!/usr/bin/env python3
"""Validate A2's real CLI documents. Usage: python3 validate_schemas.py /path/to/potato.

Requires the development-only jsonschema package; the shipped CLI remains dependency-free.
"""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import warnings

warnings.filterwarnings("ignore", category=DeprecationWarning)
from jsonschema import Draft202012Validator, RefResolver

ROOT = Path(__file__).resolve().parents[3]
SCHEMAS = ROOT / "schemas"
BINARY = Path(sys.argv[1]).resolve()
SOURCE = 'fn f(x: int) -> int\n    return x + 1\nend\nprint(f(1))\nprint(1)\n'


def validate(name, document):
    schema = json.loads((SCHEMAS / name).read_text())
    Draft202012Validator.check_schema(schema)
    resolver = RefResolver(base_uri=SCHEMAS.as_uri() + "/", referrer=schema)
    Draft202012Validator(schema, resolver=resolver).validate(document)


with tempfile.TemporaryDirectory(prefix="potato-a2-schema-") as directory:
    directory = Path(directory)
    file = directory / "f.ptl"

    def call(args, payload=None, exit_code=0):
        process = subprocess.run([str(BINARY), *args], cwd=directory,
                                 input=None if payload is None else json.dumps(payload),
                                 capture_output=True, text=True, check=False)
        assert process.returncode == exit_code, process.stdout + process.stderr
        assert not process.stderr, process.stderr
        return json.loads(process.stdout)

    def edit(operations, require="parse", exit_code=0):
        request = {"schema": "ptl.edit/2", "file": "f.ptl", "require": require, "edits": operations}
        validate("ptl.edit-2.schema.json", request)
        result = call(["edit", "--json"], request, exit_code)
        validate("ptl.edit-result-2.schema.json", result)
        return result

    file.write_text(SOURCE)
    outline = call(["outline", "f.ptl", "--json"])
    validate("ptl.outline-2.schema.json", outline)
    shown = call(["show", "f.ptl::fn f", "--json"])
    validate("ptl.show-2.schema.json", shown)
    assert outline["items"][0]["hash"] == shown["hash"]

    operations = [
        {"replace_symbol": "fn f", "if_hash": shown["hash"],
         "with": "fn f(x: int) -> int\n    return x * 2\nend"},
        {"insert_after": "fn f", "text": "type P(x: int)"},
        {"old_text": "print(1)", "new_text": "print(2)"},
    ]
    result = edit(operations, "check")
    assert result["ok"]
    shown = call(["show", "type P", "--file", "f.ptl", "--json"])
    validate("ptl.show-2.schema.json", shown)
    assert edit([{"delete_symbol": "type P", "if_hash": shown["hash"]}])["ok"]

    rejections = [
        ("A600", [{"delete_symbol": "fn missing"}]),
        ("A601", [{"old_text": "1", "new_text": "2"}]),
        ("A602", [{"delete_symbol": "fn f", "if_hash": "000000"}]),
        ("A603", [{"replace_symbol": "fn f", "with": "fn broken("}]),
        ("A604", [{"replace_symbol": "fn f", "with": "fn f(x: int) -> int\n    return absent\nend"}]),
        ("A605", [{"delete_symbol": "fn f"}, {"delete_symbol": "fn f"}]),
        ("A606", [{"delete_symbol": "function f"}]),
    ]
    for code, operations in rejections:
        file.write_text(SOURCE)
        before = hashlib.sha256(file.read_bytes()).digest()
        result = edit(operations, "check", exit_code=3)
        assert not result["ok"] and result["diags"][0]["code"] == code, result
        assert hashlib.sha256(file.read_bytes()).digest() == before
    print("A2: four schemas, all operations, A600–A606, and SHA-256 rejection guards passed")
