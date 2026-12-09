# PotatoLang 1.0 "Russet": launch video

A 72-second launch video for PotatoLang 1.0 "Russet", made entirely with code.

Node.js draws every frame on a 2D canvas (`@napi-rs/canvas`, which uses Skia). The soundtrack is
synthesised in code. ffmpeg encodes the result. There is no stock footage, no sample library and
no browser. Every line of code, program output, error text and benchmark number on screen comes
from the real `potato` binary (see `data/facts.json`). The headlines and captions are written copy.

## Outputs

| File | What |
|---|---|
| `out/potatolang-launch.mp4` | 1920x1080, 60 fps, H.264 High, yuv420p, CRF 18, `+faststart`; AAC 48 kHz stereo 192 kbit/s; 72.0 s |
| `out/soundtrack.wav` | 48 kHz stereo, 16-bit PCM, 72.0 s, synthesised |
| `out/teaser.gif` | About 6 s, 720 px wide, 15 fps: the title drop (7.0 to 13.0 s) |

## Rebuild

You need Node 22, `ffmpeg` and `ffprobe`. To collect the real data you also need the PotatoLang
toolchain: Rust (`cargo` and `rustc`), GNU `as` and `ld` for the x86-64 backend, and `python3` for
the benchmark. The video folder must stay inside the PotatoLang repository, because `gather`
reads the `potato_lang` crate and the `examples` folder from there.

```sh
cd launch-video
npm install          # installs @napi-rs/canvas; the fonts are already in fonts/
npm run gather       # runs the real potato binary and writes data/facts.json (builds potato if needed)
npm run audio        # synthesises out/soundtrack.wav
npm run render       # renders out/potatolang-launch.mp4 (4 workers, 1920x1080, audio muxed)
```

Review while you work:

```sh
npm run still -- --at 8.0,9.5 --scale 0.5          # stills in out/stills/
npm run still -- --sheet 0,72 --cols 8 --rows 6    # one contact sheet in out/sheets/
node src/render.mjs --from 7 --to 13 --scale 0.5 --no-audio --out out/tmp/check.mp4   # quick clip
```

Render options: `--from`, `--to` (seconds), `--workers` (1 to 4), `--scale` (0.5 gives 960x540),
`--no-audio`, `--keep`. Pass them after `--`, for example `npm run render -- --from 8 --to 16 --scale 0.5`.

Teaser (run after the full render):

```sh
ffmpeg -ss 7 -t 6 -i out/potatolang-launch.mp4 -vf "fps=15,scale=720:-1:flags=lanczos,palettegen=max_colors=128:stats_mode=diff" -y out/tmp/teaser-palette.png
ffmpeg -ss 7 -t 6 -i out/potatolang-launch.mp4 -i out/tmp/teaser-palette.png -lavfi "fps=15,scale=720:-1:flags=lanczos[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle" -y out/teaser.gif
```

## How it is organised

```
launch-video/
  BRIEF.md              the spec: story, timing, palette, motion and quality rules
  API.md                the engine API that scene code uses
  data/facts.json       real outputs, code and numbers (written by scripts/gather.mjs, never hand-edit)
  scripts/
    gather.mjs          runs the real potato binary and records its output, baked code and benchmarks
    snippets/*.ptl      the PotatoLang programs that gather runs (hello, english, farm, bake, bench, draw, fact)
  fonts/                Lilita One, JetBrains Mono and Inter (static TTFs) with their licence texts
  src/
    engine/             timeline and easing, springs, text and code layout, Spud, effects, particles, syntax colours
    scenes/             s1-cold-open.js to s8-outro.js, the registry (index.js) and the lib-*.js helpers
    frame.js            compositor: draws the active scenes onto a 1920x1080 layer, then shake, flash, vignette, grain
    render.mjs          full render: frame ranges go to worker processes, then a stream-copy join and the audio mux
    render-worker.mjs   one worker: renders its frames and pipes raw RGBA into ffmpeg (libx264)
    still.mjs           review tool: stills and contact sheets
    audio/              soundtrack: DSP (synth.js), voices (instruments.js), sound effects (sfx.js),
                        score (score.js), master chain (master.js), render-audio.mjs (see src/audio/README.md)
  out/                  renders; the intermediate folders (segments, stills, sheets, tmp) are git-ignored
```

How the pieces fit:

- A scene is a module with an `id`, a `start` and `end` (in seconds), a `draw(ctx, t, info)`
  function and a list of `cues`. The registry checks that the scenes follow on from each other.
- Frames are deterministic. A frame at time `t` always renders the same pixels: there is no
  `Math.random`, only seeded generators, and every animation is a function of time.
- Springs, easing and bursts are analytic, so they do not depend on the frame rate or on any state.
- The audio renderer reads the same registry. It collects every scene cue (a time and a sound name)
  and mixes the sound effects over the score, so the sound stays in step with the picture.

## Credits and licences

Fonts (SIL Open Font License 1.1; the full licence texts are in `fonts/`):

- **Lilita One**: Copyright (c) 2011 Juan Montoreano, with Reserved Font Name "Lilita". Licence: `fonts/OFL-LilitaOne.txt`.
- **JetBrains Mono**: Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono). Licence: `fonts/OFL-JetBrainsMono.txt`.
- **Inter**: Copyright (c) 2016 The Inter Project Authors (https://github.com/rsms/inter). Licence: `fonts/LICENSE-Inter.txt`.

Other software:

- `@napi-rs/canvas` (MIT) draws every frame.
- ffmpeg and ffprobe encode and check the video and the audio. Their licence depends on the build installed on your machine.
- Spud is drawn from the vector paths of the PotatoLang logo in the repository.
