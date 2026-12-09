#!/usr/bin/env node
// Collects REAL data from the real `potato` binary into data/facts.json.
// Nothing on screen is typed by hand: program output, error text, baked code and benchmark
// numbers all come from running the tools here.
//
//   node scripts/gather.mjs            (builds potato if missing or stale, then gathers)
//   node scripts/gather.mjs --no-bench (skips the timing runs; bench is recorded as skipped)
//
// Idempotent: every run cleans out/tmp/gather and rewrites data/facts.json from scratch.
// Environment for every potato run: POTATO_SEED=42 POTATO_NO_SLEEP=1 NO_COLOR=1 (and --seed 42
// for `potato run`, which is what seeds the interpreter).
//
// The x86-64 backend (`potato bake x.ptl --to asm`) is only counted as available when all of
// these pass: the bake works, hello.ptl assembles and links with as/ld and prints the same
// output as the interpreter, and the bench program does too. Otherwise every asm field is a
// placeholder and facts.placeholder is true.

import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '..');
const REPO = join(ROOT, '..');
const POTATO_DIR = join(REPO, 'potato_lang');
const POTATO = join(POTATO_DIR, 'target', 'release', 'potato');
const SNIPPETS = join(HERE, 'snippets');
const EXAMPLES = join(REPO, 'examples');
const TMP = join(ROOT, 'out', 'tmp', 'gather');
const FACTS = join(ROOT, 'data', 'facts.json');
const RUNS = 7; // best of 7: the fairest number on a busy shared machine
const PLACEHOLDER = '[PLACEHOLDER: x86-64 backend not available yet]';
const BENCH_PROGRAM = 'fib(27) + a 1M-step loop';

const SKIP_BENCH = process.argv.includes('--no-bench');
const CARGO_BIN = join(homedir(), '.cargo', 'bin');
const ENV = {
  ...process.env,
  PATH: `${CARGO_BIN}:${process.env.PATH ?? ''}`,
  POTATO_SEED: '42',
  POTATO_NO_SLEEP: '1',
  NO_COLOR: '1',
};

const log = (msg) => console.log(msg);
const stripAnsi = (s) => s.replace(/\x1b\[[0-9;]*m/g, '');
const firstLine = (s) => (s || '').split('\n').find((l) => l.trim()) ?? '';
const MARKERS = { rust: '// ---- your program ----', js: '// ---- your program ----', python: '# ---- your program ----' };

/**
 * Run potato with args in cwd. Returns {stdout, stderr, status} with ANSI stripped.
 * The interpreter takes its random seed from --seed (POTATO_SEED only affects baked programs),
 * so every `run` gets --seed 42 to keep potato(), potato_fact() and friends repeatable.
 */
function potato(args, cwd) {
  const full = args[0] === 'run' ? [...args, '--seed', '42'] : args;
  const res = spawnSync(POTATO, full, { cwd, env: ENV, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
  if (res.error) throw new Error(`potato ${args.join(' ')}: ${res.error.message}`);
  return { stdout: stripAnsi(res.stdout ?? ''), stderr: stripAnsi(res.stderr ?? ''), status: res.status };
}

/** Run potato and require success. */
function potatoOk(args, cwd, what) {
  const r = potato(args, cwd);
  if (r.status !== 0) throw new Error(`${what} failed (exit ${r.status}): ${firstLine(r.stderr) || firstLine(r.stdout)}`);
  return r;
}

/** Newest mtime of source files under dir (recursive). */
function newestMtime(dir) {
  let newest = 0;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, entry.name);
    if (entry.isDirectory()) newest = Math.max(newest, newestMtime(p));
    else if (/\.(rs|toml|js|py|md)$/.test(entry.name)) newest = Math.max(newest, statSync(p).mtimeMs);
  }
  return newest;
}

/** Build the release binary when it is missing or older than its sources. */
function ensureBinary() {
  const stale = !existsSync(POTATO) || newestMtime(join(POTATO_DIR, 'src')) > statSync(POTATO).mtimeMs;
  if (!stale) {
    log(`  potato binary is up to date: ${POTATO}`);
    return;
  }
  log('  building potato (cargo build --release) ...');
  const res = spawnSync('cargo', ['build', '--release'], { cwd: POTATO_DIR, env: ENV, encoding: 'utf8' });
  if (res.status !== 0) throw new Error(`cargo build failed:\n${res.stderr || res.stdout || res.error}`);
  log('  built.');
}

/** Read a snippet file without its trailing whitespace. */
function readSnippet(name) {
  return readFileSync(join(SNIPPETS, name), 'utf8').replace(/\s+$/, '');
}

/** The translated user code of a baked file: everything after the "your program" marker. */
function programPart(baked, marker) {
  const lines = baked.split('\n');
  const idx = lines.findIndex((l) => l.includes(marker));
  const body = idx === -1 ? lines : lines.slice(idx + 1);
  return body.join('\n').replace(/^\n+/, '').replace(/\s+$/, '');
}

/** The user code in asm output: from the "Your program" banner to the pantry section. */
function asmProgramPart(text) {
  const lines = text.split('\n');
  const start = lines.findIndex((l) => /^#\s+Your program\s*$/.test(l));
  if (start === -1) return programPart(text, '; ---- your program ----');
  let end = lines.findIndex((l, i) => i > start && /---- the potato pantry/.test(l));
  if (end === -1) end = lines.length;
  let body = lines.slice(start + 1, end);
  while (body.length && (/^\s*$/.test(body[0]) || /^#\s*=+\s*$/.test(body[0]))) body = body.slice(1);
  return body.join('\n').replace(/\s+$/, '');
}

/** Median of a list of numbers. */
function median(xs) {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
}

/** Run a command RUNS times (wall clock). Output must match `expected` (when given). */
function timeRuns(cmd, cmdArgs, cwd, expected) {
  const runs = [];
  let stdout = null;
  let ok = true;
  let failure = null;
  for (let i = 0; i < RUNS; i++) {
    const t0 = performance.now();
    const res = spawnSync(cmd, cmdArgs, { cwd, env: ENV, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
    const ms = performance.now() - t0;
    if (res.error) throw new Error(`${cmd}: ${res.error.message}`);
    if (res.status !== 0) {
      failure = `exit ${res.status}: ${firstLine(res.stderr) || firstLine(res.stdout)}`;
      ok = false;
      break;
    }
    runs.push(Math.round(ms));
    if (stdout === null) stdout = res.stdout;
    else if (res.stdout !== stdout) ok = false;
  }
  if (expected !== undefined && stdout !== null && stdout !== expected) ok = false;
  return { runs, best: runs.length ? Math.min(...runs) : null, stdout, ok, failure };
}

/** Growing-potato frames: art blocks after each "--- Day N ---" header, up to a blank line. */
function growFrames(out) {
  const lines = out.split('\n').map((l) => l.replace(/\s+$/, ''));
  const header = /^--- Day (\d+) ---$/;
  const first = lines.findIndex((l) => header.test(l));
  const seedEnd = first === -1 ? lines.length : first;
  const seed = [];
  for (let i = 1; i < seedEnd && lines[i] !== ''; i++) seed.push(lines[i]); // line 0 is the caption
  const frames = [seed.join('\n')];
  const days = [0];
  let i = first;
  while (i !== -1 && i < lines.length) {
    const m = header.exec(lines[i]);
    if (!m) {
      i++;
      continue;
    }
    const art = [];
    let j = i + 1;
    while (j < lines.length && lines[j] !== '') {
      art.push(lines[j]);
      j++;
    }
    frames.push(art.join('\n'));
    days.push(Number(m[1]));
    i = j;
  }
  return { frames, days };
}

/** `potato examples` lines look like "  name      description". */
function parseExamples(out) {
  const items = [];
  for (const line of out.split('\n')) {
    const m = /^ {2}(\S+)\s{2,}(.+)$/.exec(line);
    if (m) items.push({ name: m[1], description: m[2].trim() });
  }
  return items;
}

/** Assemble and link GNU as Intel-syntax asm text into an executable. Throws on failure. */
function assembleAndLink(asmText, name) {
  const s = join(TMP, `${name}.s`);
  const o = join(TMP, `${name}.o`);
  const exe = join(TMP, name);
  writeFileSync(s, asmText);
  const as = spawnSync('as', [s, '-o', o], { encoding: 'utf8', env: ENV });
  if (as.status !== 0) throw new Error(`as on ${name}.s: ${firstLine(as.stderr)}`);
  const ld = spawnSync('ld', ['-z', 'noseparate-code', '--gc-sections', '-s', '-e', '_start', o, '-o', exe], { encoding: 'utf8', env: ENV });
  if (ld.status !== 0) throw new Error(`ld on ${name}.o: ${firstLine(ld.stderr)}`);
  return exe;
}

/**
 * Work out whether the x86-64 backend is usable. Returns:
 *   bakeOk     true when `potato bake bench.ptl --to asm` works: the asm text is real, and
 *              asmFull / asmProgram / asmLines are kept.
 *   available  true only when hello assembles, links and matches the interpreter, the bench
 *              program does too (checked in runBench). Binary size and timings need this.
 * Everything that needs `available` is a placeholder otherwise.
 */
function detectAsm(helloExpected) {
  const out = { bakeOk: false, available: false, note: '', asmFull: null, asmProgram: null, asmLines: null, exeCli: null, binaryBytes: null, benchExe: null };
  try {
    // The same source as the other bake fields (bake.ptl) is shown; bench.ptl is checked below.
    const probe = potato(['bake', 'bake.ptl', '--to', 'asm', '--stdout'], SNIPPETS);
    if (probe.status !== 0 || probe.stdout.trim() === '') {
      out.note = `potato bake --to asm exits ${probe.status}: ${firstLine(probe.stderr) || 'no output'}`;
      return out;
    }
    out.bakeOk = true;
    out.asmFull = probe.stdout.replace(/\s+$/, '');
    out.asmProgram = asmProgramPart(probe.stdout);
    out.asmLines = out.asmFull.split('\n').length;
    // Hello: assemble, link, run, compare with the interpreter.
    const helloAsm = potatoOk(['bake', 'hello.ptl', '--to', 'asm', '--stdout'], SNIPPETS, 'bake hello.ptl --to asm').stdout;
    const helloExe = assembleAndLink(helloAsm, 'hello_asm');
    const helloRun = spawnSync(helloExe, [], { encoding: 'utf8', env: ENV, cwd: TMP });
    if (helloRun.status !== 0 || helloRun.stdout !== helloExpected) {
      out.note = `hello binary does not match the interpreter (exit ${helloRun.status}: ${firstLine(helloRun.stderr) || firstLine(helloRun.stdout)})`;
      return out;
    }
    out.binaryBytes = statSync(helloExe).size;
    // The real CLI output for `potato bake hello.ptl --to exe`, run in the scratch folder.
    copyFileSync(join(SNIPPETS, 'hello.ptl'), join(TMP, 'hello.ptl'));
    const exe = potato(['bake', 'hello.ptl', '--to', 'exe'], TMP);
    out.exeCli = exe.status === 0 ? (exe.stdout + exe.stderr).trim() : null;
    // Bench program: assemble now, time it in runBench.
    const benchAsm = potatoOk(['bake', 'bench.ptl', '--to', 'asm', '--stdout'], SNIPPETS, 'bake bench.ptl --to asm').stdout;
    out.benchExe = assembleAndLink(benchAsm, 'bench_asm');
    out.available = true;
    out.note = 'hello and bench verified against the interpreter';
    return out;
  } catch (err) {
    out.available = false;
    out.note = `asm backend present but not usable: ${firstLine(err.message)}`;
    return out;
  }
}

function fmtRow(cells, widths) {
  return cells.map((c, i) => String(c ?? '').padEnd(widths[i])).join('  ');
}

function printTable(title, header, rows) {
  const all = [header, ...rows];
  const widths = header.map((_, i) => Math.max(...all.map((r) => String(r[i] ?? '').length)));
  log(`\n${title}`);
  log(fmtRow(header, widths));
  log(widths.map((w) => '-'.repeat(w)).join('  '));
  for (const r of rows) log(fmtRow(r, widths));
}

// ---- main -----------------------------------------------------------------------------

function main() {
  const t0 = performance.now();
  log('gather: PotatoLang launch video facts');
  log(`potato: ${POTATO}`);
  ensureBinary();

  rmSync(TMP, { recursive: true, force: true });
  mkdirSync(TMP, { recursive: true });

  const vOut = potato(['--version'], ROOT).stdout;
  const vm = /PotatoLang\s+([\d.]+)\s+"([^"]+)"/.exec(vOut);
  if (!vm) throw new Error(`could not read the version from: ${vOut}`);
  const [, version, codename] = vm;
  log(`version: ${version} "${codename}"`);

  // Snippets.
  const helloCode = readSnippet('hello.ptl');
  const hello = potatoOk(['run', 'hello.ptl'], SNIPPETS, 'hello.ptl');

  const englishCode = readSnippet('english.ptl');
  const english = potatoOk(['run', 'english.ptl'], SNIPPETS, 'english.ptl');

  // The error program runs under its own file name, so the message says farm.ptl.
  const errorCode = readSnippet('farm.ptl');
  const errorRun = potato(['run', 'farm.ptl'], SNIPPETS);
  if (errorRun.status === 0 || !errorRun.stderr.includes('Potato problem')) {
    throw new Error(`farm.ptl should fail with a potato problem (exit ${errorRun.status})`);
  }
  const fixedCode = readSnippet('farm_fixed.ptl');
  const fixedRun = potatoOk(['run', 'farm_fixed.ptl'], SNIPPETS, 'farm_fixed.ptl');

  const bakeSource = readSnippet('bake.ptl');
  potatoOk(['run', 'bake.ptl'], SNIPPETS, 'bake.ptl');
  const bakeOut = {};
  for (const target of ['rust', 'js', 'python']) {
    const r = potatoOk(['bake', 'bake.ptl', '--to', target, '--stdout'], SNIPPETS, `bake --to ${target}`);
    bakeOut[target] = { program: programPart(r.stdout, MARKERS[target]), full: r.stdout };
  }

  const drawCode = readSnippet('draw.ptl');
  const drawRun = potatoOk(['run', 'draw.ptl'], SNIPPETS, 'draw.ptl');
  const fact = potatoOk(['run', 'fact.ptl'], SNIPPETS, 'fact.ptl');

  // Growing potato: the real example, split into frames.
  const grow = potatoOk(['run', 'growing_potato.ptl'], EXAMPLES, 'growing_potato.ptl');
  const { frames: growFramesList, days: growDays } = growFrames(grow.stdout);

  // Examples in the sack.
  const exItems = parseExamples(potatoOk(['examples'], ROOT, 'potato examples').stdout);
  if (exItems.length === 0) throw new Error('could not parse `potato examples`');

  // x86-64 backend.
  const asm = detectAsm(hello.stdout);
  log(`  asm: ${asm.available ? 'available' : 'placeholder'} (${asm.note})`);

  // Benchmarks (may downgrade asm.available if the asm bench output is wrong).
  const bench = SKIP_BENCH ? skippedBench(asm) : runBench(asm);
  if (SKIP_BENCH && asm.available) asm.note = `${asm.note}; bench skipped`;
  const asmText = (value) => (asm.bakeOk ? value : PLACEHOLDER);
  const exeLine = asm.available && asm.exeCli ? asm.exeCli : PLACEHOLDER;

  const facts = {
    version,
    codename,
    generated_by: 'scripts/gather.mjs',
    snippets: {
      hello: { code: helloCode, output: hello.stdout },
      english: { code: englishCode, output: english.stdout },
      error: {
        code: errorCode,
        stderr: errorRun.stderr,
        exit_code: errorRun.status,
        file: 'farm.ptl',
        fixed_code: fixedCode,
        fixed_output: fixedRun.stdout,
      },
      bake: {
        source: bakeSource,
        rust: bakeOut.rust.program,
        js: bakeOut.js.program,
        python: bakeOut.python.program,
        asm: asmText(asm.asmProgram),
        asm_full: asmText(asm.asmFull),
        exe_cli_output: exeLine,
        rust_full: bakeOut.rust.full,
        js_full: bakeOut.js.full,
        python_full: bakeOut.python.full,
      },
      draw_potato: { code: drawCode, output: drawRun.stdout.replace(/\n$/, '') },
      grow_frames: growFramesList,
      grow_days: growDays,
    },
    asm: {
      available: asm.available,
      placeholder: !asm.available,
      binary_bytes: asm.available ? asm.binaryBytes : null,
      lines: asm.bakeOk ? asm.asmLines : null,
      note: asm.note,
    },
    bench,
    examples: {
      count: exItems.length,
      names: exItems.map((e) => e.name),
      items: exItems,
    },
    facts: {
      potato_fact: fact.stdout.trim(),
    },
    placeholder: !asm.available,
  };

  mkdirSync(dirname(FACTS), { recursive: true });
  writeFileSync(FACTS, JSON.stringify(facts, null, 2) + '\n');

  printSummary(facts);
  log(`\nwrote ${FACTS} in ${((performance.now() - t0) / 1000).toFixed(1)} s`);
  if (facts.placeholder) log('NOTE: placeholder:true (x86-64 backend not usable yet). Re-run gather once it is.');
}

function skippedBench(asm) {
  return {
    skipped: true,
    program: BENCH_PROGRAM,
    program_file: 'scripts/snippets/bench.ptl',
    results: [],
    speedup: null,
    placeholder: !asm.available,
  };
}

function runBench(asm) {
  const interp = timeRuns(POTATO, ['run', 'bench.ptl'], SNIPPETS);
  if (interp.failure) throw new Error(`interpreter bench failed: ${interp.failure}`);
  const expected = interp.stdout;
  const results = [{ name: 'Interpreter', backend: 'potato run', ms: interp.best, runs: interp.runs, output_ok: interp.ok }];

  // Python: bake, then run with python3 (not compiled, so nothing to exclude).
  const pyPath = join(TMP, 'bench.py');
  writeFileSync(pyPath, potatoOk(['bake', 'bench.ptl', '--to', 'python', '--stdout'], SNIPPETS, 'bake bench to python').stdout);
  const py = timeRuns('python3', [pyPath], TMP, expected);
  if (py.failure) throw new Error(`python bench failed: ${py.failure}`);
  results.push({ name: 'Python', backend: 'potato bake --to python, python3', ms: py.best, runs: py.runs, output_ok: py.ok });

  // JavaScript: saved as .cjs because the launch-video package is an ES module.
  const jsPath = join(TMP, 'bench.cjs');
  writeFileSync(jsPath, potatoOk(['bake', 'bench.ptl', '--to', 'js', '--stdout'], SNIPPETS, 'bake bench to js').stdout);
  const js = timeRuns(process.execPath, [jsPath], TMP, expected);
  if (js.failure) throw new Error(`javascript bench failed: ${js.failure}`);
  results.push({ name: 'JavaScript', backend: 'potato bake --to js, node', ms: js.best, runs: js.runs, output_ok: js.ok });

  // Rust: rustc -O (compile time is measured but not counted), then time the binary.
  const rsPath = join(TMP, 'bench.rs');
  const rsBin = join(TMP, 'bench_rust');
  writeFileSync(rsPath, potatoOk(['bake', 'bench.ptl', '--to', 'rust', '--stdout'], SNIPPETS, 'bake bench to rust').stdout);
  const c0 = performance.now();
  const rc = spawnSync('rustc', ['-O', rsPath, '-o', rsBin], { encoding: 'utf8', env: ENV, cwd: TMP });
  const rustCompileMs = Math.round(performance.now() - c0);
  if (rc.status !== 0) throw new Error(`rustc failed: ${firstLine(rc.stderr)}`);
  const rust = timeRuns(rsBin, [], TMP, expected);
  if (rust.failure) throw new Error(`rust bench failed: ${rust.failure}`);
  results.push({ name: 'Rust', backend: 'potato bake --to rust, rustc -O', ms: rust.best, runs: rust.runs, output_ok: rust.ok, compile_ms_not_counted: rustCompileMs });

  // x86-64 ASM: only when the backend passed every check so far.
  let asmAvailable = asm.available;
  let asmNote = asm.note;
  let asmResult = null;
  if (asmAvailable) {
    const t = timeRuns(asm.benchExe, [], TMP, expected);
    if (t.failure || !t.ok) {
      asmAvailable = false;
      asmNote = `bench program failed on the x86-64 backend: ${t.failure ?? 'output differs from the interpreter'}`;
    } else {
      asmResult = t;
    }
  }
  if (asmResult) {
    results.push({ name: 'x86-64 ASM', backend: 'potato bake --to asm, as + ld', ms: asmResult.best, runs: asmResult.runs, output_ok: asmResult.ok });
  } else {
    results.push({ name: 'x86-64 ASM', backend: 'potato bake --to asm, as + ld', ms: null, runs: [], output_ok: null, placeholder: true });
  }

  // Fill in the asm flags if the bench check changed the verdict.
  if (!asmAvailable && asm.available) {
    asm.available = false;
    asm.note = asmNote;
  }

  const speedups = {};
  for (const r of results) if (r.ms) speedups[r.name] = Math.round((interp.best / r.ms) * 10) / 10;
  const speedup = asmResult ? speedups['x86-64 ASM'] : null;

  return {
    program: BENCH_PROGRAM,
    program_file: 'scripts/snippets/bench.ptl',
    runs_per_backend: RUNS,
    statistic: 'best wall-clock ms of the whole process over the runs (startup included, rustc compile excluded)',
    output: expected.replace(/\n$/, ''),
    outputs_match: results.every((r) => r.output_ok !== false),
    results,
    speedup,
    speedups,
    placeholder: !asmAvailable,
  };
}

function printSummary(facts) {
  const s = facts.snippets;
  const lines = (t) => t.split('\n').length;
  printTable(
    'snippets',
    ['snippet', 'lines', 'result'],
    [
      ['hello', lines(s.hello.code), JSON.stringify(s.hello.output.trim())],
      ['english', lines(s.english.code), `${lines(s.english.output.trim())} output lines`],
      ['error (farm.ptl)', lines(s.error.code), `exit ${s.error.exit_code}: ${firstLine(s.error.stderr)}`],
      ['error fixed', lines(s.error.fixed_code), JSON.stringify(s.error.fixed_output.trim())],
      ['bake source', lines(s.bake.source), `program lines rust ${lines(s.bake.rust)} js ${lines(s.bake.js)} python ${lines(s.bake.python)}`],
      ['asm (bake.ptl)', facts.asm.lines ?? 0, facts.asm.available ? `${facts.asm.binary_bytes} byte hello binary` : `placeholder numbers: ${facts.asm.note}`],
      ['draw potato', lines(s.draw_potato.output), 'ASCII art'],
      ['grow frames', s.grow_frames.length, `days ${s.grow_days.join(',')}`],
    ]
  );
  printTable(`examples (${facts.examples.count})`, ['names'], [[facts.examples.names.join(' ')]]);
  if (facts.bench.results.length) {
    printTable(
      `bench: ${facts.bench.program}, best of ${facts.bench.runs_per_backend} runs`,
      ['backend', 'ms', 'runs', 'output ok', 'vs interpreter'],
      facts.bench.results.map((r) => [
        r.name,
        r.ms ?? 'placeholder',
        r.runs.join(' '),
        r.output_ok === null || r.output_ok === undefined ? '-' : String(r.output_ok),
        facts.bench.speedups[r.name] ? `${facts.bench.speedups[r.name]}x` : '-',
      ])
    );
    log(`bench.speedup (ASM vs interpreter): ${facts.bench.speedup ?? 'null (placeholder)'}`);
  }
  log(`facts.placeholder: ${facts.placeholder}`);
}

try {
  main();
} catch (err) {
  console.error(`gather failed: ${err.message}`);
  process.exit(1);
}
