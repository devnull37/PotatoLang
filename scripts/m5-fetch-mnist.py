#!/usr/bin/env python3
"""Fetch and verify real MNIST IDX files for the M5 acceptance example (stdlib only)."""
import argparse
import gzip
import hashlib
import pathlib
import urllib.request

FILES = {
    "train-images-idx3-ubyte": "f68b3c2dcbeaaa9fbdd348bbdeb94873",
    "train-labels-idx1-ubyte": "d53e105ee54ea40749a09fcbcd1e9432",
    "t10k-images-idx3-ubyte": "9fb629c4189551a2d022fa330f9573f3",
    "t10k-labels-idx1-ubyte": "ec29112dd5afa0611ce80d1b7f02629c",
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=pathlib.Path)
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    for name, digest in FILES.items():
        blob = urllib.request.urlopen(
            "https://ossci-datasets.s3.amazonaws.com/mnist/" + name + ".gz", timeout=60
        ).read()
        if hashlib.md5(blob).hexdigest() != digest:
            raise SystemExit("MNIST compressed checksum mismatch: " + name)
        data = gzip.decompress(blob)
        output = args.directory / name
        temporary = output.with_suffix(".m5-tmp")
        temporary.write_bytes(data)
        temporary.replace(output)
        print(name, len(data), hashlib.sha256(data).hexdigest())


if __name__ == "__main__":
    main()
