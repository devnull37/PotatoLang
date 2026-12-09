// Render worker: receives one job over IPC, renders frames [from, to) with renderFrame and pipes
// the raw RGBA pixels into an ffmpeg libx264 process that writes one segment file.
// Started by src/render.mjs with child_process.fork. Not meant to be run by hand.
//
// Job:     { type: 'job', index, from, to, scale, outFile, threads }   (frame indices)
// Replies: { type: 'progress', index, done }   every 15 frames
//          { type: 'done', index, frames, ms }
//          { type: 'error', index, message }

import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createCanvas } from '@napi-rs/canvas';
import { renderFrame } from './frame.js';
import { loadFacts } from './data.js';
import { registerFonts } from './engine/fonts.js';
import { W, H, FPS } from './engine/timeline.js';

async function runJob(job) {
  registerFonts();
  const data = loadFacts();
  const sw = Math.round(W * job.scale);
  const sh = Math.round(H * job.scale);
  const canvas = createCanvas(sw, sh);
  const ctx = canvas.getContext('2d');

  const ff = spawn(
    'ffmpeg',
    [
      '-hide_banner',
      '-loglevel', 'error',
      '-y',
      '-f', 'rawvideo',
      '-pix_fmt', 'rgba',
      '-s', `${sw}x${sh}`,
      '-r', String(FPS),
      '-i', '-',
      '-an',
      '-c:v', 'libx264',
      '-preset', 'medium',
      '-crf', '18',
      '-profile:v', 'high',
      '-pix_fmt', 'yuv420p',
      '-threads', String(job.threads ?? 2),
      '-r', String(FPS),
      job.outFile,
    ],
    { stdio: ['pipe', 'ignore', 'pipe'] }
  );
  let ffErr = '';
  ff.stderr.on('data', (d) => (ffErr += d.toString()));
  const exited = once(ff, 'close');
  ff.stdin.on('error', () => {}); // reported through the exit code below

  const t0 = Date.now();
  let frames = 0;
  for (let f = job.from; f < job.to; f++) {
    renderFrame(ctx, f / FPS, data);
    const pixels = canvas.data();
    if (!ff.stdin.write(pixels)) await once(ff.stdin, 'drain');
    frames++;
    if (frames % 15 === 0) process.send({ type: 'progress', index: job.index, done: frames });
  }
  ff.stdin.end();
  const [code] = await exited;
  if (code !== 0) throw new Error(`ffmpeg exited ${code}: ${ffErr.trim()}`);
  return { frames, ms: Date.now() - t0 };
}

process.on('message', (msg) => {
  if (!msg || msg.type !== 'job') return;
  runJob(msg)
    .then((stats) => {
      // Wait until the reply is flushed, then close the channel so the process exits.
      process.send({ type: 'done', index: msg.index, ...stats }, () => process.disconnect());
    })
    .catch((err) => {
      process.exitCode = 1;
      process.send({ type: 'error', index: msg.index, message: err.stack || err.message }, () => process.disconnect());
    });
});
