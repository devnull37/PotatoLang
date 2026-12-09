// src/audio/master.js
// Master chain, applied after the mix is summed and DC-blocked:
//   gain (dB) -> soft clip (knee 0.75) -> lookahead limiter (ceiling) -> fade-out -> hard silence
// The fade runs from fadeStart to fadeEnd (default 66.5 s to 71.8 s) on a curve that reaches
// -90 dB at fadeEnd (quiet by 70 s), then the output is exactly zero from fadeEnd on.

import { SR, softClip, limiter, dbToGain } from './synth.js';

export const MASTER_DEFAULTS = {
  gainDb: 0,
  ceilingDb: -1.5, // limiter ceiling on the oversampled (true) peak estimate
  fadeStart: 66.5,
  fadeEnd: 71.8,
};

export function masterChain(pre, opts = {}) {
  const o = { ...MASTER_DEFAULTS, ...opts };
  const g = dbToGain(o.gainDb);
  const n = pre.l.length;
  const sl = new Float32Array(n);
  const sr = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    sl[i] = softClip(pre.l[i] * g, 0.75);
    sr[i] = softClip(pre.r[i] * g, 0.75);
  }
  const lim = limiter(sl, sr, { ceiling: dbToGain(o.ceilingDb), lookahead: 0.004, release: 0.15, sr: SR, truePeak: true });
  const fadeS = Math.round(o.fadeStart * SR);
  const endS = Math.round(o.fadeEnd * SR);
  const span = Math.max(1, endS - fadeS);
  for (let i = fadeS; i < n; i++) {
    let f;
    if (i >= endS) f = 0;
    else {
      const u = (i - fadeS) / span;
      f = dbToGain(-90 * Math.pow(u, 1.5));
    }
    lim.l[i] *= f;
    lim.r[i] *= f;
  }
  return lim;
}
