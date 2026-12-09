// Deterministic particle bursts. No state: burst() builds the particle list from a seed, and
// drawBurst(ctx, b, t) evaluates every particle analytically at local time t (seconds since
// the burst started). Calling it with the same t always draws the same picture.
//
//   const b = burst({ seed: 3, x: 960, y: 540, count: 40, speed: 900, kind: 'chip' });
//   drawBurst(ctx, b, t - 8.0, { colors: [PALETTE.gold, PALETTE.amber, PALETTE.skin] });
//
// Kinds: 'chip' (potato-chip wedges, tumbling), 'spark' (glowing dots that fade fast),
//        'confetti' (rectangles that flip in 3D).
// Options: angle (centre direction, radians, default -PI/2 = up), spread (default 2PI),
//          speed (px/s), gravity (px/s^2, positive is down), drag (1/s, 0 = none),
//          life (s, default 1.2), lifeJitter (0..1), size (px, default 14), spin (rad/s).

import { mulberry32 } from './timeline.js';
import { PALETTE } from './color.js';

export function burst(opts = {}) {
  const {
    seed = 1,
    x = 0,
    y = 0,
    count = 24,
    speed = 700,
    spread = Math.PI * 2,
    angle = -Math.PI / 2,
    gravity = 1600,
    drag = 0,
    life = 1.2,
    lifeJitter = 0.35,
    kind = 'chip',
    size = 14,
    spin = 8,
  } = opts;
  const rng = mulberry32(seed * 7919 + 17);
  const particles = [];
  for (let i = 0; i < count; i++) {
    const a = angle + (rng() - 0.5) * spread;
    const v = speed * (0.45 + rng() * 0.75);
    const L = life * (1 - lifeJitter + rng() * lifeJitter * 1.2);
    particles.push({
      vx: Math.cos(a) * v,
      vy: Math.sin(a) * v,
      L,
      rot0: rng() * Math.PI * 2,
      spin: (rng() * 2 - 1) * spin,
      s: size * (0.6 + rng() * 0.8),
      color: Math.floor(rng() * 1000),
      flip: rng() * Math.PI * 2,
      flipRate: 5 + rng() * 9,
      wobble: rng() * Math.PI * 2,
    });
  }
  return { seed, x, y, kind, gravity, drag, count, particles };
}

/** Position of a particle at time t (analytic, with optional linear drag). */
function positionAt(p, b, t) {
  if (b.drag > 0) {
    const k = b.drag;
    const e = Math.exp(-k * t);
    const x = p.vx * (1 - e) / k;
    const y = (p.vy / k) * (1 - e) + (b.gravity / k) * (t - (1 - e) / k);
    return [b.x + x, b.y + y];
  }
  return [b.x + p.vx * t, b.y + p.vy * t + 0.5 * b.gravity * t * t];
}

/**
 * Draw the burst at local time t (seconds since start). colors: array of hex strings, picked
 * per particle. alpha: global 0..1. Particles before 0 or after their life are not drawn.
 */
export function drawBurst(ctx, b, t, opts = {}) {
  const { colors = [PALETTE.gold, PALETTE.amber, PALETTE.skin], alpha = 1 } = opts;
  if (t < 0) return;
  ctx.save();
  ctx.globalAlpha = ctx.globalAlpha * alpha;
  for (const p of b.particles) {
    if (t > p.L) continue;
    const u = t / p.L;
    const [px, py] = positionAt(p, b, t);
    const fade = b.kind === 'spark' ? 1 - u : 1 - u * u;
    if (fade <= 0) continue;
    const col = colors[p.color % colors.length];
    const rot = p.rot0 + p.spin * t;
    ctx.save();
    ctx.globalAlpha = ctx.globalAlpha * fade;
    ctx.translate(px, py);
    if (b.kind === 'spark') {
      drawSpark(ctx, p, col, u);
    } else if (b.kind === 'confetti') {
      ctx.rotate(rot);
      ctx.scale(1, Math.cos(p.flip + p.flipRate * t));
      ctx.fillStyle = col;
      ctx.fillRect(-p.s * 1.1, -p.s * 0.6, p.s * 2.2, p.s * 1.2);
    } else {
      ctx.rotate(rot);
      drawChip(ctx, p, col, t);
    }
    ctx.restore();
  }
  ctx.restore();
}

/** Potato-chip wedge: a wobbly, scalloped blob with a darker rim. */
function drawChip(ctx, p, col, t) {
  const r = p.s;
  const n = 7;
  ctx.beginPath();
  for (let i = 0; i <= n; i++) {
    const th = (i / n) * Math.PI * 2;
    const rr = r * (0.82 + 0.18 * Math.sin(3 * th + p.wobble + 0.4 * t));
    const px = Math.cos(th) * rr * 1.25;
    const py = Math.sin(th) * rr * 0.72;
    if (i === 0) ctx.moveTo(px, py);
    else ctx.lineTo(px, py);
  }
  ctx.closePath();
  ctx.fillStyle = col;
  ctx.fill();
  ctx.strokeStyle = 'rgba(122, 78, 36, 0.55)';
  ctx.lineWidth = Math.max(1, r * 0.12);
  ctx.stroke();
}

/** Glowing spark: a bright core with a soft halo. */
function drawSpark(ctx, p, col, u) {
  const r = Math.max(1, p.s * 0.28 * (1 - u * 0.5));
  ctx.shadowColor = col;
  ctx.shadowBlur = r * 6;
  ctx.fillStyle = col;
  ctx.beginPath();
  ctx.arc(0, 0, r, 0, Math.PI * 2);
  ctx.fill();
  ctx.shadowBlur = 0;
  ctx.fillStyle = PALETTE.cream;
  ctx.beginPath();
  ctx.arc(0, 0, r * 0.45, 0, Math.PI * 2);
  ctx.fill();
}

/** Position list, handy for attaching labels to particles. */
export function burstPositions(b, t) {
  return b.particles.map((p) => positionAt(p, b, t));
}
