// Scene 8: "Outro" (64.0 - 72.0, bars 32-35). BRIEF section 5, scene 8.
//
// Beats (local t, global = 64 + t). Every cut, slam and pop sits on the 120 BPM grid.
//   0.00  FINAL HIT: flash, shake, impact. Spud lands on the PotatoLang wordmark (squash, a chip
//         burst, a shockwave ring). The letters slam in, two frames apart. Spud's sprout grows.
//   0.42  Spud blinks.
//   0.50  the 1.0 "Russet" stamp slams on the beat (pop). Spud bounces on the beats 0.5 and 1.0.
//         The lockup starts to lift and shrink into the centred group (eased, done at 1.50).
//   1.50  the terminal slides in from the right (whoosh) into its slot under the lockup. Spud
//         looks down at it.
//   1.55  line 1 types: cargo install --path potato_lang (30 keys/s, a click per key).
//   2.85  line 2 types: potato bake main.ptl --to exe (done by 3.95).
//   3.00  "Go plant something." drops in letter by letter on the right (ding). The terminal slides
//         right and the lockup glides left (settled by 3.40), so the right column is free. Spud
//         grins and sways. Sprouts pop out of the soil on every 16th note, 3.00 to 3.875.
//   3.42  the terminal rises into the right column and the lockup sinks onto the left column's line.
//   4.00  the GitHub link slides in and its gold underline draws (pop).
//   4.00-7.00  a slow camera push, 2 percent.
//   4.50  a light sweep crosses the sign-off once its letters have settled.
//   6.50  the sign-off (headline, terminal, link, sprouts) fades out with a drift up, done by 7.10.
//   6.90  an iris closes on Spud: a soft spotlight shrinks onto him while the rest goes to night.
//         Spud blinks one last time at 7.20. The frame is fully night from 7.80 (71.8).
//
// Layout, two states. Until 3.00 the lockup and the terminal are one centred group: the lockup on
// top, the terminal centred under it, so the frame is symmetric at every moment. From 3.42 they
// are two columns: the lockup on the left, the sign-off on the right. The split is sequenced so
// the two never overlap: the terminal moves sideways first (it stays below the lockup), then up.
// Parallax: the far chips move 0.15x the lockup's move, the stars 0.35x, the soil stays put.
//
// Data: the version and codename on the stamp come from info.data (facts.json). The two commands
// are the install and bake lines from the README and the CLI, not program output.

import { PALETTE, SYNTAX, withAlpha, darken, mix } from '../engine/color.js';
import { FAMILY, font } from '../engine/fonts.js';
import { drawText, drawTextLetters, fillRoundRect, strokeRoundRect, setShadow, clearShadow, groundShadow, measureText } from '../engine/draw.js';
import { W, H, clamp, lerp, progress, smoothstep, hash01 } from '../engine/timeline.js';
import { spring, outBack, outCubic, outExpo, inQuad, inOutCubic, inOutSine } from '../engine/ease.js';
import { drawSpud, volumeSquash, spudMetrics } from '../engine/spud.js';
import { burst, drawBurst } from '../engine/particles.js';
import { drawBase, drawGlow, drawShock, drawChipField, drawStars, drawSoil, soilY, drawSprout } from './lib-s8-bg.js';
import { typeTimes, visibleAt, charColors, drawPill } from './lib-s8-type.js';

const START = 64;
const END = 72;
const DUR = END - START; // 8 s
const TAU = Math.PI * 2;
const BEAT = 0.5;

// ---- timing (local s; global = 64 + s) ------------------------------------------------------

const LIFT_T = 0.5; // the lockup starts to lift on the stamp beat (global 64.5)
const PILL_T = 1.5; // the terminal arrives and the lift is done (global 65.5)
const TAG_T = 3.0; // global 67.0: the sign-off drops in and the group starts to split
const RISE_T = 3.42; // global 67.42: the terminal rises and the lockup sinks, once they have cleared
const LINK_T = 4.0; // global 68.0
const SWEEP_T = 4.5; // light sweep across the sign-off (global 68.5, on the beat)
const SWEEP_LEN = 0.9;
const SIGN_OUT = [6.5, 7.1]; // the sign-off fades out (global 70.5 to 71.1)
const IRIS = [6.9, 7.8]; // the iris closes on Spud (global 70.9 to 71.8: fully night at 71.8)
const IRIS_R0 = 1900; // open radius: past the frame's far corner from Spud, plus the soft edge
const IRIS_SOFT = 240; // soft edge of the iris, px

// ---- layout (1920 x 1080 logical px) --------------------------------------------------------

// The hero lockup is drawn in its own units: origin = the wordmark's baseline centre, Spud's feet
// sit on the cap line. The final hit is centred at full size (HERO0).
const WORD = 'PotatoLang';
const WORD_SIZE = 190;
const WORD_W = 920; // advance width of WORD at WORD_SIZE (measured)
const CAP = 134; // cap height of Lilita One at WORD_SIZE (measured)
const WORD_DEPTH = 8; // ember extrusion, px
const SPUD_SIZE = 460;
const SPUD_TOP = 504; // Spud's sprout tip, above the origin at SPUD_SIZE (measured)
const STAMP_BOTTOM = 170; // the stamp's lowest corner, below the origin (measured)
const CONTACT_Y = 4 - CAP; // Spud's feet touch the cap line
const HOP = 26; // beat bounce height
const STAMP_Y = 102; // low enough that the tilted corner clears the wordmark's baseline
const STAMP_SIZE = 70;
const HERO0 = { x: 960, y: 723, s: 1 };

// Two layouts share one lockup scale. The group (until 3.00): the lockup on top, the terminal
// centred under it. The columns (from 3.42): the lockup on the left, the sign-off on the right.
const S_LOCK = 0.78;
const PILL_W = 904; // fits 38 px type with 64 px of padding on each side
const PILL_H = 176;
const LOCK_W = WORD_W * S_LOCK; // the wordmark's width in the columns (~718)
const COL_GAP = 64;
const GROUP_X = (W - (LOCK_W + COL_GAP + PILL_W)) / 2; // left edge of the columns (~117)
const LEFT_X = GROUP_X + LOCK_W / 2; // lockup centre in the left column (~472)
const RX = GROUP_X + LOCK_W + COL_GAP; // left edge of the right column (~899)
const GROUP_TOP = 140; // the centred group's top (Spud's sprout tip)
const GROUP_HERO = { x: W / 2, y: GROUP_TOP + SPUD_TOP * S_LOCK, s: S_LOCK }; // ~533
const LEFT_HERO = { x: LEFT_X, y: 690, s: S_LOCK }; // the left column's line
const PILL_GROUP = { x: (W - PILL_W) / 2, y: GROUP_HERO.y + STAMP_BOTTOM * S_LOCK + 56 }; // ~508, ~722
const PILL_RIGHT = { x: RX, y: 557 }; // the terminal in the right column, above the link
const PILL_FROM = 1450; // px: the terminal starts fully off-frame, to the right

// The terminal and the link are set in 38 px mono (the brief's minimum is 34).
const MONO = 38;
const MONO_ADV = 0.6 * MONO; // JetBrains Mono advance
const PAD_X = 64; // padding before the prompt
const LINE_DY = [70, 126]; // the two terminal lines, from the terminal's top edge
const TAG_SIZE = 140;
const TAG_LINES = ['Go plant', 'something.'];
const TAG_Y = [353, 491];
const SIGN_W = 700; // width of the sign-off block, for the sweep gradient
const LINK_Y = 815;
const LINK_HEAD = 'github.com/';
const LINK_REPO = 'devnull37/PotatoLang';

const WORD_COLS = Array.from({ length: WORD_DEPTH }, (_, i) => mix(PALETTE.ember, darken(PALETTE.ember, 0.55), i / (WORD_DEPTH - 1)));
const TAG_DEPTH = 6;
const TAG_COLS = Array.from({ length: TAG_DEPTH }, (_, i) => mix(PALETTE.ember, darken(PALETTE.ember, 0.55), i / (TAG_DEPTH - 1)));

// ---- terminal lines ------------------------------------------------------------------------

const C_CMD = PALETTE.gold;
const C_WORD = PALETTE.cream;

function makeLine({ segs, start, seed, row, pan }) {
  const text = segs.map((s) => s[0]).join('');
  return { text, colors: charColors(segs), sched: typeTimes(text, start, 30, seed), start, dy: LINE_DY[row], pan, seed };
}

const CMD = [
  makeLine({
    segs: [['cargo', C_CMD], [' install', C_WORD], [' --path', SYNTAX.kw], [' potato_lang', SYNTAX.str]],
    start: 1.55, // global 65.55, just after the terminal lands
    seed: 1,
    row: 0,
    pan: -0.12,
  }),
  makeLine({
    segs: [['potato', C_CMD], [' bake', C_WORD], [' main.ptl', SYNTAX.str], [' --to', SYNTAX.kw], [' exe', SYNTAX.num]],
    start: 2.85, // global 66.85, typed on while the group splits (done by 3.95)
    seed: 2,
    row: 1,
    pan: -0.12,
  }),
];

// ---- soil sprouts (they grow out of the soil on each 16th after the sign-off) ---------------

const SPROUTS = [
  { x: 190, h: 84, lean: -0.2 },
  { x: 430, h: 70, lean: 0.15 },
  { x: 660, h: 96, lean: -0.1 },
  { x: 890, h: 74, lean: 0.22 },
  { x: 1110, h: 88, lean: -0.25 },
  { x: 1340, h: 72, lean: 0.1 },
  { x: 1570, h: 92, lean: -0.15 },
  { x: 1770, h: 78, lean: 0.2 },
].map((s, i) => ({
  ...s,
  t0: TAG_T + i * 0.125,
  pan: ((s.x - W / 2) / (W / 2)) * 0.6,
  seed: i,
  // Soil crumbs kicked up as the sprout breaks ground (secondary motion).
  crumbs: burst({ seed: 30 + i, x: s.x, y: soilY(s.x) + 4, count: 7, speed: 300, angle: -Math.PI / 2, spread: Math.PI * 0.7, gravity: 1100, kind: 'chip', size: 7, life: 0.45, lifeJitter: 0.25 }),
}));
const CRUMB_COLORS = [PALETTE.skin, PALETTE.ember, PALETTE.amber];

// ---- impact particles (drawn in hero units, at the contact point) --------------------------

const CHIPS = burst({ seed: 11, x: 0, y: CONTACT_Y - 6, count: 34, speed: 880, angle: -Math.PI / 2, spread: Math.PI * 1.25, gravity: 1500, kind: 'chip', size: 15, spin: 9, life: 1.1, lifeJitter: 0.3 });
const SPARKS = burst({ seed: 12, x: 0, y: CONTACT_Y - 6, count: 28, speed: 760, angle: -Math.PI / 2, spread: Math.PI * 1.6, gravity: 700, kind: 'spark', size: 16, life: 0.75 });
const CHIP_COLORS = [PALETTE.gold, PALETTE.amber, PALETTE.skin];
const SPARK_COLORS = [PALETTE.gold, PALETTE.cream, PALETTE.amber];

// ---- helpers --------------------------------------------------------------------------------

/** Frame-aligned time: the first frame at or after s, in seconds. */
const frameTime = (s) => Math.ceil(s * 60 - 1e-9) / 60;

/** Smooth 0 -> 1 -> 0 pulse across [a, b]. */
function bump(t, a, b) {
  const u = progress(t, a, b);
  return Math.sin(Math.PI * u) * (u > 0 && u < 1 ? 1 : 0);
}

function versionLabel(data) {
  const v = String(data?.version ?? '1.0.0');
  const [major, minor] = v.split('.');
  return `${major}.${minor ?? '0'}`;
}

function codename(data) {
  return String(data?.codename ?? 'Russet');
}

// Spud's bounce. Feet touch the word on every landing (0, 0.5, 1.0); between landings a parabolic
// hop. From 1.5 the lockup moves and Spud stops bouncing. Squash decays with a damped spring.
function hopAt(t) {
  if (t < 0) return { lift: 0, squash: 0 };
  const k = Math.min(3, Math.floor(t / BEAT + 1e-9)); // landing index (3 = the lockup move)
  const landT = k * BEAT;
  const phi = t < PILL_T ? (t - landT) / BEAT : 0;
  const lift = t < PILL_T ? HOP * 4 * phi * (1 - phi) : 0;
  const a = k === 0 ? 0.22 : 0.12;
  // A slow breath once the bounce has settled (about 1 percent, two-second period).
  const breath = 0.012 * Math.sin((t - PILL_T) * TAU * 0.5) * smoothstep(PILL_T, PILL_T + 1.0, t);
  const squash = a * (1 - spring(t - landT, { freq: 2.8, damping: 0.3 })) + breath;
  return { lift, squash };
}

const BLINKS = [
  [0.42, 0.54],
  [2.45, 2.56],
  [4.55, 4.67],
  [7.2, 7.36], // the last one, as the iris closes
];
function blinkAt(t) {
  let b = 0;
  for (const [a, z] of BLINKS) b = Math.max(b, bump(t, a, z));
  return b;
}

const LOOK_KEYS = [
  [0, 0, 0],
  [1.4, 0, 0],
  [1.95, 0.2, 0.9], // down at the terminal, under him
  [2.95, 0.2, 0.9],
  [3.5, 0.55, -0.2], // up and across to the sign-off
  [4.7, 0.55, -0.2],
  [5.4, 0, 0], // back to the viewer
];
function lookAt(t) {
  const K = LOOK_KEYS;
  if (t <= K[0][0]) return { x: K[0][1], y: K[0][2] };
  for (let i = 0; i < K.length - 1; i++) {
    const [t0, x0, y0] = K[i];
    const [t1, x1, y1] = K[i + 1];
    if (t <= t1) {
      const u = smoothstep(t0, t1, t);
      return { x: lerp(x0, x1, u), y: lerp(y0, y1, u) };
    }
  }
  const last = K[K.length - 1];
  return { x: last[1], y: last[2] };
}

function mouthAt(t) {
  if (t < 1.55) return 'smile';
  if (t < TAG_T) return 'o'; // concentrating while the commands type
  if (t < 6.5) return 'grin';
  return 'smile';
}

// A gentle side-to-side sway from the feet once the sign-off lands (about 3 degrees, 1.1 Hz).
// Spud has no arm in this scene: a drawn arm reads as a stick, and the sway carries the motion.
function swayAt(t) {
  return 0.05 * Math.sin((t - TAG_T) * TAU * 1.1) * smoothstep(TAG_T - 0.2, TAG_T + 0.4, t);
}

const sproutAt = (t) => outBack(clamp(t / 0.8), 1.25);

// ---- hero lockup --------------------------------------------------------------------------

// The wordmark: letters slam in (two frames apart), gold faces on an ember extrusion. Each letter
// casts its own soft drop shadow, so the shadow only exists once its letter does (an earlier
// version drew one shadow pass for the whole word, which showed a dark smear before the letters).
function drawWordmark(ctx, t, s) {
  drawTextLetters(
    ctx,
    WORD,
    0,
    0,
    (c, m) => {
      const k = t - m.i * (2 / 60);
      if (k <= 0) return false;
      const sp = spring(k, { freq: 2.2, damping: 0.4 });
      c.globalAlpha = clamp(k * 30);
      c.translate(m.cx, m.cy);
      c.rotate((1 - sp) * 0.2 * (m.i % 2 ? -1 : 1));
      const sc = 1 + 0.5 * (1 - sp);
      c.scale(sc, sc);
      c.translate(-m.cx, -m.cy);
      // Shadow blur and offset are device px, so they are scaled by the lockup size by hand.
      for (let d = WORD_DEPTH; d >= 1; d--) {
        if (d === WORD_DEPTH) setShadow(c, { color: 'rgba(0,0,0,0.6)', blur: 40 * s, dx: 0, dy: 24 * s });
        c.fillStyle = WORD_COLS[d - 1];
        c.fillText(m.ch, d * 0.6, d * 1.0);
        if (d === WORD_DEPTH) clearShadow(c);
      }
      c.fillStyle = PALETTE.gold;
      c.fillText(m.ch, 0, 0);
      return false; // the letter is already drawn
    },
    { font: FAMILY.display, size: WORD_SIZE, color: PALETTE.gold, align: 'center' },
  );
}

// The 1.0 "Russet" stamp: slams on the 0.5 beat, tilts into place, dashed inner border.
function drawStamp(ctx, t, data) {
  const k = t - BEAT;
  if (k <= 0) return;
  const s = spring(k, { freq: 2.4, damping: 0.36 });
  const sc = lerp(2.2, 1, s);
  const rot = lerp(-0.55, -0.06, s);
  const text = `${versionLabel(data)} “${codename(data)}”`;
  const m = measureText(ctx, text, { font: FAMILY.display, size: STAMP_SIZE });
  const w = m.width + 88;
  const h = 108;
  ctx.save();
  ctx.globalAlpha = clamp(k * 40);
  ctx.translate(0, STAMP_Y);
  ctx.rotate(rot);
  ctx.scale(sc, sc);
  setShadow(ctx, { color: 'rgba(0,0,0,0.55)', blur: 32, dy: 14 });
  fillRoundRect(ctx, -w / 2, -h / 2, w, h, 26, PALETTE.gold);
  clearShadow(ctx);
  ctx.setLineDash([12, 9]);
  strokeRoundRect(ctx, -w / 2 + 14, -h / 2 + 14, w - 28, h - 28, 16, withAlpha(PALETTE.bark, 0.7), 3);
  ctx.setLineDash([]);
  drawText(ctx, text, 0, 0.35 * STAMP_SIZE, { font: FAMILY.display, size: STAMP_SIZE, color: PALETTE.bark, align: 'center' });
  ctx.restore();
}

// The two moves of the split, each a spring from 0 to 1 (0 until it starts). Sideways first, so
// the lockup and the terminal are never level and overlapping; then the vertical move.
function splitAt(t) {
  return {
    across: spring(Math.max(0, t - TAG_T), { freq: 2.4, damping: 0.85 }), // lockup left, terminal right
    up: spring(Math.max(0, t - RISE_T), { freq: 2.2, damping: 0.8 }), // terminal up, lockup down
  };
}

// The lockup at time t: the hit, then the centred group (the lift, eased), then the left column.
function lockupAt(t, sp) {
  const L = inOutCubic(progress(t, LIFT_T, PILL_T));
  const x = lerp(HERO0.x, GROUP_HERO.x, L);
  const y = lerp(HERO0.y, GROUP_HERO.y, L);
  const s = lerp(HERO0.s, GROUP_HERO.s, L);
  return { x: lerp(x, LEFT_HERO.x, sp.across), y: lerp(y, LEFT_HERO.y, sp.up), s };
}

// The terminal's box at time t: centred under the lockup, across to the right column, then up.
// Its arrival from the right is added in drawTerminal.
function pillBoxAt(sp) {
  return {
    x: lerp(PILL_GROUP.x, PILL_RIGHT.x, sp.across),
    y: lerp(PILL_GROUP.y, PILL_RIGHT.y, sp.up),
  };
}

function drawHero(ctx, t, data, lock) {
  const { lift, squash } = hopAt(t);
  ctx.save();
  ctx.translate(lock.x, lock.y);
  ctx.scale(lock.s, lock.s);

  // The shockwave from the final hit: a ring on the cap line. It sits behind the letters and
  // behind Spud, with a soft halo under a crisp edge.
  const u = t / 0.8;
  if (u > 0 && u < 1) {
    const r = lerp(30, 600, outExpo(u));
    const a = 0.6 * Math.pow(1 - u, 1.6);
    drawShock(ctx, 0, CONTACT_Y, r, a * 0.4, 26 * (1 - u) + 4);
    drawShock(ctx, 0, CONTACT_Y, r, a, 6 * (1 - u) + 1.5);
  }

  drawWordmark(ctx, t, lock.s);

  // Contact shadow on the cap line: it shrinks as Spud rises.
  const sh = 1 - 0.3 * (lift / HOP);
  groundShadow(ctx, 0, CONTACT_Y + 3, 170 * sh, 20 * sh, 0.55, PALETTE.night);

  const vs = volumeSquash(squash);
  drawSpud(ctx, {
    x: 0,
    y: CONTACT_Y - lift,
    size: SPUD_SIZE,
    squashX: vs.squashX,
    squashY: vs.squashY,
    blink: blinkAt(t),
    look: lookAt(t),
    mouth: mouthAt(t),
    sprout: sproutAt(t),
    rotation: swayAt(t),
    cheeks: 1,
  });

  // The impact: chips and sparks fly out of the contact point.
  drawBurst(ctx, CHIPS, t, { colors: CHIP_COLORS });
  drawBurst(ctx, SPARKS, t, { colors: SPARK_COLORS });

  drawStamp(ctx, t, data);
  ctx.restore();
}

// ---- right column -------------------------------------------------------------------------

// The sign-off: two lines of gold Display, each letter drops in with a spring (2 frames apart).
function drawTagline(ctx, t, drift) {
  let off = 0;
  TAG_LINES.forEach((text, li) => {
    const base = off;
    drawTextLetters(
      ctx,
      text,
      RX,
      TAG_Y[li] + drift,
      (c, m) => {
        const k = t - TAG_T - (base + m.i) * (2 / 60);
        if (k <= 0) return false;
        const s = spring(k, { freq: 2.4, damping: 0.42 });
        c.globalAlpha *= clamp(k * 30); // multiplies the sign-off's fade-out
        c.translate(0, (1 - s) * -70);
        c.translate(m.cx, m.cy);
        c.rotate((1 - s) * 0.26 * (m.i % 2 ? -1 : 1));
        const sc = 0.5 + 0.5 * s;
        c.scale(sc, sc);
        c.translate(-m.cx, -m.cy);
        for (let d = TAG_DEPTH; d >= 1; d--) {
          c.fillStyle = TAG_COLS[d - 1];
          c.fillText(m.ch, d * 0.5, d * 0.9);
        }
        c.fillStyle = PALETTE.gold;
        c.fillText(m.ch, 0, 0);
        return false;
      },
      { font: FAMILY.display, size: TAG_SIZE, color: PALETTE.gold, align: 'left' },
    );
    off += text.length;
  });

  // Light sweep: once the letters have settled, a pale band of light crosses the sign-off on the
  // beat. The band is a gradient over the same glyphs (gold everywhere else), so the sweep follows
  // the letter shapes. Nothing is drawn outside the sweep window.
  const su = progress(t, SWEEP_T, SWEEP_T + SWEEP_LEN);
  if (su > 0 && su < 1) {
    const p = lerp(-0.2, 1.2, inOutSine(su));
    const hi = Math.sin(Math.PI * su); // 0 at both ends, so the band fades in and out
    const peak = mix(PALETTE.gold, PALETTE.cream, 0.9 * hi);
    const g = ctx.createLinearGradient(RX, 0, RX + SIGN_W, 0);
    g.addColorStop(0, PALETTE.gold);
    g.addColorStop(clamp(p - 0.14), PALETTE.gold);
    g.addColorStop(clamp(p), peak);
    g.addColorStop(clamp(p + 0.14), PALETTE.gold);
    g.addColorStop(1, PALETTE.gold);
    TAG_LINES.forEach((text, li) => {
      drawText(ctx, text, RX, TAG_Y[li] + drift, { font: FAMILY.display, size: TAG_SIZE, color: g, align: 'left' });
    });
  }
}

// The mono grid, as in lib-s8-type's drawLine but at the outro's size: the first n characters of
// text from (x, y) (baseline), colors[i] the colour of character i.
function drawMono(ctx, text, colors, n, x, y, alpha) {
  if (n <= 0) return;
  ctx.save();
  ctx.font = font(FAMILY.mono, MONO);
  ctx.textBaseline = 'alphabetic';
  ctx.textAlign = 'left';
  ctx.letterSpacing = '0px';
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  let i = 0;
  while (i < n) {
    const c = colors[i];
    let j = i + 1;
    while (j < n && colors[j] === c) j++;
    ctx.fillStyle = c;
    ctx.fillText(text.slice(i, j), x + i * MONO_ADV, y);
    i = j;
  }
  ctx.restore();
}

// A block caret covering one character cell, its baseline at y.
function drawCaretAt(ctx, x, y, color, alpha) {
  if (alpha <= 0.002) return;
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  ctx.fillStyle = color;
  ctx.fillRect(x, y - MONO * 0.74, MONO_ADV, MONO * 0.98);
  ctx.restore();
}

// The pill terminal: it slides in from the right on a spring, types two commands, and carets.
function drawTerminal(ctx, t, box, drift) {
  const k = t - PILL_T;
  if (k <= 0) return;
  const s = spring(k, { freq: 2.1, damping: 0.8 });
  const alpha = clamp(k * 14);
  ctx.save();
  ctx.translate((1 - s) * PILL_FROM, drift);
  drawPill(ctx, box.x, box.y, PILL_W, PILL_H, alpha);

  const promptX = box.x + PAD_X;
  const cmdX = promptX + 2 * MONO_ADV;
  let active = null;
  for (const line of CMD) {
    if (t < line.start - 0.1) continue;
    active = line;
    drawMono(ctx, '$ ', [PALETTE.leaf, PALETTE.leaf], 2, promptX, box.y + line.dy, alpha);
    drawMono(ctx, line.text, line.colors, visibleAt(line.sched, t), cmdX, box.y + line.dy, alpha);
  }
  if (active) {
    const n = visibleAt(active.sched, t);
    const typing = n < active.text.length;
    // Solid while typing, then it blinks on the beat.
    const on = typing || t % BEAT < BEAT / 2;
    drawCaretAt(ctx, cmdX + n * MONO_ADV, box.y + active.dy, PALETTE.gold, on ? alpha : 0);
  }
  ctx.restore();
}

// The link: slides in on the beat, then its gold underline draws left to right.
function drawLink(ctx, t, drift) {
  const k = t - LINK_T;
  if (k <= 0) return;
  const s = outExpo(clamp(k / 0.45));
  const x = RX - 28 * (1 - s);
  const y = LINK_Y + drift;
  const alpha = clamp(k * 12);
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  drawText(ctx, LINK_HEAD, x, y, { font: FAMILY.mono, size: MONO, color: withAlpha(PALETTE.straw, 0.8), align: 'left' });
  drawText(ctx, LINK_REPO, x + LINK_HEAD.length * MONO_ADV, y, { font: FAMILY.mono, size: MONO, color: PALETTE.gold, align: 'left' });
  ctx.restore();
  const u = outCubic(progress(t, LINK_T + 0.05, LINK_T + 0.5));
  if (u > 0.001) {
    // The underline starts where the text is now (it slides in with the text).
    ctx.save();
    ctx.strokeStyle = PALETTE.ember;
    ctx.lineWidth = 4;
    ctx.lineCap = 'round';
    ctx.beginPath();
    ctx.moveTo(x, y + 0.42 * MONO);
    ctx.lineTo(x + (LINK_HEAD.length + LINK_REPO.length) * MONO_ADV * u, y + 0.42 * MONO);
    ctx.stroke();
    ctx.restore();
  }
}

// The soil band with sprouts, one per 16th note from 67.0. The sprouts share the sign-off's fade.
function drawGarden(ctx, t, alpha) {
  drawSoil(ctx, 1);
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  for (const sp of SPROUTS) {
    const age = t - sp.t0;
    const g = outCubic(clamp(age / 0.42));
    if (g > 0.001) {
      const lean = sp.lean + 0.05 * Math.sin(t * 1.7 + sp.seed);
      drawSprout(ctx, sp.x, soilY(sp.x) + 4, sp.h, g, lean * g);
    }
    if (age > 0 && age < 0.45) drawBurst(ctx, sp.crumbs, age, { colors: CRUMB_COLORS });
  }
  ctx.restore();
}

// The closing iris: night everywhere except a soft circle centred on Spud (cx, cy). The circle
// shrinks onto him from 6.90, and the frame is solid night from 7.80 (71.8).
function drawIris(ctx, t, cx, cy) {
  const p = progress(t, IRIS[0], IRIS[1]);
  if (p <= 0) return;
  if (p >= 1) {
    ctx.fillStyle = PALETTE.night;
    ctx.fillRect(0, 0, W, H);
    return;
  }
  const r = IRIS_R0 * (1 - inOutSine(p));
  const soft = Math.min(IRIS_SOFT, r); // the edge narrows with the circle, so it closes cleanly
  const g = ctx.createRadialGradient(cx, cy, Math.max(0, r - soft), cx, cy, r + soft);
  g.addColorStop(0, withAlpha(PALETTE.night, 0));
  g.addColorStop(1, PALETTE.night);
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, W, H);
}

// ---- cues (global seconds) -----------------------------------------------------------------

function buildCues() {
  const out = [];
  const add = (local, sfx, gain, pan = 0) => out.push({ t: START + local, sfx, gain, pan });
  add(0, 'impact', 1.0, 0); // the final hit
  add(0, 'boing', 0.4, 0); // Spud lands
  add(BEAT, 'pop', 0.7, 0); // the stamp slams on the beat
  add(PILL_T, 'whoosh', 0.5, 0.5); // the terminal arrives
  for (const line of CMD) {
    line.sched.times.forEach((tau, i) => {
      out.push({ t: frameTime(START + tau), sfx: 'type', gain: 0.3, pan: line.pan + (hash01(i, line.seed * 101 + 9) - 0.5) * 0.3 });
    });
  }
  add(TAG_T, 'ding', 0.5, 0); // Go plant something.
  for (const sp of SPROUTS) add(sp.t0, 'pop', 0.22, sp.pan);
  add(LINK_T, 'pop', 0.4, 0.25); // the link
  return out.sort((a, b) => a.t - b.t);
}

// ---- scene --------------------------------------------------------------------------------

export default {
  id: 's8-outro',
  start: START,
  end: END,
  cues: buildCues(),
  draw(ctx, t, info) {
    if (t < 0 || t > DUR) return;
    const data = info.data;
    const fx = info.fx;

    // The final hit: a short shake and a two-frame flash.
    if (t < 0.15) fx.shake(12 * (1 - t / 0.15), 3);
    if (t < 1.9 / 60) fx.flash(0.6, PALETTE.cream);

    const sp = splitAt(t);
    const lock = lockupAt(t, sp);
    const box = pillBoxAt(sp);
    const dX = lock.x - HERO0.x; // how far the lockup has moved (px), for the parallax
    const out = progress(t, SIGN_OUT[0], SIGN_OUT[1]);
    const signA = 1 - inQuad(out); // the sign-off fades out (an exit: ease in)
    const signDrift = -36 * inQuad(out); // and drifts up while it fades

    // A slow camera push over the sign-off hold (2 percent by 71.0), so the held frames keep moving.
    // The background fill covers the frame at every scale >= 1, so no edge shows.
    const push = 1 + 0.02 * inOutSine(progress(t, 4.0, 7.0));
    ctx.translate(W / 2, H / 2);
    ctx.scale(push, push);
    ctx.translate(-W / 2, -H / 2);

    // Background, far to near.
    drawBase(ctx);
    const glowA = 0.3 + 0.16 * Math.exp(-4 * t);
    drawGlow(ctx, lock.x, lock.y - 280 * lock.s, 1000 * lock.s, glowA);
    drawChipField(ctx, t, dX * 0.15, 1);
    drawStars(ctx, t, dX * 0.35, 1);
    drawGarden(ctx, t, signA);

    // The hero, then the sign-off (headline, terminal, link), which fades out as one.
    drawHero(ctx, t, data, lock);
    if (signA > 0.002) {
      ctx.save();
      ctx.globalAlpha = ctx.globalAlpha * signA;
      drawTagline(ctx, t, signDrift);
      drawTerminal(ctx, t, box, signDrift);
      drawLink(ctx, t, signDrift);
      ctx.restore();
    }

    // The iris closes on Spud's body, in the scene's own space (so the camera push applies to it).
    const spudY = spudMetrics(lock.x, lock.y + CONTACT_Y * lock.s, SPUD_SIZE * lock.s).bodyCentreY;
    drawIris(ctx, t, lock.x, spudY);
  },
};
