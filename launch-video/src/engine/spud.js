// Spud, the mascot, drawn as vector art from the real logo (docs/spud.svg, 64x64 viewBox).
//
// drawSpud(ctx, opts)
//   x, y        position of the FEET (bottom centre of the body). Land Spud on a line at y = line.
//   size        px width of the 64-unit viewBox (default 256). Body is ~0.73 * size wide.
//   squashX/Y   squash-and-stretch factors about the feet. Keep volume: squashX * squashY ~ 1.
//   squash      shorthand: squash = a gives squashX = 1 + a, squashY = 1 / (1 + a) (volume kept).
//   rotation    radians. Pivot is the feet (default) or the body centre (pivot: 'centre').
//   blink       0 = eyes open, 1 = fully closed (closed eyes become small arcs).
//   squint      0..1, squints the eyes and draws the lids.
//   look        {x, y} in -1..1: where the pupils look.
//   mouth       'smile' (default) | 'o' | 'grin' | 'flat' | 'worry' | 'none'.
//   sprout      0..1 grows the stem and the two leaves (0 = no sprout).
//   cheeks      0..1 blush strength (default 1).
//   arm         optional {side: 'right'|'left', angle}: a short cartoon arm (tapered, softly bent,
//               skin fill, same 2-unit outline as the body) with a round mitten hand and a thumb.
//               It is drawn right after the body: its skin covers the body outline where it joins,
//               and its outline is drawn only outside the body. The angle is the forearm direction,
//               in radians from the outward horizontal, negative is up
//               (-0.6 is a friendly raised hand; -PI/2 points straight up).
//   alpha       0..1 global opacity.
// Returns geometry in canvas px: {x, y, size, scale, topY, bodyCentreX, bodyCentreY,
// leftX, rightX, bottomY}.

import { Path2D } from '@napi-rs/canvas';
import { PALETTE } from './color.js';
import { clamp } from './timeline.js';
import { outBack } from './ease.js';

const VB = 64;
// Feet (bottom centre of the body) and body centre in viewBox units.
const FEET = { x: 32, y: 56 };
const CENTRE = { x: 32, y: 36.75 };

// Paths copied from docs/spud.svg.
const BODY_D = 'M9 37 C7 25 19 17 33 17.5 C47 18 56.5 26 55.5 37.5 C54.5 49 43.5 56 31 55.5 C18 55 10.5 47.5 9 37 Z';
// Everything outside the body (even-odd: the big square minus the body), used to keep the arm's outline off the body.
const OUTSIDE_BODY = new Path2D(`M-100 -100 H200 V200 H-100 Z ${BODY_D}`);
const P = {
  stem: new Path2D('M32 21 C32 16 32 13 33 9'),
  leafA: new Path2D('M33 11 C36 5 43 4 47 7 C44 12 37 14 33 11 Z'),
  leafB: new Path2D('M32.5 13 C28 9 22 9 19 11 C22 16 29 16 32.5 13 Z'),
  body: new Path2D(BODY_D),
  shine: new Path2D('M15 31 C17 25 23 21.5 30 21'),
  smile: new Path2D('M28 41 Q32.5 46 37 41'),
};
const SPOTS = [
  [17, 38, 1.8, 1.2],
  [47, 27.5, 1.6, 1.1],
  [45, 47, 2.2, 1.4],
  [22, 48.5, 1.4, 1],
  [38, 23, 1.1, 0.8],
];
const EYES = [
  { cx: 25.5, cy: 34 },
  { cx: 39.5, cy: 34 },
];
const CHEEKS = [
  [20.5, 40.5],
  [44.5, 40.5],
];

/** Geometry of Spud for a given size, without drawing. */
export function spudMetrics(x, y, size = 256, rotation = 0) {
  const s = size / VB;
  return {
    x,
    y,
    size,
    scale: s,
    topY: y + (4 - FEET.y) * s,
    bodyCentreX: x,
    bodyCentreY: y + (CENTRE.y - FEET.y) * s,
    leftX: x + (9 - FEET.x) * s,
    rightX: x + (56 - FEET.x) * s,
    bottomY: y,
    rotation,
  };
}

/** Distance from the feet up to the body centre, in px, for a given size. */
export const spudCentreOffset = (size = 256) => (FEET.y - CENTRE.y) * (size / VB);

export function drawSpud(ctx, opts = {}) {
  const {
    x = 0,
    y = 0,
    size = 256,
    squash,
    squashX: sxIn,
    squashY: syIn,
    rotation = 0,
    pivot = 'feet',
    blink = 0,
    squint = 0,
    look = { x: 0, y: 0 },
    mouth = 'smile',
    sprout = 0,
    cheeks = 1,
    arm = null,
    alpha = 1,
  } = opts;

  const s = size / VB;
  let squashX = sxIn ?? 1;
  let squashY = syIn ?? 1;
  if (squash !== undefined && sxIn === undefined && syIn === undefined) {
    squashX = 1 + squash;
    squashY = 1 / (1 + squash);
  }
  const b = clamp(blink, 0, 1);
  const sq = clamp(squint, 0, 1);
  const lx = clamp(look.x ?? 0, -1, 1) * 1.3;
  const ly = clamp(look.y ?? 0, -1, 1) * 1.1;

  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * clamp(alpha, 0, 1);
  ctx.translate(x, y);
  if (rotation !== 0) {
    if (pivot === 'centre') {
      const cy = (CENTRE.y - FEET.y) * s;
      ctx.translate(0, cy);
      ctx.rotate(rotation);
      ctx.translate(0, -cy);
    } else {
      ctx.rotate(rotation);
    }
  }
  ctx.scale(squashX, squashY); // squash and stretch about the feet
  ctx.scale(s, s);
  ctx.translate(-FEET.x, -FEET.y); // viewBox space from here on

  ctx.lineJoin = 'round';
  ctx.lineCap = 'round';

  // Sprout: stem grows from its base, leaves pop out near the tip.
  if (sprout > 0.001) {
    const g = clamp(sprout, 0, 1);
    ctx.save();
    ctx.globalAlpha *= clamp(g * 3, 0, 1);
    ctx.save();
    ctx.translate(32, 21);
    ctx.scale(1, Math.max(0.02, g));
    ctx.translate(-32, -21);
    ctx.strokeStyle = PALETTE.leafDeep;
    ctx.lineWidth = 2;
    ctx.stroke(P.stem);
    ctx.restore();
    const leafK = outBack(clamp((g - 0.35) / 0.65, 0, 1), 1.2);
    if (leafK > 0.001) {
      drawLeaf(ctx, P.leafA, PALETTE.leaf, 33, 11, leafK);
      drawLeaf(ctx, P.leafB, PALETTE.spudLeafLight, 32.5, 13, leafK);
    }
    ctx.restore();
  }

  // Body.
  ctx.fillStyle = PALETTE.skin;
  ctx.strokeStyle = PALETTE.spudStroke;
  ctx.lineWidth = 2;
  ctx.fill(P.body);
  ctx.stroke(P.body);

  // Arm: its skin covers the body outline where it joins, so it reads as one shape.
  if (arm) drawArm(ctx, arm);

  // Shine (1 unit = 1 viewBox unit) and spots.
  ctx.save();
  ctx.globalAlpha *= 0.8;
  ctx.strokeStyle = PALETTE.spudShine;
  ctx.lineWidth = 2;
  ctx.stroke(P.shine);
  ctx.restore();
  ctx.fillStyle = PALETTE.spudSpot;
  for (const [cx, cy, rx, ry] of SPOTS) {
    ctx.beginPath();
    ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
    ctx.fill();
  }

  // Cheeks.
  if (cheeks > 0) {
    ctx.save();
    ctx.globalAlpha *= 0.55 * clamp(cheeks, 0, 1);
    ctx.fillStyle = PALETTE.blush;
    for (const [cx, cy] of CHEEKS) {
      ctx.beginPath();
      ctx.ellipse(cx, cy, 3, 1.8, 0, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.restore();
  }

  // Eyes: open ellipses that squash into arcs when blinking.
  for (const e of EYES) {
    const openRy = Math.max(0.2, 3.1 * (1 - b) * (1 - 0.7 * sq));
    const px = e.cx + lx;
    const py = e.cy + ly;
    if (b < 0.98) {
      ctx.save();
      ctx.globalAlpha *= 1 - smooth(b, 0.7, 1);
      ctx.fillStyle = PALETTE.spudEye;
      ctx.beginPath();
      ctx.ellipse(px, py, 3.1, openRy, 0, 0, Math.PI * 2);
      ctx.fill();
      if (b < 0.6) {
        ctx.fillStyle = '#FFFFFF';
        ctx.beginPath();
        ctx.ellipse(px + 1.1, py - 1.1, 1.1, Math.max(0.2, 1.1 * (1 - b)), 0, 0, Math.PI * 2);
        ctx.fill();
      }
      ctx.restore();
    }
    if (b > 0.5) {
      ctx.save();
      ctx.globalAlpha *= smooth(b, 0.5, 0.9);
      ctx.strokeStyle = PALETTE.spudEye;
      ctx.lineWidth = 1.8;
      ctx.beginPath();
      ctx.moveTo(e.cx - 3, e.cy);
      ctx.quadraticCurveTo(e.cx, e.cy + 2.6, e.cx + 3, e.cy);
      ctx.stroke();
      ctx.restore();
    }
    if (sq > 0.05) {
      // Lid line across the top of the eye.
      ctx.save();
      ctx.globalAlpha *= clamp(sq * 1.5, 0, 1);
      ctx.strokeStyle = PALETTE.spudEye;
      ctx.lineWidth = 1.8;
      ctx.beginPath();
      ctx.moveTo(e.cx - 3.6, e.cy - 2.6 + 1.6 * sq);
      ctx.lineTo(e.cx + 3.6, e.cy - 2.6 + 1.6 * sq);
      ctx.stroke();
      ctx.restore();
    }
  }

  // Mouth.
  drawMouth(ctx, mouth);

  ctx.restore();

  return spudMetrics(x, y, size, rotation);
}

function smooth(x, e0, e1) {
  const u = clamp((x - e0) / (e1 - e0), 0, 1);
  return u * u * (3 - 2 * u);
}

function drawLeaf(ctx, path, fill, bx, by, k) {
  ctx.save();
  ctx.translate(bx, by);
  ctx.scale(k, k);
  ctx.translate(-bx, -by);
  ctx.fillStyle = fill;
  ctx.strokeStyle = PALETTE.leafDeep;
  ctx.lineWidth = 1.2;
  ctx.fill(path);
  ctx.stroke(path);
  ctx.restore();
}

// Arm geometry in viewBox units. Built for the right side; the left side mirrors it (x -> 64 - x).
const ARM = {
  rootX: 52.4, // shoulder: just inside the body edge (the edge is at x ~ 54.9 at y = 41)
  rootY: 41,
  upperLen: 7, // shoulder to elbow
  foreLen: 8.5, // elbow to hand centre
  reach: 0.6, // the upper arm uses this fraction of the arm angle, so it reaches out more level (a soft bend)
  wRoot: 5.2, // limb width at the shoulder (its root is hidden by the body)
  wWrist: 4.2, // limb width at the wrist (tapered)
  handR: 3.6, // round mitten hand
  thumbR: 1.6, // tiny thumb
  outline: 4, // stroke width before the fill: 2 units show outside the shape, like the body outline
};

/**
 * Cartoon arm: a short, soft, tapered limb with a round mitten hand and a thumb.
 * It is drawn right after the body. Its skin covers the body outline where it joins, and its outline
 * is only drawn outside the body, so the arm reads as growing out of the body edge with no line
 * across the body. Each part is stroked first and filled second: the fill hides the inner half of
 * every stroke and the seams between the limb, hand and thumb, so the arm has one outline.
 */
function drawArm(ctx, arm) {
  paintArm(ctx, arm.side === 'left', arm.angle ?? -0.6);
}

function paintArm(ctx, mirror, angle) {
  const { rootX, rootY, upperLen, foreLen, reach, wRoot, wWrist, handR, thumbR, outline } = ARM;
  const X = (x) => (mirror ? 64 - x : x); // right-side geometry -> this side

  // The forearm points where the angle says (negative is up). The upper arm reaches out more level,
  // so the arm leaves the body at a clear angle even when the hand is raised high.
  const dx = Math.cos(angle);
  const dy = Math.sin(angle);
  const ua = angle * reach;
  const ex = rootX + Math.cos(ua) * upperLen; // elbow
  const ey = rootY + Math.sin(ua) * upperLen;
  const hx = ex + dx * foreLen; // hand centre
  const hy = ey + dy * foreLen;

  // Limb: a quadratic from the shoulder to the hand with the elbow as its control point. It leaves
  // the body along the upper arm and arrives at the hand along the forearm: a soft bend, no corner.
  const N = 16;
  const lower = [];
  const upper = [];
  const highlight = []; // a track just inside the upper edge
  for (let i = 0; i <= N; i++) {
    const u = i / N;
    const px = (1 - u) * (1 - u) * rootX + 2 * (1 - u) * u * ex + u * u * hx;
    const py = (1 - u) * (1 - u) * rootY + 2 * (1 - u) * u * ey + u * u * hy;
    let tx = 2 * (1 - u) * (ex - rootX) + 2 * u * (hx - ex);
    let ty = 2 * (1 - u) * (ey - rootY) + 2 * u * (hy - ey);
    const tl = Math.hypot(tx, ty) || 1;
    tx /= tl;
    ty /= tl;
    const w = (wRoot + (wWrist - wRoot) * u) / 2;
    lower.push([X(px - ty * w), py + tx * w]);
    upper.push([X(px + ty * w), py - tx * w]);
    if (u >= 0.25 && u <= 0.8) highlight.push([X(px + ty * (w - 1.3)), py - tx * (w - 1.3)]);
  }
  const limb = new Path2D();
  limb.moveTo(lower[0][0], lower[0][1]);
  for (let i = 1; i <= N; i++) limb.lineTo(lower[i][0], lower[i][1]);
  for (let i = N; i >= 0; i--) limb.lineTo(upper[i][0], upper[i][1]);
  limb.closePath();

  // Hand: a round mitten. Thumb: a tiny bump on its upper side, a little back toward the wrist.
  const upX = dy; // upper perpendicular of the forearm direction
  const upY = -dx;
  const hand = new Path2D();
  hand.arc(X(hx), hy, handR, 0, Math.PI * 2);
  const thumbRot = Math.atan2(upY, upX);
  const thumb = new Path2D();
  thumb.ellipse(
    X(hx + upX * (handR - 0.5) - dx * 0.8),
    hy + upY * (handR - 0.5) - dy * 0.8,
    thumbR * 1.15,
    thumbR,
    mirror ? Math.PI - thumbRot : thumbRot,
    0,
    Math.PI * 2,
  );

  ctx.save();
  ctx.lineJoin = 'round';
  ctx.lineCap = 'round';

  // Outline, drawn outside the body only.
  ctx.save();
  ctx.clip(OUTSIDE_BODY, 'evenodd');
  ctx.strokeStyle = PALETTE.spudStroke;
  ctx.lineWidth = outline;
  ctx.stroke(limb);
  ctx.stroke(hand);
  ctx.stroke(thumb);
  ctx.restore();

  // Skin over all parts. Inside the body it matches the body skin, so the joint disappears.
  ctx.fillStyle = PALETTE.skin;
  ctx.fill(limb);
  ctx.fill(hand);
  ctx.fill(thumb);

  // Subtle highlight, outside the body only: a soft stroke along the upper edge of the limb...
  ctx.save();
  ctx.clip(OUTSIDE_BODY, 'evenodd');
  ctx.save();
  ctx.globalAlpha *= 0.75;
  ctx.strokeStyle = PALETTE.spudShine;
  ctx.lineWidth = 1.1;
  ctx.beginPath();
  highlight.forEach(([x, y], i) => (i ? ctx.lineTo(x, y) : ctx.moveTo(x, y)));
  ctx.stroke();
  ctx.restore();
  // ...and a small dot on the hand.
  ctx.save();
  ctx.globalAlpha *= 0.8;
  ctx.fillStyle = PALETTE.spudShine;
  ctx.beginPath();
  ctx.ellipse(X(hx - 1.1), hy - 1.2, 0.95, 0.7, mirror ? Math.PI + 0.5 : -0.5, 0, Math.PI * 2);
  ctx.fill();
  ctx.restore();
  ctx.restore();

  ctx.restore();
}

function drawMouth(ctx, mouth) {
  if (mouth === 'none') return;
  ctx.save();
  ctx.strokeStyle = PALETTE.spudEye;
  ctx.fillStyle = PALETTE.spudEye;
  ctx.lineWidth = 2;
  if (mouth === 'o') {
    ctx.beginPath();
    ctx.ellipse(32.5, 44.5, 2, 2.6, 0, 0, Math.PI * 2);
    ctx.fill();
  } else if (mouth === 'grin') {
    ctx.beginPath();
    ctx.moveTo(25.5, 40);
    ctx.quadraticCurveTo(32.5, 52, 39.5, 40);
    ctx.closePath();
    ctx.fill();
    ctx.fillStyle = PALETTE.cream;
    ctx.fillRect(29.6, 40.3, 5.8, 1.5);
  } else if (mouth === 'flat') {
    ctx.beginPath();
    ctx.moveTo(28.5, 42.5);
    ctx.lineTo(36.5, 42.5);
    ctx.stroke();
  } else if (mouth === 'worry') {
    ctx.beginPath();
    ctx.moveTo(28, 43.5);
    ctx.quadraticCurveTo(32.5, 39.5, 37, 43.5);
    ctx.stroke();
  } else {
    ctx.stroke(P.smile);
  }
  ctx.restore();
}

/** Volume-preserving squash helper: a > 0 is wider and shorter, a < 0 is taller and thinner. */
export function volumeSquash(a) {
  return { squashX: 1 + a, squashY: 1 / (1 + a) };
}
