#!/usr/bin/env node
// Review tool: render single frames and contact sheets to PNG.
//
//   node src/still.mjs --at 8.0,9.5,12 [--scale 0.5]
//       -> out/stills/frame-8.png, frame-9.5.png, frame-12.png (1920x1080, or scaled)
//   node src/still.mjs --sheet 16,28 [--cols 6] [--rows 4] [--cell 320]
//       -> out/sheets/sheet-16-28.png: cols x rows frames sampled evenly from 16 s to 28 s
//          (both ends included), each labelled with its time and frame number.
//   Options: --out-dir DIR (stills), --sheet-dir DIR (sheets), --no-fx (skip vignette/grain)

import { createCanvas } from '@napi-rs/canvas';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { renderFrame } from './frame.js';
import { loadFacts, ROOT } from './data.js';
import { registerFonts, FAMILY, font } from './engine/fonts.js';
import { PALETTE, withAlpha } from './engine/color.js';
import { W, H, FPS } from './engine/timeline.js';

function parseArgs(argv) {
  const args = { at: null, sheet: null, scale: 1, cols: 6, rows: 4, cell: 320, outDir: null, sheetDir: null, noFx: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const next = () => argv[++i];
    if (a === '--at') args.at = next().split(',').map((s) => Number(s.trim()));
    else if (a === '--sheet') args.sheet = next().split(',').map((s) => Number(s.trim()));
    else if (a === '--scale') args.scale = Number(next());
    else if (a === '--cols') args.cols = Number(next());
    else if (a === '--rows') args.rows = Number(next());
    else if (a === '--cell') args.cell = Number(next());
    else if (a === '--out-dir') args.outDir = next();
    else if (a === '--sheet-dir') args.sheetDir = next();
    else if (a === '--no-fx') args.noFx = true;
    else if (a === '-h' || a === '--help') {
      console.log('usage: node src/still.mjs --at 8.0,9.5 [--scale 0.5] | --sheet 16,28 [--cols 6 --rows 4 --cell 320]');
      process.exit(0);
    } else {
      throw new Error(`unknown option ${a}`);
    }
  }
  if (!args.at && !args.sheet) throw new Error('give --at t1,t2 or --sheet a,b');
  return args;
}

/** 8 -> "8", 9.5 -> "9.5", 0.0166 -> "0.017". Used in file names. */
export function fmtT(t) {
  return String(Number(t.toFixed(3)));
}

function sheetLabel(t) {
  return `t=${t.toFixed(2)}s  f${Math.round(t * FPS)}`;
}

async function renderStills(args, data) {
  const outDir = args.outDir ?? join(ROOT, 'out', 'stills');
  mkdirSync(outDir, { recursive: true });
  const sw = Math.round(W * args.scale);
  const sh = Math.round(H * args.scale);
  for (const T of args.at) {
    const canvas = createCanvas(sw, sh);
    const ctx = canvas.getContext('2d');
    renderFrame(ctx, T, data, { noFx: args.noFx });
    const file = join(outDir, `frame-${fmtT(T)}.png`);
    writeFileSync(file, await canvas.encode('png'));
    console.log(`still  t=${T}s  frame ${Math.round(T * FPS)}  ${sw}x${sh}  -> ${file}`);
  }
}

async function renderSheet(args, data) {
  const [a, b] = args.sheet;
  const outDir = args.sheetDir ?? join(ROOT, 'out', 'sheets');
  mkdirSync(outDir, { recursive: true });
  const cols = args.cols;
  const rows = args.rows;
  const n = cols * rows;
  const cell = args.cell;
  const cellH = Math.round((cell * H) / W);
  const gap = 14;
  const labelH = 30;
  const titleH = 52;
  const sheetW = cols * cell + (cols + 1) * gap;
  const sheetH = titleH + rows * (cellH + labelH) + (rows + 1) * gap;
  const sheet = createCanvas(sheetW, sheetH);
  const sctx = sheet.getContext('2d');
  sctx.fillStyle = PALETTE.night;
  sctx.fillRect(0, 0, sheetW, sheetH);
  sctx.fillStyle = PALETTE.gold;
  sctx.font = font(FAMILY.display, 30);
  sctx.fillText(`PotatoLang launch  ·  ${a}s to ${b}s  ·  ${n} frames`, gap, 36);

  // Render each cell at 2x and downsample, for cleaner thumbnails.
  const k = 2;
  const cellCanvas = createCanvas(cell * k, cellH * k);
  const cctx = cellCanvas.getContext('2d');
  for (let i = 0; i < n; i++) {
    const col = i % cols;
    const row = Math.floor(i / cols);
    const T = n === 1 ? a : a + ((b - a) * i) / (n - 1);
    renderFrame(cctx, T, data, { noFx: args.noFx });
    const x = gap + col * (cell + gap);
    const y = titleH + gap + row * (cellH + labelH + gap);
    sctx.imageSmoothingEnabled = true;
    sctx.drawImage(cellCanvas, x, y, cell, cellH);
    sctx.strokeStyle = withAlpha(PALETTE.straw, 0.25);
    sctx.lineWidth = 1;
    sctx.strokeRect(x - 0.5, y - 0.5, cell + 1, cellH + 1);
    sctx.fillStyle = PALETTE.straw;
    sctx.font = font(FAMILY.mono, 19);
    sctx.fillText(sheetLabel(T), x, y + cellH + 22);
    process.stdout.write(`.`);
  }
  process.stdout.write('\n');
  const file = join(outDir, `sheet-${fmtT(a)}-${fmtT(b)}.png`);
  writeFileSync(file, await sheet.encode('png'));
  console.log(`sheet  ${a}s..${b}s  ${cols}x${rows}  ${sheetW}x${sheetH}  -> ${file}`);
}

async function main() {
  registerFonts();
  const args = parseArgs(process.argv.slice(2));
  const data = loadFacts();
  if (args.at) await renderStills(args, data);
  if (args.sheet) await renderSheet(args, data);
}

main().catch((err) => {
  console.error(err.stack || err.message);
  process.exit(1);
});
