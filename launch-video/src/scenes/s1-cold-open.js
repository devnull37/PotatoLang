// Scene: s1-cold-open (0.0-8.0). The first line of PotatoLang, then Spud.
//
// Local time t is seconds since 0.0. Beats are 0.5 s, so the key moments sit on the grid.
//   0.00  Dark frame. A gold block cursor blinks on the beat over a drifting potato backdrop.
//   1.00  The first key press. say "hello world" types at ~14 chars/s, a key click per character.
//   2.25  Typing is done. The cursor keeps blinking on the beat.
//   3.00  Enter. The key cap goes down on the same frame, the line nudges up on a spring, the
//         output rule draws out from the centre and the real output "hello world" pops in.
//   4.00  The caption "every language starts here." fades in. A light sweep crosses the output.
//   5.50  Spud drops in from above the frame, tumbling and stretched, with a short trail.
//   6.00  He lands on the rule: boing, an impact ring, potato crumbs, and a wobble that settles.
//         The sprout grows (6.10-6.60) and his eyes come to rest on the camera.
//   6.80  Spud blinks.
//   7.00  Riser. Spud squints and hops on each beat. The camera pushes in fast towards him, with
//         motion blur and speed lines. The shake builds from 7.5.
//   8.00  Nothing is drawn. Scene 2 (the drop) takes over.
//
// Layers, back to front. The backdrop is drawn once per frame (light, potatoes, dust), then the
// floor glow and Spud's contact shadow. The foreground (speed lines, output rule, code, key cap,
// output, sweep, caption, Spud and his trail, crumbs, front dust) is drawn at each zoom copy during
// the push, and the copies are averaged for the motion blur. The corner tag is a fixed HUD line,
// drawn last and unzoomed, and it fades out as the push starts.
// Helpers: lib-s1-type.js (typing schedule) and lib-s1-set.js (backdrop, dust, scratch canvases).

import { PALETTE, withAlpha, darken } from '../engine/color.js';
import { FAMILY } from '../engine/fonts.js';
import {
  drawText,
  fillRoundRect,
  strokeRoundRect,
  groundShadow,
  setShadow,
  clearShadow,
} from '../engine/draw.js';
import { drawCodeBlock, measureMono } from '../engine/code.js';
import { drawSpud, spudCentreOffset } from '../engine/spud.js';
import { spring, outCubic, outExpo } from '../engine/ease.js';
import { W, H, beatPhase, blink, clamp, hash01, lerp, progress, smoothstep } from '../engine/timeline.js';
import { burst, drawBurst } from '../engine/particles.js';
import { loadFacts } from '../data.js';
import { keyGain, keyPan, typeSchedule, typedCount } from './lib-s1-type.js';
import { drawBackdrop, drawFrontDust, getScratch } from './lib-s1-set.js';

// A 0..1 ramp that starts at `start` and lasts `dur` seconds (progress() takes an end time).
const ramp = (t, start, dur) => progress(t, start, start + dur);

const START = 0;
const END = 8;
const DUR = END - START;

// Storyboard fallbacks (used only when data/facts.json is missing).
const FALLBACK_CODE = 'say "hello world"';
const FALLBACK_OUTPUT = 'hello world\n';

// Key moments, local seconds. (Typing starts at 1.0, see lib-s1-type.js.)
const T_ENTER = 3.0;
const T_CAPTION = 4.0;
const T_GLINT = 4.25;
const GLINT_DUR = 0.6;
const T_FALL = 5.5;
const T_LAND = 6.0;
const T_BLINK = 6.8;
const T_PUSH = 7.0;
const T_CUT = 8.0;

// Layout, px (logical 1920 x 1080). After Enter the stack is: code, Spud on the rule, output,
// caption. The code sits 40 px above Spud's sprout, and Spud's feet sit on the rule.
const FONT_PX = 64;
const LINE_H = 96;
const Y_CODE_0 = 557; // code baseline while it is alone (block centred)
const Y_CODE = 375; // code baseline after Enter (nudged up 182 px)
const SPUD_SIZE = 250; // 203 px from feet to sprout tip
const Y_RULE = 635; // top of the output rule. Spud's feet land here.
const RULE_W = 560;
const RULE_H = 5;
const Y_OUT = 731; // output baseline
const Y_CAP = 821; // caption baseline
const KEY_X = 1340;
const KEY_W = 190;
const KEY_H = 84;
const FOCAL = { x: W / 2, y: Y_RULE - spudCentreOffset(SPUD_SIZE) }; // Spud's body centre
const FALL_Y0 = -270; // Spud's feet when the drop starts (his whole body is above the top edge)

const PUSH_ZOOM = 2.1; // the camera ends at 1 + PUSH_ZOOM = 3.1x
const PUSH_K = 4.5; // exponential ease: slow at first, then fast
const SHUTTER = 1 / 120; // 180-degree shutter: half a frame of camera motion is smeared
const STEP_PX = 2.5; // most smear allowed between two neighbouring copies (no visible steps)
const MAX_SAMPLES = 12; // cost cap: each copy redraws the foreground
const CORNER_PX = Math.hypot(Math.max(FOCAL.x, W - FOCAL.x), Math.max(FOCAL.y, H - FOCAL.y));

// Crumbs from the landing (potato-chip wedges). Built once, drawn analytically.
const CRUMBS = burst({
  seed: 6,
  x: W / 2,
  y: Y_RULE,
  count: 16,
  speed: 420,
  spread: Math.PI * 0.8,
  angle: -Math.PI / 2,
  gravity: 1600,
  life: 0.5,
  lifeJitter: 0.3,
  kind: 'chip',
  size: 13,
  spin: 9,
});
const CRUMB_COLORS = [PALETTE.skin, PALETTE.gold, PALETTE.amber, PALETTE.spudSpot];

// Earlier poses drawn behind Spud while he falls: [frames back, alpha].
const TRAIL = [
  [1, 0.26],
  [2, 0.16],
  [3, 0.09],
  [4, 0.04],
];

// Camera: 1x until the riser, then an exponential push to 3.1x at the cut.
function cameraZoom(t) {
  const u = clamp((t - T_PUSH) / (T_CUT - T_PUSH), 0, 1);
  if (u <= 0) return 1;
  return 1 + (PUSH_ZOOM * (Math.exp(PUSH_K * u) - 1)) / (Math.exp(PUSH_K) - 1);
}

// How many zoom copies this frame needs. The smear at the farthest corner is
// (distance * zoom speed / zoom) * shutter. Copies are spaced at most STEP_PX apart.
function sampleCount(t) {
  const h = 1e-3;
  const dz = (cameraZoom(t + h) - cameraZoom(t - h)) / (2 * h); // zoom per second
  const smearPx = ((CORNER_PX * Math.abs(dz)) / cameraZoom(t)) * SHUTTER;
  return clamp(Math.ceil(smearPx / STEP_PX), 2, MAX_SAMPLES);
}

// Where the code baseline is (it nudges up on a spring at Enter).
function codeBaseline(t) {
  return lerp(Y_CODE_0, Y_CODE, spring(t - T_ENTER, { freq: 2.2, damping: 0.62 }));
}

// Advance and vertical metrics of the code font, plus the baseline offset inside one line box
// (the same arithmetic drawCodeBlock uses, so the caret lands on the text).
function monoMetrics(ctx) {
  const m = measureMono(ctx, FONT_PX, FAMILY.mono);
  return { ...m, baseOff: (LINE_H - (m.ascent + m.descent)) / 2 + m.ascent };
}

// Row and column of the n-th typed character (n counts across lines, with one unit per newline).
function locate(lines, n) {
  let k = n;
  for (let i = 0; i < lines.length; i++) {
    const len = lines[i].length;
    if (k <= len || i === lines.length - 1) return { line: i, col: Math.min(k, len) };
    k -= len + 1;
  }
  return { line: 0, col: 0 };
}

// Spud's pose at time t: height of his feet, squash, tilt, face and sprout.
// Squash is applied about the feet inside drawSpud, so the feet stay on the rule at impact.
function spudState(t) {
  const fall = ramp(t, T_FALL, T_LAND - T_FALL);
  const rise = ramp(t, T_PUSH, 1);
  // Riser hop: he leaves the rule on the beat and lands back on it on the next beat.
  const hop = t >= T_PUSH ? rise * 14 * Math.sin(Math.PI * beatPhase(t)) ** 2 : 0;
  let feet = Y_RULE - hop;
  let squash = 0;
  let rot = 0;
  if (t < T_LAND) {
    const g = fall * fall; // gravity: he speeds up as he falls
    feet = lerp(FALL_Y0, Y_RULE, g);
    squash = -0.2 * g; // stretched by the speed of the drop
    rot = 0.45 * (1 - fall) * Math.sin(2 * Math.PI * 1.1 * (t - T_FALL)); // tumbling, settling upright
  } else {
    const tau = t - T_LAND;
    squash = 0.36 * Math.exp(-5.2 * tau) * Math.cos(2 * Math.PI * 2.1 * tau); // boing, volume kept
    rot = 0.06 * Math.exp(-4 * tau) * Math.sin(2 * Math.PI * 2.4 * tau); // follow-through wobble
  }
  squash += rise * 0.05 * Math.exp(-beatPhase(t) * 6); // a little squash on each beat of the riser
  rot += rise * 0.05 * Math.sin(2 * Math.PI * 2 * (t - T_PUSH));
  const blinkAmt = t >= T_BLINK && t < T_BLINK + 0.14 ? Math.sin((Math.PI * (t - T_BLINK)) / 0.14) : 0;
  const squint = 0.8 * smoothstep(T_PUSH, T_PUSH + 0.6, t);
  const lookY = -0.5 * (1 - outCubic(ramp(t, T_LAND, 0.25)));
  return {
    feet,
    squash,
    rot,
    fall,
    blink: blinkAmt,
    squint,
    look: { x: 0, y: lookY },
    mouth: t < T_LAND + 0.25 ? 'o' : 'smile', // surprised on impact, then smiles
    sprout: outCubic(ramp(t, T_LAND + 0.1, 0.5)),
  };
}

// Gold light behind Spud. It warms after the landing and pulses softly on the beat.
function haloAlpha(t) {
  const pulse = Math.exp(-beatPhase(t) * 6);
  return (0.12 + 0.08 * ramp(t, T_LAND, 0.5)) * (0.85 + 0.15 * pulse);
}

// Radial streaks from the focal point as the camera pushes in.
function drawSpeedLines(c, t) {
  const k = ramp(t, 7.2, 0.7);
  if (k <= 0) return;
  c.save();
  c.lineCap = 'round';
  for (let i = 0; i < 56; i++) {
    const a = hash01(i, 301) * Math.PI * 2;
    const r0 = 430 + hash01(i, 302) * 300;
    const len = 90 + hash01(i, 303) * 220;
    const alpha = k * (0.12 + 0.2 * hash01(i, 305));
    const x0 = FOCAL.x + Math.cos(a) * r0;
    const y0 = FOCAL.y + Math.sin(a) * r0;
    const x1 = FOCAL.x + Math.cos(a) * (r0 + len * k);
    const y1 = FOCAL.y + Math.sin(a) * (r0 + len * k);
    c.strokeStyle = withAlpha(PALETTE.cream, alpha);
    c.lineWidth = 1.5 + 3 * hash01(i, 306);
    c.beginPath();
    c.moveTo(x0, y0);
    c.lineTo(x1, y1);
    c.stroke();
  }
  c.restore();
}

// The soft light on the floor under the output rule (drawn in the ground pass, see drawGround).
// A radial gradient squashed onto the line: blurred shadows are costly once the frame is zoomed,
// and hard-edged bands read as a dark stripe.
function drawRuleGlow(c, t) {
  const k = outExpo(ramp(t, T_ENTER + 0.03, 0.5));
  if (k <= 0.001) return;
  const R = (RULE_W * k) / 2 + 90;
  c.save();
  c.translate(W / 2, Y_RULE + RULE_H / 2);
  c.scale(1, 0.14);
  const g = c.createRadialGradient(0, 0, 0, 0, 0, R);
  g.addColorStop(0, withAlpha(PALETTE.gold, 0.26));
  g.addColorStop(0.55, withAlpha(PALETTE.gold, 0.08));
  g.addColorStop(1, withAlpha(PALETTE.gold, 0));
  c.fillStyle = g;
  c.fillRect(-R, -R, 2 * R, 2 * R);
  c.restore();
}

// The output rule: a gold line that draws out from the centre. Spud lands on it.
function drawRule(c, t) {
  const k = outExpo(ramp(t, T_ENTER + 0.03, 0.5));
  if (k <= 0.001) return;
  const w = RULE_W * k;
  fillRoundRect(c, W / 2 - w / 2, Y_RULE, w, RULE_H, RULE_H / 2, PALETTE.gold);
}

// Floor layer: the rule's glow and Spud's contact shadow. They are soft and dim, so they are
// drawn once per frame behind the foreground, not inside the motion-blur copies (where their
// low-alpha gradients would quantise into colour bands).
function drawGround(c, t, zoom) {
  c.save();
  if (zoom !== 1) {
    c.translate(FOCAL.x, FOCAL.y);
    c.scale(zoom, zoom);
    c.translate(-FOCAL.x, -FOCAL.y);
  }
  drawRuleGlow(c, t);
  if (t >= T_FALL) {
    // Contact shadow on the rule, growing as he comes down.
    const s = spudState(t);
    const near = smoothstep(FALL_Y0 + 150, Y_RULE, s.feet);
    if (near > 0) {
      groundShadow(c, W / 2, Y_RULE + 3, 110 + 40 * Math.max(0, s.squash), 12, 0.55 * near, PALETTE.night);
    }
  }
  c.restore();
}

// The typed line, with a block caret. Returns where the line is, for the key cap.
function drawCode(c, t, S, M) {
  const yB = codeBaseline(t);
  const n = typedCount(S.sched, t);
  const total = S.sched.at.length;
  const maxLen = S.codeLines.reduce((m, l) => Math.max(m, l.length), 0);
  const codeX = W / 2 - (maxLen * M.adv) / 2;

  c.save();
  drawCodeBlock(c, {
    lines: S.codeLines,
    lang: 'potato',
    x: codeX,
    y: yB - M.baseOff,
    fontSize: FONT_PX,
    lineHeight: LINE_H,
    font: FAMILY.mono,
    visibleChars: n,
    cursor: null,
  });
  c.restore();

  // Block caret: solid while typing, then blinks on the beat. Gone after Enter.
  const typing = n > 0 && n < total;
  if (t < T_ENTER && (typing || blink(t))) {
    const { line, col } = locate(S.codeLines, n);
    const cx = codeX + col * M.adv;
    const base = yB + line * LINE_H;
    c.save();
    setShadow(c, { color: withAlpha(PALETTE.gold, 0.6), blur: 26, dy: 0 });
    c.fillStyle = PALETTE.gold;
    c.fillRect(cx, base - M.ascent, M.adv, M.ascent + M.descent);
    c.restore();
  }
  return { codeX, yB };
}

// A keyboard key cap at the end of the line. It goes down on Enter (3.00), springs back by 3.12.
function drawKeycap(c, t, yB) {
  const appear = spring(t - 2.35, { freq: 2.8, damping: 0.5 });
  if (appear <= 0.01 || t > 3.7) return;
  const fade = 1 - ramp(t, 3.3, 0.35);
  if (fade <= 0.01) return;
  const pt = t - T_ENTER;
  const press = pt < 0 ? 0 : pt < 0.04 ? outCubic(pt / 0.04) : 1 - outCubic(clamp((pt - 0.04) / 0.08));
  const x = KEY_X;
  const cx = x + KEY_W / 2;
  const cy = yB - 24;
  const yTop = cy - KEY_H / 2;
  const sc = 0.7 + 0.3 * appear;
  c.save();
  c.globalAlpha = c.globalAlpha * clamp(appear, 0, 1) * fade;
  c.translate(cx, cy);
  c.scale(sc, sc);
  c.translate(-cx, -cy);
  // The well under the key.
  setShadow(c, { color: 'rgba(0,0,0,0.5)', blur: 24, dy: 12 });
  fillRoundRect(c, x, yTop + 9, KEY_W, KEY_H, 20, darken(PALETTE.loam, 0.55));
  clearShadow(c);
  // The key's side (fixed), then the key top, which moves down when pressed.
  fillRoundRect(c, x, yTop + 8, KEY_W, KEY_H, 20, darken(PALETTE.bark, 0.4));
  const dy = press * 8;
  const g = c.createLinearGradient(0, yTop + dy, 0, yTop + dy + KEY_H);
  g.addColorStop(0, PALETTE.bark);
  g.addColorStop(1, PALETTE.loam);
  fillRoundRect(c, x, yTop + dy, KEY_W, KEY_H, 20, g);
  strokeRoundRect(c, x + 1.5, yTop + dy + 1.5, KEY_W - 3, KEY_H - 3, 19, withAlpha(PALETTE.gold, 0.28), 2);
  drawText(c, 'enter', cx, yTop + dy + KEY_H / 2, {
    font: FAMILY.mono,
    size: 34,
    color: PALETTE.cream,
    align: 'center',
    baseline: 'middle',
  });
  c.restore();
}

// The real output. Each letter pops up with a 2-frame stagger after the rule has drawn out.
function drawOutput(c, t, S, M) {
  let idx = 0;
  S.outLines.forEach((line, j) => {
    const left = W / 2 - (line.length * M.adv) / 2;
    const base = Y_OUT + j * LINE_H;
    for (let i = 0; i < line.length; i++, idx++) {
      const u = ramp(t, T_ENTER + 0.12 + idx * (2 / 60), 0.26);
      if (u <= 0) continue;
      const e = outCubic(u);
      drawText(c, line[i], left + i * M.adv, base + (1 - e) * 16, {
        font: FAMILY.mono,
        size: FONT_PX,
        color: PALETTE.cream,
        alpha: e,
      });
    }
  });
}

// A light sweep: a warm band of light crosses the finished output. The output glyphs are drawn
// again with a gradient fill that is opaque in the middle of the band and clear at its edges, so
// the cream text turns to a gold sheen as the band passes. Only the glyphs change.
function drawGlint(c, t, S, M) {
  const u = ramp(t, T_GLINT, GLINT_DUR);
  if (u <= 0 || u >= 1) return;
  const e = u * u * (3 - 2 * u);
  const widest = S.outLines.reduce((m, l) => Math.max(m, l.length), 0) * M.adv;
  const bw = 120; // half-width of the band
  const cx = lerp(W / 2 - widest / 2 - bw, W / 2 + widest / 2 + bw, e);
  const sheen = '#FFE7A0';
  const g = c.createLinearGradient(cx - bw, 0, cx + bw, 0);
  g.addColorStop(0, withAlpha(sheen, 0));
  g.addColorStop(0.5, withAlpha(sheen, 0.9));
  g.addColorStop(1, withAlpha(sheen, 0));
  S.outLines.forEach((line, j) => {
    const left = W / 2 - (line.length * M.adv) / 2;
    drawText(c, line, left, Y_OUT + j * LINE_H, { font: FAMILY.mono, size: FONT_PX, color: g });
  });
}

// The caption: small and dim, fades in under the output.
function drawCaption(c, t) {
  const u = ramp(t, T_CAPTION, 0.6);
  if (u <= 0) return;
  const e = outCubic(u);
  drawText(c, 'every language starts here.', W / 2, Y_CAP + (1 - e) * 12, {
    font: FAMILY.inter,
    size: 38,
    color: PALETTE.straw,
    align: 'center',
    alpha: 0.62 * e,
  });
}

// Spud: the drop, the landing, the blink, the squint and the riser hop.
function drawSpudStage(c, t) {
  if (t < T_FALL) return;
  const s = spudState(t);

  // Impact ring on the rule.
  const tau = t - T_LAND;
  if (tau >= 0 && tau < 0.42) {
    const k = tau / 0.42;
    const rx = 70 + 190 * outExpo(k); // stays above the output line
    c.save();
    c.globalAlpha = c.globalAlpha * (1 - k) ** 1.5 * 0.9;
    c.strokeStyle = PALETTE.gold;
    c.lineWidth = 2 + 6 * (1 - k);
    c.beginPath();
    c.ellipse(W / 2, Y_RULE + 2, rx, rx * 0.16, 0, 0, Math.PI * 2);
    c.stroke();
    c.restore();
  }

  // Motion trail while he falls: earlier poses, fading out.
  if (s.fall < 1) {
    for (const [k, a] of TRAIL) {
      const tg = t - k / 60;
      if (tg < T_FALL) continue;
      const g = spudState(tg);
      drawSpud(c, {
        x: W / 2,
        y: g.feet,
        size: SPUD_SIZE,
        squashX: 1 + g.squash,
        squashY: 1 / (1 + g.squash),
        rotation: g.rot,
        pivot: 'centre',
        mouth: 'o',
        look: { x: 0, y: -0.5 },
        alpha: a,
      });
    }
  }

  drawSpud(c, {
    x: W / 2,
    y: s.feet,
    size: SPUD_SIZE,
    squashX: 1 + s.squash,
    squashY: 1 / (1 + s.squash),
    rotation: s.rot,
    pivot: 'centre',
    blink: s.blink,
    squint: s.squint,
    look: s.look,
    mouth: s.mouth,
    sprout: s.sprout,
  });

  drawBurst(c, CRUMBS, t - T_LAND, { colors: CRUMB_COLORS });
}

// Small corner tag with the real version and codename. A fixed HUD line, so it is not zoomed.
// It fades out as the camera pushes, so it never sits on top of the zoomed output.
function drawCorner(c, t, S) {
  if (!S.tag) return;
  const u = ramp(t, 0.5, 0.6);
  if (u <= 0) return;
  const hud = 1 - ramp(t, T_PUSH - 0.2, 0.4);
  if (hud <= 0.01) return;
  drawText(c, S.tag, 96, H - 96, {
    font: FAMILY.mono,
    size: 34,
    color: PALETTE.straw,
    alpha: 0.42 * outCubic(u) * hud,
  });
}

// The whole foreground for one time. With zoom != 1 it is scaled about the focal point.
function drawFG(c, t, S, M, zoom) {
  c.save();
  if (zoom !== 1) {
    c.translate(FOCAL.x, FOCAL.y);
    c.scale(zoom, zoom);
    c.translate(-FOCAL.x, -FOCAL.y);
  }
  drawSpeedLines(c, t);
  drawRule(c, t);
  const { yB } = drawCode(c, t, S, M);
  drawKeycap(c, t, yB);
  drawOutput(c, t, S, M);
  drawGlint(c, t, S, M);
  drawCaption(c, t);
  drawSpudStage(c, t);
  drawFrontDust(c, t);
  c.restore();
}

// Data for this frame: the real hello snippet and version, with storyboard fallbacks.
function sceneData(data) {
  const hello = data?.snippets?.hello ?? {};
  const code = hello.code ?? FALLBACK_CODE;
  const output = (hello.output ?? FALLBACK_OUTPUT).replace(/\n+$/, '');
  const tag = data?.version && data?.codename ? `potato ${data.version}  ·  ${data.codename}` : null;
  return {
    codeLines: code.split('\n'),
    outLines: output.split('\n'),
    sched: typeSchedule(code),
    tag,
  };
}

export default {
  id: 's1-cold-open',
  start: START,
  end: END,

  // Key-click cues, one per typed character, plus Enter, the Spud landing and the riser.
  // Built from the same typing schedule as the picture (facts.json, with the storyboard text as fallback).
  get cues() {
    let code = FALLBACK_CODE;
    try {
      code = loadFacts().snippets.hello.code ?? code;
    } catch {
      // No facts yet: keep the storyboard text.
    }
    const sched = typeSchedule(code);
    const round = (x) => Math.round(x * 1e4) / 1e4;
    return [
      ...sched.at.map((t, i) => ({ t: round(t), sfx: 'type', gain: keyGain(i), pan: keyPan(i) })),
      { t: T_ENTER, sfx: 'click', gain: 0.85 },
      { t: T_ENTER + 0.12, sfx: 'pop', gain: 0.3 },
      { t: T_LAND, sfx: 'boing', gain: 0.9 },
      { t: T_PUSH, sfx: 'riser', gain: 0.8 },
    ];
  },

  draw(ctx, t, info) {
    // Nothing at or after 8.0: scene 2 owns that frame.
    if (t < 0 || t >= DUR) return;
    const S = sceneData(info.data);
    const M = monoMetrics(ctx);
    const halo = { alpha: haloAlpha(t) };

    // Camera shake: a small one on the landing, a building one into the cut.
    if (t >= T_LAND && t < T_LAND + 0.13) info.fx.shake(4.5 * (1 - (t - T_LAND) / 0.13), 3);
    if (t >= T_PUSH + 0.5) info.fx.shake(5 * ramp(t, T_PUSH + 0.5, 0.5) ** 2, 7);

    const z = cameraZoom(t);
    if (z <= 1) {
      drawBackdrop(ctx, t, 1, FOCAL, halo);
      drawGround(ctx, t, 1);
      drawFG(ctx, t, S, M, 1);
      drawCorner(ctx, t, S);
      return;
    }

    // Push-in with motion blur. The backdrop and the floor glow are drawn once, sharp, at this
    // frame's zoom. The foreground is drawn at N zoom copies across the shutter, and the copies
    // are averaged in premultiplied space ('lighter' with weight 1/N), so overlapping pieces stay
    // exact. The average is then laid over the backdrop.
    const { fg, acc } = getScratch();
    drawBackdrop(ctx, t, z, FOCAL, halo);
    drawGround(ctx, t, z);
    const N = sampleCount(t);
    acc.ctx.clearRect(0, 0, W, H);
    for (let k = 0; k < N; k++) {
      const tk = t - (SHUTTER * k) / (N - 1);
      fg.ctx.clearRect(0, 0, W, H);
      drawFG(fg.ctx, tk, S, M, cameraZoom(tk));
      acc.ctx.save();
      acc.ctx.globalCompositeOperation = 'lighter';
      acc.ctx.globalAlpha = 1 / N;
      acc.ctx.drawImage(fg.canvas, 0, 0, W, H);
      acc.ctx.restore();
    }
    ctx.save();
    ctx.drawImage(acc.canvas, 0, 0, W, H);
    ctx.restore();
    drawCorner(ctx, t, S);
  },
};
