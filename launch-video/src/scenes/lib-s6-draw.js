// Scene 6 drawing helpers. Pure functions of (T, model): the same T always draws the same pixels.
// Layout is in the 1920x1080 logical space. Two families only: Display (titles, numbers) and Mono (captions).

import { createCanvas } from '@napi-rs/canvas';
import { PALETTE as C, withAlpha } from '../engine/color.js';
import { FAMILY } from '../engine/fonts.js';
import {
  drawText,
  drawTextLetters,
  measureText,
  fillRoundRect,
  strokeRoundRect,
  clipRoundRect,
  groundShadow,
  linearGradient,
  radialGradient,
} from '../engine/draw.js';
import { drawSpud, volumeSquash } from '../engine/spud.js';
import { spring, outCubic, outQuint, inCubic } from '../engine/ease.js';
import { W, H, clamp, lerp, progress, smoothstep, hash01, blink, valueNoise1 } from '../engine/timeline.js';
import { burst, drawBurst } from '../engine/particles.js';
import {
  HEAD1_T,
  HEAD2_T,
  LANES_T,
  LANE_STEP,
  GO_T,
  RACE_LEN,
  CALL_T,
  CALL_SUB_T,
  EXIT_T,
  END,
} from './lib-s6-model.js';

// Layout (logical px). The safe margin is 96 px on every side.
export const L = {
  headY: 214, // header baseline
  headSize: 132,
  nameX: 96, // lane names
  x0: 500, // track start (the start line)
  x1: 1430, // finish line (the checker sits on x1 .. x1 + 22)
  trackH: 44,
  spud: 96, // runner size (width of the 64-unit viewBox)
  centreY: 640, // centre of the lane stack
  maxSpacing: 124,
  labelX: 1430 + 52, // finish time labels
  footY: 984, // footer and stopwatch baseline
  hop: 0.25, // runners bounce on the 8th-note grid
};

const SHOCK_X = 960;
const SHOCK_Y = 520;

const CHIPS = burst({ seed: 11, x: SHOCK_X, y: SHOCK_Y, count: 44, speed: 820, gravity: 1400, life: 1.15, size: 13, spin: 9, kind: 'chip' });
const SPARKS = burst({ seed: 12, x: SHOCK_X, y: SHOCK_Y, count: 22, speed: 1000, gravity: 600, life: 0.75, size: 12, kind: 'spark' });

// ---- geometry and timing --------------------------------------------------------------

/** Centre y of lane i when n lanes share the stack. */
export function laneY(i, n) {
  const sp = n > 1 ? Math.min(L.maxSpacing, 520 / (n - 1)) : 0;
  return L.centreY + (i - (n - 1) / 2) * sp;
}

/** 0..1 race progress of a lane (linear: finish time is proportional to the real ms). */
export function progressOf(lane, T) {
  if (!lane.measured || lane.finishT == null) return 0;
  return clamp((T - GO_T) / (lane.finishT - GO_T), 0, 1);
}

/** x of the runner's centre. */
export function runnerX(lane, T) {
  return L.x0 + progressOf(lane, T) * (L.x1 - L.x0);
}

/** Lane group state: alpha (slide-in fade) and horizontal offset (slide-in from the left, exit to the left). */
export function groupState(i, T) {
  const t0 = LANES_T + i * LANE_STEP;
  const u = progress(T, t0, t0 + 0.5);
  const enter = (1 - outQuint(u)) * -460;
  const exit = -inCubic(progress(T, EXIT_T, END)) * 1500;
  return { alpha: u * receded(T), dx: enter + exit };
}

/** 1 while the race is the focus; it recedes to a faint backdrop as the callout arrives (54.5 to 54.9). */
export function receded(T) {
  return 1 - 0.86 * smoothstep(CALL_T, CALL_T + 0.4, T);
}

// ---- background -----------------------------------------------------------------------

// The static base (vertical gradient and the warm pool of light) is rendered once and reused:
// two full-frame gradient fills per frame cost more than the rest of the scene together.
let baseCanvas = null;
function staticBase() {
  if (baseCanvas) return baseCanvas;
  baseCanvas = createCanvas(W, H);
  const c = baseCanvas.getContext('2d');
  const g = c.createLinearGradient(0, 0, 0, H);
  g.addColorStop(0, C.soil);
  g.addColorStop(1, C.night);
  c.fillStyle = g;
  c.fillRect(0, 0, W, H);
  c.fillStyle = radialGradient(c, 1400, 420, 0, 1100, [withAlpha(C.ember, 0.2), withAlpha(C.ember, 0)]);
  c.fillRect(0, 0, W, H);
  return baseCanvas;
}

export function drawBackground(ctx, T) {
  ctx.drawImage(staticBase(), 0, 0, W, H);
  drawRays(ctx, T);
  drawMotes(ctx, T);
}

// Far layer: slow light rays from above the top-right corner.
// Seven soft wedges from above the top-right corner. (A half-resolution layer was tried: scaling it
// back up costs more than drawing the wedges, so they stay at full resolution.)
function drawRays(ctx, T) {
  const ox = 1880;
  const oy = -160;
  const far = 3200;
  ctx.save();
  for (let k = 0; k < 7; k++) {
    const a = 1.9 + k * 0.1 + 0.04 * Math.sin(T * 0.35 + k * 1.7);
    const d = 0.018 + 0.006 * (k % 3);
    const g = linearGradient(ctx, ox, oy, ox + Math.cos(a) * 1500, oy + Math.sin(a) * 1500, [
      withAlpha(C.gold, 0.075),
      withAlpha(C.gold, 0),
    ]);
    ctx.fillStyle = g;
    ctx.beginPath();
    ctx.moveTo(ox, oy);
    ctx.lineTo(ox + Math.cos(a - d) * far, oy + Math.sin(a - d) * far);
    ctx.lineTo(ox + Math.cos(a + d) * far, oy + Math.sin(a + d) * far);
    ctx.closePath();
    ctx.fill();
  }
  ctx.restore();
}

// Mid and near layers: dust motes with depth. Near motes are bigger, brighter and faster.
// After GO they speed up (eased), which sells the launch without any hard cut.
function drawMotes(ctx, T) {
  const travel = T + (T > GO_T ? 3 * 0.7 * (1 - Math.exp(-(T - GO_T) / 0.7)) : 0);
  ctx.save();
  for (let k = 0; k < 60; k++) {
    const d = hash01(k, 3);
    const sp = lerp(10, 44, d);
    const x = ((((hash01(k, 5) * W - sp * travel) % W) + W) % W);
    const y = hash01(k, 7) * H + Math.sin(T * (0.5 + d) + k * 2.1) * 10;
    ctx.globalAlpha = lerp(0.1, 0.45, d);
    ctx.fillStyle = d > 0.6 ? C.gold : C.straw;
    ctx.beginPath();
    ctx.arc(x, y, lerp(1.2, 4.4, d * d), 0, Math.PI * 2);
    ctx.fill();
  }
  ctx.restore();
}

// ---- header ---------------------------------------------------------------------------

/** "Fast." (gold, slams in on 48.0) and "Potato-cannon fast." (cream, slides in on 48.5). Exits upward. */
export function drawHeader(ctx, T) {
  const font = FAMILY.display;
  const size = L.headSize;
  const exU = progress(T, EXIT_T, EXIT_T + 0.5);
  const lift = -inCubic(exU) * 260;
  const fade = (1 - inCubic(exU)) * (1 - 0.7 * smoothstep(CALL_T, CALL_T + 0.4, T));
  if (fade <= 0.001) return;

  drawTextLetters(
    ctx,
    'Fast.',
    L.nameX,
    L.headY + lift,
    (c, m) => {
      const s = spring(Math.max(0, T - HEAD1_T - m.i * (2 / 60)), { freq: 2.3, damping: 0.42 });
      c.globalAlpha *= clamp(s * 2.2) * fade;
      c.translate(m.cx, m.cy);
      c.rotate((1 - s) * -0.08);
      c.scale(1 + (1 - s) * 0.9, 1 + (1 - s) * 0.9);
      c.translate(-m.cx, -m.cy);
      // Hard ember extrusion under the gold letters.
      c.shadowColor = C.ember;
      c.shadowBlur = 0;
      c.shadowOffsetX = 0;
      c.shadowOffsetY = 10;
    },
    { font, size, color: C.gold, align: 'left' },
  );

  const wFast = measureText(ctx, 'Fast. ', { font, size }).width;
  drawTextLetters(
    ctx,
    'Potato-cannon fast.',
    L.nameX + wFast,
    L.headY + lift,
    (c, m) => {
      const s = spring(Math.max(0, T - HEAD2_T - m.i * (1.5 / 60)), { freq: 2.0, damping: 0.5 });
      c.globalAlpha *= clamp(s * 2) * fade;
      c.translate((1 - s) * 70, 0);
    },
    { font, size, color: C.cream, align: 'left' },
  );
}

// ---- lanes (tracks, fills, finish lines, names, finish labels) ----------------------------

export function drawLanes(ctx, T, model) {
  const n = model.lanes.length;
  for (const lane of model.lanes) {
    const st = groupState(lane.index, T);
    if (st.alpha <= 0.001) continue;
    const by = laneY(lane.index, n);
    ctx.save();
    ctx.translate(st.dx, 0);
    ctx.globalAlpha *= st.alpha;
    drawTrack(ctx, lane, by, T);
    drawNameAndLabel(ctx, lane, by, T);
    ctx.restore();
  }
}

// The static part of a track (body, quarter marks, finish checker, outline) is drawn once per style
// into a sprite. Solid for measured lanes, dashed for pending ones. Origin: (tx - PAD, top - PAD).
const TRACK_PAD = 4;
const trackSprites = new Map();
function trackSprite(measured) {
  const key = measured ? 'solid' : 'dashed';
  if (trackSprites.has(key)) return trackSprites.get(key);
  const { x0, x1, trackH: th } = L;
  const tx = x0 - 12;
  const tw = x1 + 22 - tx;
  const pad = TRACK_PAD;
  const cv = createCanvas(tw + pad * 2, th + pad * 2);
  const c = cv.getContext('2d');
  const top = pad;

  // Body and quarter marks.
  fillRoundRect(c, pad, top, tw, th, 10, C.loam);
  c.save();
  clipRoundRect(c, pad, top, tw, th, 10);
  c.fillStyle = withAlpha(C.bark, 0.9);
  for (let k = 1; k <= 3; k++) c.fillRect(pad + (x0 + ((x1 - x0) * k) / 4 - 1 - tx), top, 2, th);
  // Finish line: a two-column checker on the track's right end.
  for (let r = 0; r < th / 11; r++) {
    for (let q = 0; q < 2; q++) {
      c.fillStyle = (r + q) % 2 ? C.bark : C.cream;
      c.fillRect(pad + (x1 - tx) + q * 11, top + r * 11, 11, 11);
    }
  }
  c.restore();

  // Outline.
  c.save();
  if (measured) {
    c.strokeStyle = withAlpha(C.bark, 0.95);
  } else {
    c.setLineDash([12, 10]);
    c.strokeStyle = withAlpha(C.straw, 0.42);
  }
  strokeRoundRect(c, pad + 1, top + 1, tw - 2, th - 2, 9, c.strokeStyle, 2.5);
  c.restore();

  trackSprites.set(key, cv);
  return cv;
}

function drawTrack(ctx, lane, by, T) {
  const { x0, x1, trackH: th } = L;
  const tx = x0 - 12;
  const top = by - th / 2;
  ctx.drawImage(trackSprite(lane.measured), tx - TRACK_PAD, Math.round(top - TRACK_PAD));

  // Progress fill, ember at the start and gold at the runner's head.
  const p = progressOf(lane, T);
  const xh = runnerX(lane, T);
  const fx = tx + 5;
  const fw = xh - fx;
  if (fw > 6) {
    const stops = lane.fastest && p >= 1 ? [C.gold, C.cream] : [C.ember, C.gold];
    fillRoundRect(ctx, fx, top + 5, fw, th - 10, 6, linearGradient(ctx, fx, 0, xh, 0, stops));
  }
  if (p > 0 && p < 1) {
    ctx.fillStyle = radialGradient(ctx, xh, by, 0, 64, [withAlpha(C.gold, 0.42), withAlpha(C.gold, 0)]);
    ctx.beginPath();
    ctx.arc(xh, by, 64, 0, Math.PI * 2);
    ctx.fill();
  }

}

function drawFitText(ctx, text, x, y, size, maxW, opts) {
  const w = measureText(ctx, text, { font: opts.font, size }).width;
  const s = w > maxW ? Math.floor((size * maxW) / w) : size;
  return drawText(ctx, text, x, y, { ...opts, size: s });
}

function drawNameAndLabel(ctx, lane, by, T) {
  const nameColor = !lane.measured ? withAlpha(C.straw, 0.62) : lane.fastest ? C.gold : C.cream;
  drawFitText(ctx, lane.name, L.nameX, by + 20, 56, L.x0 - L.nameX - 36, {
    font: FAMILY.display,
    color: nameColor,
  });

  if (!lane.measured) {
    drawText(ctx, 'not verified yet', L.labelX, by + 12, {
      font: FAMILY.mono,
      size: 34,
      color: withAlpha(C.straw, 0.72),
    });
    return;
  }

  // Finish time: pops on the 8th-note grid after the landing, in real ms from the benchmark.
  const u = T - lane.labelT;
  if (u < 0) return;
  const s = Math.max(0.001, spring(u, { freq: 2.6, damping: 0.42 }));
  const a = clamp(u / (2 / 60));
  const x = L.labelX;
  const y = by + 22;
  ctx.save();
  ctx.globalAlpha *= a;
  ctx.translate(x, y - 22);
  ctx.scale(s, s);
  ctx.translate(-x, -(y - 22));
  const wNum = drawText(ctx, String(lane.ms), x, y, {
    font: FAMILY.display,
    size: 64,
    color: lane.fastest ? C.gold : C.amber,
  });
  drawText(ctx, ' ms', x + wNum, y, { font: FAMILY.mono, size: 40, color: withAlpha(C.straw, 0.85) });
  ctx.restore();
}

// ---- runners --------------------------------------------------------------------------

/** The runner's full pose at time T: position, bounce, squash, lean, sprout, arm, face. */
export function runnerPose(lane, by, T) {
  const feetY = by - L.trackH / 2 + 3;
  const pose = {
    x: runnerX(lane, T),
    feetY,
    hop: 0,
    sq: 0,
    rot: 0,
    sprout: 0,
    arm: null,
    mouth: 'smile',
    look: { x: 0.7, y: 0 },
    cheeks: 1,
    blink: blink(T + lane.index * 0.25, 2, 0.05) ? 1 : 0,
  };
  if (!lane.measured) {
    pose.mouth = 'flat';
    pose.look = { x: 0.5, y: 0 };
    return pose;
  }
  if (T < GO_T) {
    // Ready: the crouch builds from 48.5 to GO.
    const k = clamp((T - HEAD2_T) / (GO_T - HEAD2_T));
    pose.sq = 0.07 * k * k;
    pose.look = { x: 0.8, y: 0 };
    return pose;
  }
  const g = T - GO_T;
  if (T < lane.finishT) {
    // Racing: one bounce per 8th note, squash on contact, a stretch at the launch.
    const ph = (g / L.hop) % 1;
    pose.hop = 4 * ph * (1 - ph) * 12;
    if (g < 0.12) pose.sq = -0.08 * (1 - g / 0.12);
    else if (ph < 0.12) pose.sq = 0.1 * (1 - ph / 0.12);
    pose.rot = 0.06;
    pose.look = { x: 0.9, y: 0 };
    pose.mouth = lane.slowest ? 'o' : lane.fastest ? 'grin' : 'smile';
    return pose;
  }
  // Finished: a victory hop, the sprout grows, the arm waves, a happy bob on the beat.
  const d = T - lane.finishT;
  if (d < 0.5) {
    const k = d / 0.5;
    pose.hop = 4 * k * (1 - k) * 26;
  } else {
    pose.hop = 5 * Math.abs(Math.sin((Math.PI * g) / L.hop));
  }
  pose.sprout = clamp(d / 0.6);
  pose.mouth = 'grin';
  pose.look = { x: 0.3, y: -0.6 };
  pose.arm = { side: 'right', angle: -1.0 + 0.3 * Math.sin(2 * Math.PI * 2 * g) };
  return pose;
}

function drawRunner(ctx, pose) {
  const { squashX, squashY } = volumeSquash(pose.sq);
  drawSpud(ctx, {
    x: pose.x,
    y: pose.feetY - pose.hop,
    size: L.spud,
    squashX,
    squashY,
    rotation: pose.rot,
    blink: pose.blink,
    look: pose.look,
    mouth: pose.mouth,
    sprout: pose.sprout,
    arm: pose.arm,
    cheeks: pose.cheeks,
  });
}

// Dust kicked up behind each racing runner, one puff per 16th note, drifting back and fading.
function drawDust(ctx, lane, by, T) {
  if (!lane.measured || T < GO_T || T >= lane.finishT) return;
  const P = 0.125;
  const kMax = Math.floor((T - GO_T) / P);
  for (let k = Math.max(0, kMax - 6); k <= kMax; k++) {
    const ts = GO_T + k * P;
    if (ts >= lane.finishT) break;
    const age = T - ts;
    if (age < 0 || age > 0.6) continue;
    const px = runnerX(lane, ts) - 30 - 70 * age;
    const py = by - L.trackH / 2 + 1;
    const r = 6 + 20 * outCubic(age / 0.6);
    const a = 0.3 * (1 - age / 0.6) ** 2;
    // Soft puff: a radial gradient that fades to nothing at its edge (no hard bubbles).
    ctx.fillStyle = radialGradient(ctx, px, py, 0, r, [withAlpha(C.straw, a), withAlpha(C.straw, 0)]);
    ctx.beginPath();
    ctx.arc(px, py, r, 0, Math.PI * 2);
    ctx.fill();
  }
}

// Speed lines behind the fastest lane: they flicker while it runs and fade out 0.9 s after it lands.
function drawSpeedLines(ctx, lane, T, pose) {
  if (!lane.fastest || !lane.measured || T < GO_T) return;
  // Lines fade in as the runner gets going and out 1.8 s after it lands.
  const k =
    (T < lane.finishT ? 1 : clamp(1 - (T - lane.finishT) / 1.8)) *
    smoothstep(0, 0.08, progressOf(lane, T));
  if (k <= 0) return;
  ctx.save();
  ctx.lineCap = 'round';
  for (let j = 0; j < 6; j++) {
    const h1 = hash01(j, 91);
    const h2 = hash01(j, 77);
    const y = pose.feetY - 16 - j * 11;
    const xEnd = pose.x - 48 - 22 * h2;
    // Keep the lines on the track: never left of the start line (the lane names sit there).
    const len = Math.min(80 + 150 * h1 * (0.7 + 0.3 * valueNoise1(T * 9 + j, 4)), xEnd - (L.x0 - 4));
    if (len < 10) continue;
    ctx.globalAlpha = 0.6 * k * (1 - 0.1 * j);
    ctx.strokeStyle = j % 2 ? C.cream : C.gold;
    ctx.lineWidth = 4 - 0.4 * j;
    ctx.beginPath();
    ctx.moveTo(xEnd - len, y);
    ctx.lineTo(xEnd, y);
    ctx.stroke();
  }
  ctx.restore();
}

export function drawRunners(ctx, T, model) {
  const n = model.lanes.length;
  for (const lane of model.lanes) {
    const st = groupState(lane.index, T);
    if (st.alpha <= 0.001) continue;
    const by = laneY(lane.index, n);
    ctx.save();
    ctx.translate(st.dx, 0);
    ctx.globalAlpha *= st.alpha;

    drawDust(ctx, lane, by, T);
    const pose = runnerPose(lane, by, T);
    groundShadow(ctx, pose.x, pose.feetY + 3, 34 - pose.hop * 0.4, 7, 0.55);
    if (lane.fastest && lane.measured && T > GO_T && T < lane.finishT) drawSmear(ctx, lane, pose);
    drawSpeedLines(ctx, lane, T, pose);
    drawRunner(ctx, pose);
    ctx.restore();
  }
}

// Motion smear for the moving fastest runner: a soft streak behind it, as long as its speed * 1/28 s.
function drawSmear(ctx, lane, pose) {
  const speed = (L.x1 - L.x0) / (lane.finishT - GO_T); // px per second
  // Never reach left of the start line (the lane names sit there).
  const len = clamp(Math.min(speed * 0.036, pose.x - (L.x0 - 6)), 0, 260);
  if (len < 8) return;
  const h = 28;
  const yc = pose.feetY - 34;
  const g = linearGradient(ctx, pose.x - len, 0, pose.x - 16, 0, [
    withAlpha(C.cream, 0),
    withAlpha(C.cream, 0.34),
  ]);
  fillRoundRect(ctx, pose.x - len, yc - h / 2, len - 8, h, h / 2, g);
}

// ---- GO -------------------------------------------------------------------------------

/** GO! at the centre: chip and spark burst, shock ring, the word slams in and leaves on the 8th grid. */
export function drawGo(ctx, T) {
  const g = T - GO_T;
  if (g < 0 || g > 0.8) return;
  const exit = inCubic(progress(T, GO_T + 0.45, GO_T + 0.7));

  drawBurst(ctx, CHIPS, g, { colors: [C.gold, C.amber, C.skin, C.ember] });
  drawBurst(ctx, SPARKS, g, { colors: [C.gold, C.cream] });

  const ru = progress(T, GO_T, GO_T + 0.6);
  if (ru > 0 && ru < 1) {
    ctx.save();
    ctx.globalAlpha = (1 - ru) ** 1.6 * 0.75;
    ctx.strokeStyle = C.gold;
    ctx.lineWidth = lerp(14, 2, ru);
    ctx.beginPath();
    ctx.arc(SHOCK_X, SHOCK_Y, 120 + 700 * outCubic(ru), 0, Math.PI * 2);
    ctx.stroke();
    ctx.restore();
  }

  const letter = (glow) => (c, m) => {
    const u = g - m.i * 0.05;
    const s = spring(Math.max(0, u), { freq: 2.8, damping: 0.38 });
    const sc = (1 + (1 - s) * 0.8) * (1 + 0.6 * exit);
    c.globalAlpha *= clamp(0.4 + u * 40) * (1 - exit);
    c.translate(m.cx, m.cy);
    c.rotate((1 - s) * (m.i - 1) * -0.2);
    c.scale(sc, sc);
    c.translate(-m.cx, -m.cy);
    if (glow) {
      c.shadowColor = withAlpha(C.gold, 0.6);
      c.shadowBlur = 70;
      c.shadowOffsetX = 0;
      c.shadowOffsetY = 0;
    } else {
      c.shadowColor = C.ember;
      c.shadowBlur = 0;
      c.shadowOffsetX = 0;
      c.shadowOffsetY = 14;
    }
  };
  const opts = { font: FAMILY.display, size: 250, color: C.gold, align: 'center' };
  drawTextLetters(ctx, 'GO!', SHOCK_X, 625, letter(true), opts);
  drawTextLetters(ctx, 'GO!', SHOCK_X, 625, letter(false), opts);
}

// ---- footer and stopwatch ---------------------------------------------------------------

/** Bottom-left: the benchmark program and how it was measured (real data). */
export function drawFooter(ctx, T, model) {
  const inA = clamp((T - 48.5) / 0.25);
  const exU = progress(T, EXIT_T, EXIT_T + 0.3);
  const a = inA * (1 - inCubic(exU));
  if (a <= 0.001) return;
  const runs = model.runs != null ? `  ·  best of ${model.runs} runs, startup included` : '';
  drawText(ctx, `${model.program}${runs}`, L.nameX, L.footY, {
    font: FAMILY.mono,
    size: 34,
    color: withAlpha(C.straw, 0.75 * a),
  });
}

/** Bottom-right: a live readout in real ms. It reaches the slowest lane's real ms at 54.5 and stops there. */
export function drawStopwatch(ctx, T, model) {
  if (model.maxMs == null) return;
  const exU = progress(T, EXIT_T, EXIT_T + 0.3);
  const a = (1 - inCubic(exU)) * clamp((T - 48.5) / 0.25);
  if (a <= 0.001) return;
  const u = clamp((T - GO_T) / RACE_LEN, 0, 1);
  const ms = Math.floor(u * model.maxMs);
  const right = W - 96; // safe margin
  const unit = measureText(ctx, ' ms', { font: FAMILY.mono, size: 40 }).width;
  drawText(ctx, ' ms', right, L.footY, {
    font: FAMILY.mono,
    size: 40,
    color: withAlpha(C.straw, 0.8 * a),
    align: 'right',
  });
  drawText(ctx, String(ms), right - unit, L.footY, {
    font: FAMILY.display,
    size: 84,
    color: T >= GO_T ? C.amber : withAlpha(C.straw, 0.5),
    align: 'right',
    alpha: a,
  });
}

// ---- the callout (54.5 to 56.0) -----------------------------------------------------------

/**
 * The big gold callout: "{speedup}x faster than the interpreter" (native ASM vs interpreter).
 * While the ASM lane is pending it shows the placeholder state instead of a number.
 */
export function drawCallout(ctx, T, model) {
  const inU = progress(T, CALL_T, CALL_T + 0.3);
  if (inU <= 0) return;
  const exU = progress(T, EXIT_T, EXIT_T + 0.4);
  const out = inCubic(exU);
  const k = smoothstep(0, 1, inU) * (1 - out);
  if (k <= 0.001) return;

  // Dim everything behind the callout (the race has already receded to a faint backdrop).
  ctx.save();
  ctx.globalAlpha = 0.5 * k;
  ctx.fillStyle = C.night;
  ctx.fillRect(0, 0, W, H);
  ctx.restore();

  const pending = model.speedup == null;
  const big = pending ? 'PENDING' : `${model.speedup.toFixed(1)}×`;
  const bigSize = pending ? 240 : 300;
  const bigColor = pending ? C.straw : C.gold;

  ctx.save();
  ctx.fillStyle = radialGradient(ctx, 960, 560, 0, 820, [
    withAlpha(pending ? C.straw : C.gold, (pending ? 0.1 : 0.22) * k),
    withAlpha(C.gold, 0),
  ]);
  ctx.fillRect(0, 0, W, H);
  ctx.restore();

  // The big number: letters slam in, the whole word zooms a little on the way out.
  ctx.save();
  ctx.translate(960, 600);
  ctx.scale(1 + 0.4 * out, 1 + 0.4 * out);
  ctx.translate(-960, -600);
  drawTextLetters(
    ctx,
    big,
    960,
    600,
    (c, m) => {
      const s = spring(Math.max(0, T - CALL_T - m.i * (2 / 60)), { freq: 2.4, damping: 0.4 });
      const sc = 1 + (1 - s) * 1.4;
      c.globalAlpha *= clamp(s * 2.5) * (1 - out);
      c.translate(m.cx, m.cy);
      c.scale(sc, sc);
      c.translate(-m.cx, -m.cy);
      c.shadowColor = pending ? withAlpha(C.night, 0.6) : C.ember;
      c.shadowBlur = pending ? 30 : 0;
      c.shadowOffsetX = 0;
      c.shadowOffsetY = pending ? 12 : 14;
    },
    { font: FAMILY.display, size: bigSize, color: bigColor, align: 'center' },
  );
  ctx.restore();

  // The line under it slides up on the beat (55.0).
  const su = spring(Math.max(0, T - CALL_SUB_T), { freq: 2.2, damping: 0.5 });
  // The words follow the number: a speedup below 1 would read "0.8x faster", so it says "slower".
  const direction = model.speedup != null && model.speedup < 1 ? 'slower' : 'faster';
  const subText = pending ? 'x86-64 ASM speedup not verified yet' : `${direction} than the interpreter`;
  drawText(ctx, subText, 960, 716 + (1 - su) * 60, {
    font: FAMILY.display,
    size: 76,
    color: pending ? C.straw : C.cream,
    align: 'center',
    alpha: clamp(su * 1.5) * (1 - out),
  });

  // Caption: what was compared, with the real program name.
  const capA = clamp((T - CALL_SUB_T - 0.25) / 0.3) * (1 - out);
  const caption = pending
    ? 'placeholder data: rerun scripts/gather.mjs'
    : `x86-64 ASM vs interpreter  ·  ${model.program}`;
  drawText(ctx, caption, 960, 790, {
    font: FAMILY.mono,
    size: 34,
    color: withAlpha(C.straw, 0.8),
    align: 'center',
    alpha: capA,
  });
}

// Shared constants used by the scene.
export { HEAD1_T, HEAD2_T, LANES_T, GO_T, CALL_T, CALL_SUB_T, EXIT_T, END };
