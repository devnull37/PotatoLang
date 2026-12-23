"""How long from a saved file to the test result: `blood test` and `potato verify` on the same work.

    python3 bench/compare/edit_loop.py --blood blood --potato target/release/potato

It writes the same two small projects in Blood and in Python to a temporary folder: one with 4 tests
(two of them property tests), one with 301 tests of 301 functions. Then it changes one function and
runs the tests again, in turns, so that both tools see the same load. Both reuse the results of tests
whose code did not change; the third row is `potato verify --no-cache`, which runs every test and looks
for the proofs again each time. Both programs are tiny: this measures the tools, not the speed of the code that they make (Blood makes native code, which is faster).
Blood needs Clang (`BLOOD_CC`). CPU time is that of the process and its children."""
import argparse
import os
import platform
import re
import resource
import statistics
import subprocess
import tempfile
import time

BLOOD = '''namespace pages

pub fn page_count(rows: u64) -> u64 { (rows + 24) / 25 }

pub fn clamp_page(page: u64, rows: u64) -> u64 {
    let last = page_count(rows)
    if page > last { last } else { page }
}

pub fn label(page: u64, rows: u64) -> str {
    let last = page_count(rows)
    "page $page of $last v0"
}

pub fn main() needs { std.sys.Stdio } fails { std.sys.IoError } {
    std.sys.Stdio.write_out("${label(3, 535)}\\n")?
}

test "counts" {
    assert page_count(0) == 0
    assert page_count(25) == 1
    assert page_count(26) == 2
}

test "label starts with the page" {
    assert label(3, 535).starts_with("page 3 of 22")
}

test "all rows fit on the pages" (seed: u64, mut random: std.Tape) {
    let rows = random.pick(1000)
    assert page_count(rows) * 25 >= rows
}

test "a clamped page exists" (seed: u64, mut random: std.Tape) {
    let rows = random.pick(1000)
    let page = random.pick(100)
    assert clamp_page(page, rows) <= page_count(rows)
}
'''
PYTHON = '''from typing import Annotated

type Rows = Annotated[int, range(1000)]
type Page = Annotated[int, range(100)]


def page_count(rows: int) -> int:
    return (rows + 24) // 25


def clamp_page(page: int, rows: int) -> int:
    return min(page, page_count(rows))


def label(page: int, rows: int) -> str:
    return f"page {page} of {page_count(rows)} v0"


def test_counts():
    assert page_count(0) == 0
    assert page_count(25) == 1
    assert page_count(26) == 2


def test_label():
    assert label(3, 535).startswith("page 3 of 22")


def prop_all_rows_fit(rows: Rows):
    assert page_count(rows) * 25 >= rows


def prop_clamped_page_exists(page: Page, rows: Rows):
    assert clamp_page(page, rows) <= page_count(rows)


if __name__ == "__main__":
    print(label(3, 535))
'''


def many(count):
    """`count` functions with a test each, in both languages."""
    blood, python = 'namespace many\n\n', ''
    for i in range(count):
        k, c = i % 13 + 1, i % 9 + 1
        blood += f'''pub fn step{i}(x: u64) -> u64 {{
    let y = x * {k} + {i}
    if y % 2 == 0 {{ y / 2 + {c} }} else {{ y * 3 + {c} }}
}}

test "step {i}" {{
    assert step{i}(10) > 0
    assert step{i}(11) != step{i}(12)
}}

'''
        python += f'''def step{i}(x: int) -> int:
    y = x * {k} + {i}
    return y // 2 + {c} if y % 2 == 0 else y * 3 + {c}


def test_step{i}():
    assert step{i}(10) > 0
    assert step{i}(11) != step{i}(12)


'''
    blood += '''pub fn label() -> str { "x v0" }

test "the label" { assert label().len() > 1 }

pub fn main() needs { std.sys.Stdio } fails { std.sys.IoError } {
    std.sys.Stdio.write_out("${label()}\\n")?
}
'''
    python += 'def label():\n    return "x v0"\n\n\ndef test_label():\n    assert len(label()) > 1\n'
    return blood, python


def run(command, folder, wanted):
    before, start = resource.getrusage(resource.RUSAGE_CHILDREN), time.perf_counter()
    done = subprocess.run(command, cwd=folder, capture_output=True, text=True)
    wall, after = time.perf_counter() - start, resource.getrusage(resource.RUSAGE_CHILDREN)
    text = done.stdout + done.stderr
    if done.returncode or wanted not in text:
        raise SystemExit(f'{command}: exit code {done.returncode}\n{text[-2000:]}')
    return wall * 1e3, (after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime) * 1e3


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument('--blood', default='blood', help='`none`: only PotatoLang')
    args.add_argument('--potato', default='potato')
    args.add_argument('--rounds', type=int, default=9)
    args.add_argument('--functions', type=int, default=300)
    args = args.parse_args()
    with_blood = args.blood != 'none'
    version = subprocess.run([args.blood, '--version'], capture_output=True, text=True).stdout.strip() if with_blood else 'no Blood'
    cores = os.cpu_count()
    print(f'{version}; {platform.system()} {platform.machine()}, {cores} threads, load {os.getloadavg()[0]:.0f}')
    print(f'{"":37}{"wall ms: first":>15}{"min":>8}{"median":>8}   {"cpu ms: first":>15}{"min":>8}{"median":>8}')
    with tempfile.TemporaryDirectory() as root:
        os.environ['POTATO_CACHE_DIR'] = os.path.join(root, 'cache')
        for name, (blood, python) in (('pages', (BLOOD, PYTHON)), ('many', many(args.functions))):
            folder = os.path.join(root, name)
            os.makedirs(folder)
            with open(os.path.join(folder, 'package.blood'), 'w') as f:
                f.write('Package {\n    name: "%s"\n    version: "0.1.0"\n    entry: "%s.main"\n}\n' % (name, name))
            tests = blood.count('\ntest "')
            seen = {'blood test': [], 'potato verify': [], 'potato, no cache': []}
            for turn in range(args.rounds + 1):
                for file, text in (('main.blood', blood), (name + '.py', python)):
                    with open(os.path.join(folder, file), 'w') as f:
                        f.write(re.sub(r' v0"', f' v{turn + 1}"', text))
                if with_blood:
                    seen['blood test'].append(run([args.blood, 'test'], folder, f'passed={tests} '))
                verify = [args.potato, 'verify', name + '.py']
                seen['potato verify'].append(run(verify, folder, f'{tests} passed'))
                seen['potato, no cache'].append(run([*verify, '--no-cache'], folder, f'{tests} passed'))
            for tool, times in seen.items():
                if not times:
                    continue
                cells = ''
                for part, width in ((0, 15), (1, 18)):
                    first, *rest = [t[part] for t in times]
                    cells += f'{first:{width}.0f}{min(rest):8.0f}{statistics.median(rest):8.0f}'
                print(f'{tests:4} tests, one edit, {tool:16}{cells}', flush=True)


if __name__ == '__main__':
    main()
