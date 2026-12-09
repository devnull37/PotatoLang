# Soundtrack (src/audio)

The launch video soundtrack is synthesized in code: 72.0 s, 48 kHz stereo, 16-bit PCM, written to
`out/soundtrack.wav`. No samples, no stock audio. Everything is deterministic (seeded noise, no
`Math.random`, no clock), so the same inputs always give the same file.

## Files

| file | role |
|---|---|
| `synth.js` | DSP primitives: polyBLEP saw and square, sine and triangle, seeded noise, ADSR, RBJ biquads (LP, HP, BP) with sweepable cut-off, ping-pong feedback delay, Freeverb-style reverb, bit crush and sample-rate reduce, stutter, soft clip, true-peak lookahead limiter, DC blocker, envelope follower (sidechain source) |
| `instruments.js` | Musical voices built from `synth.js`: kick, clap, snare, hat, boom (sub), impact noise, crash, riser, pad, bass, stab, pluck, lead, error hit. Each returns a mono buffer |
| `sfx.js` | SFX library for scene cues: `click`, `type` (alias of click), `boing`, `impact`, `whoosh`, `pop`, `glitch`, `ding`, `riser`, `error`, `tvoff`. `renderSfx(name, {gain, pan, index, seed})` returns stereo |
| `score.js` | The 36-bar score (120 BPM, A minor). Sections, chord and hook data, the mixer (buses, sends, sidechain), delay and reverb, the tape stop |
| `master.js` | Master chain: gain, soft clip, true-peak limiter, fade-out (66.5 to 71.8 s), hard silence after 71.8 s |
| `wav.js` | `writeWav16` (TPDF dither, exact zeros kept) and `readWav` |
| `render-audio.mjs` | CLI: collects `cues` from every scene in `src/scenes/index.js`, renders score and cues, sets loudness with ffmpeg `ebur128`, writes the WAV |
| `analyze.mjs` | Numeric checks: per-bar and per-section levels, DC, clipping, silence after 71.8 s, quiet at 70 s. `--stems` prints the level of each bus |

## Score (bars and seconds)

| bars | time | section |
|---|---|---|
| 0 to 3 | 0 to 8 | intro: pad, plucked arp with a filter that opens (350 Hz to 9 kHz), soft hats from bar 2, riser 6.0 to 8.0 |
| 4 to 7 | 8 to 16 | drop at 8.0 (sub boom and noise burst), four on the floor, claps on 2 and 4, open hats, bass, chord stabs, lead hook |
| 8 to 13 | 16 to 28 | groove: hook call and answer, fills at bars 7 and 11 |
| 14 to 17 | 28 to 36 | half-time breakdown, big snare on 3, filtered bass, hook on a muted pluck, error stab at 30.0 |
| 18 to 19 | 36 to 40 | build: snare crescendo, riser into the glitch |
| 20 to 23 | 40 to 48 | glitch: square-wave arps, bit-crushed drums, stutter edits at 43.0 and 45.5, tape stop 47.0 to 48.0 |
| 24 to 27 | 48 to 56 | race: 16th hats, driving bass, rising filter, riser 52.0 to 56.0 |
| 28 to 31 | 56 to 64 | final groove with the hook; impact at 56.0 |
| 32 to 35 | 64 to 72 | final hit at 64.0 (A major, boom, crash), ring-out, fade to silence |

All notes sit on the 16th grid (0.125 s), so every hit lands on an exact sample.

## Mix

- Buses: `D` (drums and FX, never ducked) and `M` (music: bass, pads, stabs, lead, arps; ducked by the kick).
- Sidechain: a peak follower on the kick stem (1 ms attack, 140 ms release) lowers `M` by up to 62 %.
- Sends: one Freeverb (room 0.88) and one ping-pong delay (3/16 note). Only music sends are ducked.
- Tape stop: the score (not the scene SFX) slows to a stop from 47.0 to 48.0 s, with a matching fade.

## Scene cues

`render-audio.mjs` imports `SCENES` and collects each scene's `cues` (`{ t, sfx, gain?, pan? }`).
Cues outside 0 to 72 s and unknown names are reported and skipped. Cues are sorted by time, then scene
id, so the click pitch variation (per cue index) is the same on every render. If the registry fails to
load, the script warns and renders the score alone.

The score has its own hits at 8.0, 30.0, 40.0, 47.0 to 48.0, 56.0 and 64.0. A scene cue at the same
time (for example `impact` at 8.0 or `error` at 30.0) is added on top of them.

## Re-render

```sh
cd /root/PotatoLang/launch-video
npm run audio                                       # -> out/soundtrack.wav (about 20 s)
node src/audio/render-audio.mjs --test-cues         # -> out/soundtrack-test-cues.wav (demo of every SFX)
node src/audio/render-audio.mjs --no-cues           # score only
node src/audio/analyze.mjs out/soundtrack.wav --stems   # levels, checks, bus balance
ffprobe -v error -show_entries format=duration -of csv=p=0 out/soundtrack.wav   # 72.000000
```

Loudness: the master gain is set in a short loop (up to 6 passes) so that ffmpeg's integrated loudness
is -14 LUFS (within 0.05 LU), with a true peak at or below -1 dBTP. The limiter uses a 4x oversampled
peak estimate so that inter-sample peaks stay under the ceiling. Use `--target` and `--tp` to change
the limits. The `ffmpeg` binary is `/usr/bin/ffmpeg` (override with the `FFMPEG` environment variable).

## Adding a sound

1. Add a builder in `sfx.js` (mono or stereo, 48 kHz) and register it in `BUILDERS` and `SFX_NAMES`.
2. Give it a trim in `TRIM` if its peak is far from the others.
3. Run `--test-cues` and check the spectrogram.
