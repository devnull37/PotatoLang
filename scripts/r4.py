#!/usr/bin/env python3
"""Validate R4 golden NDJSON and JSON Schemas against a built potato CLI."""
import argparse
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "potato_lang/tests/r4"


def normalized(text):
    result = []
    for line in text.splitlines():
        event = json.loads(line)
        if "ms" in event:
            event["ms"] = 0
        result.append(event)
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--potato", default=str(ROOT / "potato_lang/target/release/potato"))
    args = parser.parse_args()
    binary = str(pathlib.Path(args.potato).resolve())
    try:
        import jsonschema
        from referencing import Registry, Resource
    except ImportError:
        sys.exit("jsonschema is required for the acceptance validator")
    schemas = {p.name: json.loads(p.read_text()) for p in (ROOT / "schemas").glob("*.schema.json")}
    registry = Registry().with_resources((name, Resource.from_contents(schema)) for name, schema in schemas.items())
    validator = jsonschema.Draft202012Validator(schemas["ptl.test-2.schema.json"], registry=registry)
    pairs = sorted(FIXTURES.glob("case*.ptl"))
    assert len(pairs) == 30
    for path in pairs:
        run = subprocess.run([binary, "test", path.name, "--json"], cwd=FIXTURES, capture_output=True, text=True, timeout=10)
        assert not run.stderr, (path.name, run.stderr)
        actual = normalized(run.stdout)
        expected = normalized(path.with_suffix(".ndjson").read_text())
        assert actual == expected, path.name
        for event in actual:
            validator.validate(event)
        assert run.returncode == (0 if actual[-1]["ok"] else 1), path.name
    print("R4: 30 golden NDJSON files match and validate against ptl.test/2")


if __name__ == "__main__":
    main()
