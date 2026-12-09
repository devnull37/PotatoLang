// Easing curves and springs. Every function maps t in [0, 1] to a value
// (0 at t=0, 1 at t=1, except back/elastic which overshoot in the middle).
// Use `eased(t, start, dur, fn)` to turn a clock into a tween.

const PI = Math.PI;

export const linear = (t) => t;

// Polynomial families: in = accelerate, out = decelerate, inOut = both.
export const inQuad = (t) => t * t;
export const outQuad = (t) => 1 - (1 - t) * (1 - t);
export const inOutQuad = (t) => (t < 0.5 ? 2 * t * t : 1 - Math.pow(-2 * t + 2, 2) / 2);

export const inCubic = (t) => t * t * t;
export const outCubic = (t) => 1 - Math.pow(1 - t, 3);
export const inOutCubic = (t) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);

export const inQuart = (t) => t * t * t * t;
export const outQuart = (t) => 1 - Math.pow(1 - t, 4);
export const inOutQuart = (t) => (t < 0.5 ? 8 * t * t * t * t : 1 - Math.pow(-2 * t + 2, 4) / 2);

export const inQuint = (t) => t * t * t * t * t;
export const outQuint = (t) => 1 - Math.pow(1 - t, 5);
export const inOutQuint = (t) => (t < 0.5 ? 16 * Math.pow(t, 5) : 1 - Math.pow(-2 * t + 2, 5) / 2);

export const inExpo = (t) => (t === 0 ? 0 : Math.pow(2, 10 * t - 10));
export const outExpo = (t) => (t === 1 ? 1 : 1 - Math.pow(2, -10 * t));
export const inOutExpo = (t) =>
  t === 0 ? 0 : t === 1 ? 1 : t < 0.5 ? Math.pow(2, 20 * t - 10) / 2 : (2 - Math.pow(2, -20 * t + 10)) / 2;

export const inSine = (t) => 1 - Math.cos((t * PI) / 2);
export const outSine = (t) => Math.sin((t * PI) / 2);
export const inOutSine = (t) => -(Math.cos(PI * t) - 1) / 2;

/**
 * Back: overshoot. `overshoot` is the classic s constant (1.70158 gives ~10% overshoot;
 * 0 is no overshoot; 3 is a big boing). inBack goes below 0 first, outBack goes past 1.
 */
export const inBack = (t, overshoot = 1.70158) => (overshoot + 1) * t * t * t - overshoot * t * t;
export const outBack = (t, overshoot = 1.70158) => {
  const u = t - 1;
  return 1 + (overshoot + 1) * u * u * u + overshoot * u * u;
};
export const inOutBack = (t, overshoot = 1.70158) => {
  const c = overshoot * 1.525;
  return t < 0.5
    ? (Math.pow(2 * t, 2) * ((c + 1) * 2 * t - c)) / 2
    : (Math.pow(2 * t - 2, 2) * ((c + 1) * (t * 2 - 2) + c) + 2) / 2;
};

/**
 * Elastic: a spring-like wobble. `amplitude` >= 1 scales the wobble, `period` is the
 * wobble length in t units (0.3 is a nice default; smaller wobbles faster).
 */
export function outElastic(t, amplitude = 1, period = 0.3) {
  if (t <= 0) return 0;
  if (t >= 1) return 1;
  const s = (period / (2 * PI)) * Math.asin(1 / Math.max(1, amplitude));
  return amplitude * Math.pow(2, -10 * t) * Math.sin(((t - s) * 2 * PI) / period) + 1;
}
export function inElastic(t, amplitude = 1, period = 0.3) {
  return 1 - outElastic(1 - t, amplitude, period);
}
export function inOutElastic(t, amplitude = 1, period = 0.45) {
  return t < 0.5 ? inElastic(t * 2, amplitude, period) / 2 : 0.5 + outElastic(t * 2 - 1, amplitude, period) / 2;
}

/** Grouped access: EASE.outCubic(t), EASE.quad.out(t) etc. */
export const EASE = {
  linear,
  quad: { in: inQuad, out: outQuad, inOut: inOutQuad },
  cubic: { in: inCubic, out: outCubic, inOut: inOutCubic },
  quart: { in: inQuart, out: outQuart, inOut: inOutQuart },
  quint: { in: inQuint, out: outQuint, inOut: inOutQuint },
  expo: { in: inExpo, out: outExpo, inOut: inOutExpo },
  sine: { in: inSine, out: outSine, inOut: inOutSine },
  back: { in: inBack, out: outBack, inOut: inOutBack },
  elastic: { in: inElastic, out: outElastic, inOut: inOutElastic },
};

/**
 * CSS-style cubic-bezier(x1, y1, x2, y2). Returns f(t) -> y, with x solved by bisection
 * so it is exact and deterministic. Example: cubicBezier(0.2, 0.8, 0.2, 1) is a strong ease-out.
 */
export function cubicBezier(x1, y1, x2, y2) {
  const cx = 3 * x1;
  const bx = 3 * (x2 - x1) - cx;
  const ax = 1 - cx - bx;
  const cy = 3 * y1;
  const by = 3 * (y2 - y1) - cy;
  const ay = 1 - cy - by;
  const sampleX = (s) => ((ax * s + bx) * s + cx) * s;
  const sampleY = (s) => ((ay * s + by) * s + cy) * s;
  return function bezier(t) {
    if (t <= 0) return 0;
    if (t >= 1) return 1;
    let lo = 0;
    let hi = 1;
    let s = t;
    for (let i = 0; i < 60; i++) {
      const x = sampleX(s);
      if (Math.abs(x - t) < 1e-7) break;
      if (x < t) lo = s;
      else hi = s;
      s = (lo + hi) / 2;
    }
    return sampleY(s);
  };
}

/**
 * Analytic damped spring step response, 0 -> 1, starting at rest.
 *   freq:    natural frequency in Hz (2.2 is a bouncy pop that settles in ~0.6 s)
 *   damping: damping ratio zeta. < 1 overshoots (0.45 ~ 20% overshoot), 1 is critical.
 * Pure function of t, so a frame at time t always gets the same value.
 */
export function spring(t, { freq = 2.2, damping = 0.45 } = {}) {
  if (t <= 0) return 0;
  const w0 = 2 * PI * freq;
  const z = damping;
  if (z < 1) {
    const wd = w0 * Math.sqrt(1 - z * z);
    const e = Math.exp(-z * w0 * t);
    return 1 - e * (Math.cos(wd * t) + (z / Math.sqrt(1 - z * z)) * Math.sin(wd * t));
  }
  if (z === 1) return 1 - Math.exp(-w0 * t) * (1 + w0 * t);
  const wd = w0 * Math.sqrt(z * z - 1);
  const e = Math.exp(-z * w0 * t);
  return 1 - e * (Math.cosh(wd * t) + (z / Math.sqrt(z * z - 1)) * Math.sinh(wd * t));
}

/** A spring from `from` to `to`. springBetween(t, 0, 100) overshoots past 100 then settles. */
export function springBetween(t, from, to, opts) {
  return from + (to - from) * spring(t, opts);
}

/**
 * Clock to tween: 0 before `start`, 1 after `start + dur`, and fn-shaped in between.
 * eased(t, 8, 0.4, outExpo) runs an expo-out from t=8 to t=8.4.
 */
export function eased(t, start, dur, fn = outCubic) {
  if (dur <= 0) return t >= start ? fn(1) : fn(0);
  const u = Math.min(1, Math.max(0, (t - start) / dur));
  return fn(u);
}
