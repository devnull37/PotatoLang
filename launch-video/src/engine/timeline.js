// Timeline, the 120 BPM grid, math helpers and deterministic randomness.
// Everything here is pure: the same input always gives the same output.

export const W = 1920;
export const H = 1080;
export const FPS = 60;
export const BPM = 120;
export const BEAT = 60 / BPM; // 0.5 s = 30 frames
export const BAR = 4 * BEAT; // 2.0 s = 120 frames
export const DURATION = 72; // seconds (36 bars)
export const TOTAL_FRAMES = DURATION * FPS; // 4320
export const SAFE = 96; // safe margin in px on every side

// ---- grid -----------------------------------------------------------------------------

/** Beat index -> seconds. beat(8) === 4.0 */
export const beat = (n) => n * BEAT;
/** Bar index -> seconds. bar(4) === 8.0 */
export const bar = (n) => n * BAR;
/** Seconds -> fractional beat number. */
export const beatOf = (t) => t / BEAT;
/** Seconds -> fractional bar number. */
export const barOf = (t) => t / BAR;
/** Nearest beat, in seconds. */
export const snapBeat = (t) => Math.round(t / BEAT) * BEAT;
/** First beat at or after t, in seconds. */
export const nextBeat = (t) => Math.ceil(t / BEAT - 1e-9) * BEAT;
/** Seconds -> the frame index that starts at that time (nearest frame). */
export const timeToFrame = (t) => Math.round(t * FPS);
/** Frame index -> seconds. */
export const frameToTime = (f) => f / FPS;
/** Seconds -> number of frames (nearest). framesFor(2) === 120 */
export const framesFor = (sec) => Math.round(sec * FPS);

/** 0..1 position inside the current beat (0 on the beat, ~1 just before the next). */
export const beatPhase = (t) => (((t / BEAT) % 1) + 1) % 1;

/**
 * Square-ish blink on the beat. True for the first `duty` fraction of each period.
 * blink(t) is on for 0.25 s out of every 0.5 s, so it locks to the grid.
 */
export const blink = (t, period = BEAT, duty = 0.5) => {
  const p = (((t % period) + period) % period) / period;
  return p < duty;
};

// ---- scalar math ----------------------------------------------------------------------

export const clamp = (x, a = 0, b = 1) => (x < a ? a : x > b ? b : x);
export const lerp = (a, b, t) => a + (b - a) * t;
export const invLerp = (a, b, x) => (b === a ? 0 : (x - a) / (b - a));
/** Map x from [inA, inB] to [outA, outB] (not clamped). */
export const remap = (x, inA, inB, outA, outB) => lerp(outA, outB, invLerp(inA, inB, x));
/** Linear progress of t through [a, b], clamped to 0..1. progress(t, 8, 9) === 0.5 at t = 8.5. */
export const progress = (t, a, b) => clamp(invLerp(a, b, t), 0, 1);
/** Hermite smoothstep: 0 at e0, 1 at e1, clamped. */
export const smoothstep = (e0, e1, x) => {
  const u = clamp(invLerp(e0, e1, x), 0, 1);
  return u * u * (3 - 2 * u);
};
/** Wrap a value into [0, m). */
export const wrap = (x, m) => ((x % m) + m) % m;

// ---- integer hashing and PRNG ---------------------------------------------------------

/** FNV-1a 32-bit hash of a string. Use it to turn a name into a seed. */
export function hashString(str) {
  let h = 0x811c9dc5;
  for (let i = 0; i < str.length; i++) {
    h ^= str.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** Mix any number of integers into a well-distributed uint32. */
export function hashInts(...args) {
  let h = 0x9e3779b9;
  for (let i = 0; i < args.length; i++) {
    h = Math.imul(h ^ (args[i] | 0), 0x85ebca6b);
    h ^= h >>> 13;
    h = Math.imul(h, 0xc2b2ae35);
    h ^= h >>> 16;
  }
  return h >>> 0;
}

/** Deterministic hash of integers into [0, 1). */
export const hash01 = (...args) => hashInts(...args) / 4294967296;

/**
 * mulberry32: a tiny seeded PRNG. Returns a function that yields floats in [0, 1).
 * Same seed, same sequence, forever.
 */
export function mulberry32(seed) {
  let a = seed >>> 0;
  return function next() {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/**
 * makeRng(seed): a seeded generator object built on mulberry32.
 *   next()            float in [0, 1)
 *   float(a=0, b=1)   float in [a, b)
 *   int(a, b)         integer in [a, b] (both included)
 *   pick(arr)         random element
 *   chance(p)         true with probability p
 *   shuffle(arr)      new shuffled copy (Fisher-Yates)
 */
export function makeRng(seed = 1) {
  const next = mulberry32(seed);
  return {
    next,
    float: (a = 0, b = 1) => a + (b - a) * next(),
    int: (a, b) => a + Math.floor(next() * (b - a + 1)),
    pick: (arr) => arr[Math.floor(next() * arr.length)],
    chance: (p) => next() < p,
    shuffle: (arr) => {
      const out = arr.slice();
      for (let i = out.length - 1; i > 0; i--) {
        const j = Math.floor(next() * (i + 1));
        [out[i], out[j]] = [out[j], out[i]];
      }
      return out;
    },
  };
}

// ---- value noise (deterministic, smooth) ----------------------------------------------

const fade = (u) => u * u * u * (u * (u * 6 - 15) + 10); // quintic

/** 1D value noise in [-1, 1]. Smooth; noise1(x) is continuous in x. */
export function valueNoise1(x, seed = 0) {
  const i = Math.floor(x);
  const f = x - i;
  const a = hash01(i, seed) * 2 - 1;
  const b = hash01(i + 1, seed) * 2 - 1;
  return a + (b - a) * fade(f);
}

/** 2D value noise in [-1, 1]. */
export function valueNoise2(x, y, seed = 0) {
  const ix = Math.floor(x);
  const iy = Math.floor(y);
  const fx = fade(x - ix);
  const fy = fade(y - iy);
  const v00 = hash01(ix, iy, seed) * 2 - 1;
  const v10 = hash01(ix + 1, iy, seed) * 2 - 1;
  const v01 = hash01(ix, iy + 1, seed) * 2 - 1;
  const v11 = hash01(ix + 1, iy + 1, seed) * 2 - 1;
  const top = v00 + (v10 - v00) * fx;
  const bot = v01 + (v11 - v01) * fx;
  return top + (bot - top) * fy;
}

/**
 * How many characters a typist has typed by time t: starts at `start`, `cps` characters per
 * second (14 is a good default), integer, never negative. Deterministic.
 */
export const typedChars = (t, start, cps = 14) => Math.max(0, Math.floor((t - start) * cps));
