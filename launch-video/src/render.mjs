#!/usr/bin/env node
// Full render. Splits the frame range into contiguous chunks, renders them in parallel worker
// processes (src/render-worker.mjs) into out/segments/seg-N.mp4, joins them with the concat
// demuxer (stream copy), then muxes out/soundtrack.wav when it exists.
//
//   node src/render.mjs [--from 0] [--to 72] [--workers 4] [--scale 1]
//                       [--out out/potatolang-launch.mp4] [--soundtrack out/soundtrack.wav]
//                       [--no-audio] [--keep]
//
//   --from/--to   seconds on the global timeline (default 0 and 72). Frames: round(s * 60).
//   --workers     parallel render processes, 1..4 (default 4, the machine limit for this project)
//   --scale       output scale of the 1920x1080 frame (0.5 gives 960x540, for quick tests)
//   --soundtrack  the WAV to mux (default out/soundtrack.wav; muxed only when the file exists)
//   --no-audio    video only, even when the soundtrack exists
//   --keep        keep out/segments after the join
//
// Output: H.264 High, yuv420p, CRF 18, 60 fps, +faststart. Audio (when muxed): AAC 48 kHz
// stereo 192k, trimmed to the same --from/--to range, -shortest.

import { spawnSync, fork } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { cpus } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { ROOT } from './data.js';
import { W, H, FPS, DURATION, TOTAL_FRAMES } from './engine/timeline.js';

const HERE = dirname(fileURLToPath(import.meta.url));
const MAX_WORKERS = 4;

function parseArgs(argv) {
  const a = {
    from: 0,
    to: DURATION,
    workers: MAX_WORKERS,
    scale: 1,
    out: join(ROOT, 'out', 'potatolang-launch.mp4'),
    soundtrack: join(ROOT, 'out', 'soundtrack.wav'),
    audio: true,
    keep: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const k = argv[i];
    const next = () => {
      const v = argv[++i];
      if (v === undefined) throw new Error(`${k} needs a value`);
      return v;
    };
    if (k === '--from') a.from = Number(next());
    else if (k === '--to') a.to = Number(next());
    else if (k === '--workers') a.workers = Number(next());
    else if (k === '--scale') a.scale = Number(next());
    else if (k === '--out') a.out = resolve(next());
    else if (k === '--soundtrack') a.soundtrack = resolve(next());
    else if (k === '--no-audio') a.audio = false;
    else if (k === '--keep') a.keep = true;
    else if (k === '-h' || k === '--help') {
      console.log('usage: node src/render.mjs [--from 0] [--to 72] [--workers 4] [--scale 1] [--out FILE] [--no-audio] [--keep]');
      process.exit(0);
    } else throw new Error(`unknown option ${k}`);
  }
  if (!(a.from >= 0 && a.to <= DURATION && a.to > a.from)) throw new Error(`need 0 <= --from < --to <= ${DURATION}`);
  if (!(a.scale > 0 && a.scale <= 1)) throw new Error('--scale must be in (0, 1]');
  if (a.workers > MAX_WORKERS) {
    console.log(`note: --workers ${a.workers} is above the project limit of ${MAX_WORKERS}; using ${MAX_WORKERS}`);
    a.workers = MAX_WORKERS;
  }
  a.workers = Math.max(1, Math.floor(a.workers));
  return a;
}

const fmtSec = (s) => {
  const m = Math.floor(s / 60);
  return `${m}m${String(Math.round(s % 60)).padStart(2, '0')}s`;
};

function ffprobeSummary(file) {
  const r = spawnSync('ffprobe', ['-v', 'error', '-show_entries', 'format=duration,size:stream=codec_name,profile,pix_fmt,width,height,r_frame_rate,sample_rate,channels', '-of', 'json', file], { encoding: 'utf8' });
  if (r.status !== 0) return { error: r.stderr };
  return JSON.parse(r.stdout);
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const f0 = Math.round(args.from * FPS);
  const f1 = Math.round(args.to * FPS);
  const total = f1 - f0;
  const segDir = join(ROOT, 'out', 'segments');
  const tmpDir = join(ROOT, 'out', 'tmp');
  mkdirSync(join(ROOT, 'out'), { recursive: true });
  rmSync(segDir, { recursive: true, force: true });
  mkdirSync(segDir, { recursive: true });
  mkdirSync(tmpDir, { recursive: true });
  mkdirSync(dirname(args.out), { recursive: true });
  if (!existsSync(join(ROOT, 'data', 'facts.json'))) throw new Error('data/facts.json is missing. Run: node scripts/gather.mjs');

  const workers = Math.min(args.workers, total);
  const threads = Math.max(1, Math.floor(cpus().length / workers));
  console.log(`render: frames ${f0}..${f1 - 1} (${total} frames, ${(total / FPS).toFixed(3)} s) at ${Math.round(W * args.scale)}x${Math.round(H * args.scale)}, ${workers} worker(s), x264 threads ${threads}`);

  // Contiguous chunks, sizes differ by at most one frame.
  const jobs = [];
  for (let k = 0; k < workers; k++) {
    const from = f0 + Math.floor((total * k) / workers);
    const to = f0 + Math.floor((total * (k + 1)) / workers);
    jobs.push({ type: 'job', index: k, from, to, scale: args.scale, threads, outFile: join(segDir, `seg-${k}.mp4`) });
  }

  const started = Date.now();
  const done = new Array(workers).fill(0);
  let lastPrint = 0;
  const tty = Boolean(process.stdout.isTTY);
  const report = (force = false) => {
    const now = Date.now();
    if (!force && now - lastPrint < (tty ? 1000 : 5000)) return;
    lastPrint = now;
    const n = done.reduce((x, y) => x + y, 0);
    const secs = (now - started) / 1000;
    const rate = n / Math.max(secs, 1e-6);
    const eta = rate > 0 ? (total - n) / rate : 0;
    const line = `rendered ${n}/${total} frames  ${rate.toFixed(1)} frames/s  elapsed ${fmtSec(secs)}  eta ${fmtSec(eta)}`;
    // A terminal gets one line that updates in place; a log gets a plain line every 5 s.
    process.stdout.write(tty ? `\r${line}   ` : `${line}\n`);
  };

  const segments = await Promise.all(
    jobs.map(
      (job) =>
        new Promise((resolvePromise, reject) => {
          const child = fork(join(HERE, 'render-worker.mjs'), [], { stdio: ['ignore', 'inherit', 'inherit', 'ipc'] });
          let finished = false;
          child.on('message', (msg) => {
            if (msg.type === 'progress') {
              done[job.index] = msg.done;
              report();
            } else if (msg.type === 'done') {
              done[job.index] = msg.frames;
              finished = true;
              resolvePromise({ file: job.outFile, frames: msg.frames, ms: msg.ms, index: job.index });
            } else if (msg.type === 'error') {
              reject(new Error(`worker ${job.index}: ${msg.message}`));
            }
          });
          child.on('exit', (code) => {
            if (!finished) reject(new Error(`worker ${job.index} exited with code ${code} before finishing`));
          });
          child.send(job);
        })
    )
  );
  report(true);
  process.stdout.write('\n');
  const renderSecs = (Date.now() - started) / 1000;
  const frames = segments.reduce((n, s) => n + s.frames, 0);
  if (frames !== total) throw new Error(`workers rendered ${frames} frames, expected ${total}`);

  // Join the segments without re-encoding.
  const list = join(segDir, 'concat.txt');
  writeFileSync(list, segments.sort((a, b) => a.index - b.index).map((s) => `file '${s.file}'`).join('\n') + '\n');
  const soundtrack = args.soundtrack;
  const useAudio = args.audio && existsSync(soundtrack);
  const joined = useAudio ? join(tmpDir, 'video-only.mp4') : args.out;
  console.log('joining segments (stream copy) ...');
  mustRun('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', '-f', 'concat', '-safe', '0', '-i', list, '-c', 'copy', '-movflags', '+faststart', joined]);

  if (useAudio) {
    console.log(`muxing audio from ${soundtrack} (trimmed to ${args.from}..${args.to} s) ...`);
    const dur = (f1 - f0) / FPS;
    mustRun('ffmpeg', [
      '-hide_banner', '-loglevel', 'error', '-y',
      '-i', joined,
      '-ss', String(args.from), '-t', String(dur), '-i', soundtrack,
      '-map', '0:v:0', '-map', '1:a:0',
      '-c:v', 'copy',
      '-c:a', 'aac', '-b:a', '192k', '-ar', '48000', '-ac', '2',
      '-shortest',
      '-movflags', '+faststart',
      args.out,
    ]);
  } else if (!args.audio) {
    console.log('video only (--no-audio)');
  } else {
    console.log('no out/soundtrack.wav yet: video only');
  }

  const info = ffprobeSummary(args.out);
  const v = (info.streams ?? []).find((s) => s.width);
  const a = (info.streams ?? []).find((s) => s.sample_rate);
  console.log(`\nwrote ${args.out}`);
  if (v) console.log(`  video  ${v.codec_name} ${v.profile} ${v.pix_fmt} ${v.width}x${v.height} ${v.r_frame_rate}`);
  if (a) console.log(`  audio  ${a.codec_name} ${a.sample_rate} Hz ${a.channels} ch`);
  if (info.format) console.log(`  length ${Number(info.format.duration).toFixed(3)} s, ${(Number(info.format.size) / 1e6).toFixed(2)} MB`);
  console.log(`  frames ${frames} rendered in ${renderSecs.toFixed(1)} s = ${(frames / renderSecs).toFixed(2)} frames/s (wall, incl. encode, ${workers} workers)`);

  if (!args.keep) rmSync(segDir, { recursive: true, force: true });
}

function mustRun(cmd, cmdArgs) {
  const r = spawnSync(cmd, cmdArgs, { encoding: 'utf8' });
  if (r.status !== 0) throw new Error(`${cmd} failed: ${r.stderr || r.error}`);
}

main().catch((err) => {
  process.stdout.write('\n');
  console.error(`render failed: ${err.message}`);
  process.exit(1);
});
