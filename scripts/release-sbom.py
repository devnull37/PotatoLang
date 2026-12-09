#!/usr/bin/env python3
"""Create a compact dependency SBOM from Cargo's resolved package graph."""
import json
import re
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: release-sbom.py TAG OUTPUT.json")
    tag, output = sys.argv[1], Path(sys.argv[2])
    if not re.fullmatch(r"v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", tag):
        raise SystemExit(f"not a SemVer release tag: {tag}")

    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1",
        "--manifest-path", str(ROOT / "potato_lang/Cargo.toml"),
    ], cwd=ROOT, text=True))
    root = next((p for p in metadata["packages"] if p["name"] == "potatolang"), None)
    if root is None:
        raise SystemExit("potatolang package missing from cargo metadata")
    if tag[1:] != root["version"]:
        raise SystemExit(f"tag {tag} does not match potatolang version {root['version']}")

    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    components = []
    for package in sorted(metadata["packages"], key=lambda p: (p["name"].lower(), p["version"], p["id"])):
        component = {
            "id": package["id"],
            "name": package["name"],
            "version": package["version"],
            "source": package.get("source"),
            "license": package.get("license"),
        }
        if package.get("checksum"):
            component["checksum"] = package["checksum"]
        components.append(component)

    result = {
        "schema": "ptl.cargo-metadata-sbom/1",
        "generatedAt": datetime.now(timezone.utc).isoformat(),
        "release": tag,
        "application": {"name": root["name"], "version": root["version"]},
        "releaseTargets": [
            "x86_64-unknown-linux-gnu",
            "x86_64-unknown-linux-musl",
            "aarch64-unknown-linux-gnu",
            "x86_64-apple-darwin",
            "aarch64-apple-darwin",
            "x86_64-pc-windows-msvc",
        ],
        "cargoMetadataFormatVersion": metadata.get("version"),
        "packages": components,
        "dependencies": [
            {"package": package_id, "dependsOn": sorted(dependency["pkg"] for dependency in node["deps"])}
            for package_id, node in sorted(nodes.items())
        ],
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(result, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"wrote {output} ({len(components)} packages)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
