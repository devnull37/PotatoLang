// src/audio/wav.js
// WAV I/O. writeWav16 writes 48 kHz stereo 16-bit PCM with TPDF dither (seeded, so the same
// render always gives the same bytes). Exact zeros stay exact zeros (digital silence).
// readWav reads 16-bit or 32-bit float PCM files, used by analyze.mjs.

import { readFileSync, writeFileSync } from 'node:fs';
import { Rng, SR } from './synth.js';

export function writeWav16(path, l, r, { seed = 7, sr = SR } = {}) {
  const n = l.length;
  const dataBytes = n * 4;
  const buf = Buffer.alloc(44 + dataBytes);
  buf.write('RIFF', 0, 'ascii');
  buf.writeUInt32LE(36 + dataBytes, 4);
  buf.write('WAVE', 8, 'ascii');
  buf.write('fmt ', 12, 'ascii');
  buf.writeUInt32LE(16, 16);
  buf.writeUInt16LE(1, 20); // PCM
  buf.writeUInt16LE(2, 22); // stereo
  buf.writeUInt32LE(sr, 24);
  buf.writeUInt32LE(sr * 4, 28);
  buf.writeUInt16LE(4, 32);
  buf.writeUInt16LE(16, 34);
  buf.write('data', 36, 'ascii');
  buf.writeUInt32LE(dataBytes, 40);

  const rng = new Rng(seed);
  const q = (x) => {
    if (x === 0) return 0;
    const v = x * 32767 + (rng.next() + rng.next() - 1);
    const k = Math.round(v);
    return k > 32767 ? 32767 : k < -32768 ? -32768 : k;
  };
  let off = 44;
  for (let i = 0; i < n; i++) {
    buf.writeInt16LE(q(l[i]), off);
    buf.writeInt16LE(q(r[i]), off + 2);
    off += 4;
  }
  writeFileSync(path, buf);
  return { bytes: buf.length, frames: n };
}

// Read a PCM WAV (16-bit or 32-bit float). Returns { sr, channels, frames, l, r }.
export function readWav(path) {
  const b = readFileSync(path);
  if (b.toString('ascii', 0, 4) !== 'RIFF' || b.toString('ascii', 8, 12) !== 'WAVE') throw new Error(`${path}: not a RIFF/WAVE file`);
  let p = 12;
  let fmt = null;
  let data = null;
  while (p + 8 <= b.length) {
    const id = b.toString('ascii', p, p + 4);
    const size = b.readUInt32LE(p + 4);
    const body = p + 8;
    if (id === 'fmt ') {
      fmt = {
        format: b.readUInt16LE(body),
        channels: b.readUInt16LE(body + 2),
        sr: b.readUInt32LE(body + 4),
        bits: b.readUInt16LE(body + 14),
      };
    } else if (id === 'data') {
      data = { start: body, size: Math.min(size, b.length - body) };
    }
    p = body + size + (size & 1);
  }
  if (!fmt || !data) throw new Error(`${path}: missing fmt or data chunk`);
  const bytesPer = fmt.bits / 8;
  const frames = Math.floor(data.size / (bytesPer * fmt.channels));
  const l = new Float32Array(frames);
  const r = new Float32Array(frames);
  for (let i = 0; i < frames; i++) {
    for (let c = 0; c < fmt.channels; c++) {
      const o = data.start + (i * fmt.channels + c) * bytesPer;
      let v;
      if (fmt.format === 3 && fmt.bits === 32) v = b.readFloatLE(o);
      else if (fmt.bits === 16) v = b.readInt16LE(o) / 32768;
      else throw new Error(`${path}: unsupported format ${fmt.format}/${fmt.bits}`);
      if (c === 0) l[i] = v;
      if (c === 1 || fmt.channels === 1) r[i] = v;
    }
  }
  return { sr: fmt.sr, channels: fmt.channels, frames, l, r };
}
