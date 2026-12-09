# PotatoLang 1.0 "Russet" — Launch Video Brief

This is the single source of truth for the launch video. Every agent working on the video reads
this file first. The video is made **entirely with code**: Node.js draws every frame on a 2D canvas
(`@napi-rs/canvas`, already installed in this folder), the soundtrack is synthesized in code, and
`ffmpeg` encodes the result. No stock footage, no samples, no browser.

The goal: a launch video that makes a developer grin and say "ok that's actually sick". It
should feel like the work of a great motion designer: confident type, springy physics, tight
beat sync, a clear story, zero clutter. PotatoLang is a goofy, chatty, potato-themed language,
and the video should keep that warmth and humour while looking *premium*.

## 1. Deliverables

| File | What |
|---|---|
| `out/potatolang-launch.mp4` | 1920x1080, 60 fps, H.264 (High, yuv420p, CRF 18, `+faststart`), AAC 48 kHz stereo 192k, exactly 72.0 s |
| `out/soundtrack.wav` | 48 kHz stereo 16-bit, 72.0 s, synthesized |
| `out/teaser.gif` (stretch) | ~6 s, 720 px wide, 15 fps loop of the title drop, for the README |
| `src/**` | the engine, scenes, audio, render pipeline |
| `scripts/gather.mjs` | collects REAL data from the real `potato` binary into `data/facts.json` |
| `API.md` | written by the foundation agent: the engine API that scene agents use |

Everything stays inside `/root/PotatoLang/launch-video/`. Do not install anything globally. Do not
open network ports. Only download what this brief lists (fonts). The machine is shared: use at
most 4 parallel render workers.

## 2. Tech stack and folder layout

- Node 22 (ESM, `.mjs`/`.js` with `"type": "module"`), `@napi-rs/canvas` (Skia; supports `Path2D`
  with SVG path strings, gradients, shadows, `filter`, `globalCompositeOperation`, `GlobalFonts`).
- `ffmpeg`/`ffprobe` at `/usr/bin`. Pipe raw RGBA frames into ffmpeg's stdin
  (`-f rawvideo -pix_fmt rgba -s 1920x1080 -r 60 -i -`).
- The real PotatoLang CLI: `/root/PotatoLang/potato_lang/target/release/potato`
  (build with `export PATH=$HOME/.cargo/bin:$PATH; cd /root/PotatoLang/potato_lang && cargo build --release`).

```
launch-video/
  BRIEF.md            this file
  API.md              engine API (foundation agent writes it)
  package.json
  fonts/              downloaded fonts + their licence files
  data/facts.json     real outputs/code/numbers from gather.mjs (never hand-edit)
  scripts/gather.mjs
  src/
    engine/           timeline.js, ease.js, draw.js, spud.js, code.js, highlight.js, fx.js, fonts.js ...
    scenes/           index.js (registry), s1-cold-open.js ... s8-outro.js
    audio/            synth.js, score.js, sfx.js, render-audio.mjs
    render.mjs        full render (parallel workers -> segments -> concat -> mux audio)
    still.mjs         render chosen frames / contact sheets to PNG for review
  out/                renders (git-ignored except the final mp4/gif)
```

## 3. Fonts (download into `fonts/`, keep the licence files)

- **Display:** Lilita One — `https://raw.githubusercontent.com/google/fonts/main/ofl/lilitaone/LilitaOne-Regular.ttf`
  (+ `OFL.txt` from the same folder). Chunky, friendly. Titles, big words, numbers.
- **Code:** JetBrains Mono — static TTFs from `https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip`
  (use `fonts/ttf/JetBrainsMono-Regular.ttf`, `-Bold.ttf`, `-ExtraBold.ttf`; + `OFL.txt`).
- **UI / body:** Inter — static TTFs from `https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip`
  (use the static `Inter-Regular.ttf`, `Inter-SemiBold.ttf`, `Inter-Bold.ttf`, `Inter-Black.ttf`; + `LICENSE.txt`).
- **Emoji:** system `Noto Color Emoji` (only if an emoji is really needed; prefer the vector Spud).

Register them with `GlobalFonts.registerFromPath(path, alias)` using simple aliases
(`Display`, `Mono`, `MonoBold`, `Inter`, `InterSemi`, `InterBold`, `InterBlack`) so weight
selection never depends on variable-font support. Max two type families on screen at once
(Display + Mono, or Inter + Mono).

## 4. Design system

### Palette (from the real playground, `docs/style.css`)

| Token | Hex | Use |
|---|---|---|
| night | `#140D08` | deepest background |
| soil | `#1E150E` | main dark background |
| loam | `#2B1D12` | panels/terminal on dark |
| bark | `#3B2A1A` | ink on light scenes |
| cream | `#FFF4E0` | light background / ink on dark |
| paper | `#FFFBF2` | light panels |
| straw | `#F7E8C8` | light secondary |
| gold | `#E8B945` | THE accent. Titles, highlights, the cursor |
| amber | `#F2C46D` | terminal text, numbers |
| ember | `#C8861F` | deep accent, shadows of gold |
| leaf | `#7DBA4A` / `#4E7F2E` | success, Spud's sprout |
| blush | `#E98A6B` / coral `#F08A6C` | errors, Spud's cheeks |
| skin | `#D9A55B` | Spud's body (stroke `#7A4E24`, eyes `#3B2A1A`, spots `#A8703A`, shine `#F0CB8A`) |
| lilac | `#C9A8F0` | function names in code |
| syntax (dark) | kw `#F0A06A`, str `#A8D58A`, num `#F2C46D`, comment `#8C7A66`, fn `#C9A8F0`, literal `#F28C6B` | code |

The assembly section may switch to a **CRT phosphor** look: near-black `#0B0805`, amber
phosphor `#FFB000` with glow, scanlines, slight barrel feel, RGB-split on the glitch transition.

### Spud, the mascot

Draw Spud as a vector from the real logo paths (`/root/PotatoLang/docs/spud.svg`, 64x64 viewBox):
body path, shine, spots, eyes with highlights, blush, smile, and the sprout (two leaves + stem).
`drawSpud(ctx, {x, y, size, squashX, squashY, rotation, blink (0..1), look {x,y}, mouth ('smile'|'o'|'grin'), sprout (0..1)})`.
Squash-and-stretch must keep volume (`sx * sy ≈ 1`). Spud appears in at least scenes 1, 2, 4, 6 and 8.

### Motion rules

- 60 fps. Music is **120 BPM**: 1 beat = 0.5 s = 30 frames, 1 bar = 2 s = 120 frames.
  Every cut, slam and pop lands **on a beat** (or an 8th note for fast staggers).
- Entrances: ease-out (expo/quint) or a spring with overshoot. Exits: ease-in, faster than entrances.
  Moves: ease-in-out. Never linear, except steady scrolling and typing.
- Springs: use an analytic damped-spring step response (`spring(t, {freq, damping})`), so it is
  frame-exact and deterministic.
- Stagger letters/items 2–4 frames apart. Kinetic type: scale 0.6→1.0 with overshoot, slight
  rotation settle, blur-in (or alpha) for 4–6 frames.
- Impacts: 6–10 frames of camera shake (decaying, deterministic noise), a 2-frame flash, particle
  burst, and an audio impact cue.
- Readability: any sentence stays fully readable for ≥ 1.2 s. Body text ≥ 34 px, code ≥ 28 px,
  titles 120–260 px. Safe margin 96 px on all sides.
- One focal point at a time. If two things move, one of them is small.
- Texture: a subtle animated film grain over everything (pre-generated noise tiles, opacity ~4%),
  a soft vignette, soft shadows. Nothing flat-default.
- Deterministic: no `Math.random()` without a seeded PRNG; a frame at time t always renders the same.

## 5. Story and timing (72 s = 36 bars)

Times are in seconds of the global timeline. Scenes may overlap by up to 1 beat for transitions.
All on-screen code, program output, error text, generated code and benchmark numbers come from
`data/facts.json` (real data). Never invent program output or numbers.

| # | Scene | Bars | Time | Music |
|---|---|---|---|---|
| 1 | Cold open | 0–3 | 0–8 | sparse: pad, filtered arp, key clicks; riser in bar 3 |
| 2 | Title drop | 4–7 | 8–16 | DROP at 8.0: full groove + hook |
| 3 | Reads like English | 8–13 | 16–28 | groove |
| 4 | Friendly errors | 14–17 | 28–36 | half-time breakdown, error stab at 30.0 |
| 5 | Bake it into anything (+ ASM) | 18–23 | 36–48 | build-up; glitch/chiptune section from 40.0 |
| 6 | The race | 24–27 | 48–56 | energetic, 16th hats, riser into 56 |
| 7 | Everything in the sack | 28–31 | 56–64 | full groove, a pop on every beat |
| 8 | Outro | 32–35 | 64–72 | final hit at 64.0, chords ring out, silence by 71.8 |

### Scene 1 — Cold open (0.0–8.0)
Dark (`night`). A single gold block cursor blinks on the beat in a big, centred, minimal terminal
line (Mono ~64 px). From 1.0 s it types `say "hello world"` with real syntax colours (~14 chars/s,
humanised but deterministic timing, a key-click cue per character). Enter at 3.0: the line nudges up
and `hello world` appears below in cream (real output). 4.0: a small dim caption fades in under it:
"every language starts here." 5.5: Spud falls from above the frame, lands on the output line at 6.0
(on the beat) with squash-and-stretch and a "boing" cue, settles, looks at the camera, blinks at 6.8.
7.0–8.0: riser; Spud squints; the camera pushes in fast toward Spud (zoom with motion-blur feel)
so that at 8.0 we cut to scene 2 on the drop.

### Scene 2 — Title drop (8.0–16.0)
8.0 DROP: the word **PotatoLang** (Display, ~230 px, gold with an `ember` 3D extrusion/drop shadow)
slams in letter by letter (stagger 2 frames, spring overshoot), camera shake, a burst of potato-chip
particles and gold sparkles. Spud pops up at the left of the word and waves (sprout bounces).
9.0: a tilted stamp badge **1.0 "RUSSET"** slams onto the top-right corner of the word (impact cue).
10.5: tagline types/kinetics in under it (Inter SemiBold ~52 px, cream): "a chatty little programming
language". 12.5: the tagline flips word-by-word to "that reads like English." (gold on "English").
15.0–16.0: everything exits upward fast with stagger; the background wipes to the editor scene.

### Scene 3 — It reads like English (16.0–28.0)
Left 58%: an editor window (rounded, `loam` panel, 3 window dots, file tab `tour.ptl`, line numbers)
types a short program from `facts.json` (`snippets.english.code`, ~10 lines, real syntax colours,
fast typing: whole tokens appear, 1 line per beat). Right 38%: a terminal panel that prints the REAL
output (`snippets.english.output`) in sync with the code lines that produce it.
On beats, big kinetic keyword callouts float over the scene, one at a time, near the line that
uses them: `say`, `yell`, `repeat 3 times`, `for each`, `count i from 1 to 10`, `give back`
(Display ~110 px, gold, with a soft dark plate behind it, pop in on the beat, out after 1.5 beats).
Header at the top-left at 16.5: "It reads like English." (Display ~96 px).

### Scene 4 — Errors that actually help (28.0–36.0)
Header: "Errors that actually help." One line of code with a typo: from `snippets.error.code`
(e.g. `say "Harvest: " + harvets`). 29.0: a "Run" press; 30.0 (error stab): the REAL error message
(`snippets.error.stderr`, rendered like the CLI: "🥔 Potato problem in farm.ptl, line N", the code
line, the caret `^^^^^^^` drawing itself left-to-right under the typo, and the hint line
"= hint: Did you mean 'harvest'?" popping in). Spud peeks from the panel edge, worried, then
points at the hint. 33.0: the typo fixes itself: the letters `t` and `s` swap places with a little
arc (two letters jumping), a green check pops (ding cue), and the real fixed output
(`snippets.error.fixed_output`) appears. Spud cheers.

### Scene 5 — Bake it into anything (36.0–48.0)
36.0: header "Bake it into anything." A small program card (`snippets.bake.source`) sits in the
centre. 37.0: an oven-glow pulse (gold → ember), then the card splits into FOUR cards that fan out
on consecutive beats: **Rust**, **JavaScript**, **Python**, and the fourth one, glowing:
**x86-64 Assembly · NEW**. Each card shows ~8 real lines from `bake.rust|js|python|asm`
(syntax-coloured, tiny window chrome, language badge).
40.0: GLITCH (RGB split, slice displacement, 6–8 frames, glitch cue): the ASM card fills the screen
and becomes a CRT terminal. The REAL generated assembly (`bake.asm_full`, many lines) scrolls by
fast with phosphor glow and scanlines; registers (`rax`, `rdi`...) and mnemonics highlighted.
41.5: a command is typed on a bottom prompt: `potato bake hello.ptl --to exe` → real CLI output line.
43.0–47.0: stat counters slam in one per beat over the scrolling asm, from REAL numbers:
"`{asm.binary_bytes}` byte binary", "0 dependencies", "no libc", "talks straight to the Linux kernel".
47.0–48.0: the CRT powers off into a horizontal line (classic TV-off), into scene 6.

### Scene 6 — The race (48.0–56.0)
Header: "Fast. Potato-cannon fast." A race track with one lane per backend from
`bench.results` (e.g. Interpreter, Python, JavaScript, Rust, x86-64 ASM): each lane has a label,
a little Spud runner (small, bouncing) and a progress bar. 49.0 GO (impact). Each runner reaches the
finish at a time proportional to its REAL measured time, scaled so the slowest finishes at 54.5.
Speed lines + motion smear on the fastest. Finishing times appear at the lane end as each lands
(real ms). 54.5–56.0: a big gold callout "`{bench.speedup}`× faster than the interpreter"
(native ASM vs interpreter, real number, 1 decimal). Show the benchmark program name small
(`bench.program`).

### Scene 7 — Everything in the sack (56.0–64.0)
Header: "Everything in the sack." A 4x2 grid of feature tiles pops in, one per beat (pop cue each):
1 REPL (`potato repl`), 2 Browser playground, 3 `{examples.count}` example games, 4 VS Code
extension, 5 `potato tidy` formatter, 6 friendly errors, 7 potato facts (show a REAL fact from
`facts.potato_fact`, small), 8 `draw potato` (the real ASCII Spud art). Each tile has a tiny living
animation (blinking cursor, a growing ASCII potato frame from `snippets.grow_frames`, wiggling
cards...). 62.5–64.0: the tiles collapse into the centre into Spud.

### Scene 8 — Outro (64.0–72.0)
64.0 final hit: Spud big in the centre (bounce, sprout grows, blinks), **PotatoLang** wordmark +
`1.0 "Russet"` under it. 65.5: two command lines type in a pill-shaped terminal:
`cargo install --path potato_lang` and `potato bake main.ptl --to exe`. 67.0: "Go plant something."
(Display, gold). 68.0: small link `github.com/devnull37/PotatoLang`. 70.5–72.0: fade to `night`.

## 6. Real data (`scripts/gather.mjs` → `data/facts.json`)

`gather.mjs` runs the real `potato` binary (and node/python3/rustc/as/ld when present) and writes:

```jsonc
{
  "version": "1.0.0", "codename": "Russet",
  "snippets": {
    "hello": { "code": "say \"hello world\"", "output": "hello world\n" },
    "english": { "code": "...10 lines...", "output": "..." },
    "error": { "code": "...", "stderr": "...(NO_COLOR, real)...", "fixed_code": "...", "fixed_output": "..." },
    "bake": { "source": "...", "rust": "...", "js": "...", "python": "...", "asm": "...first lines of the program part...", "asm_full": "...", "exe_cli_output": "..." },
    "grow_frames": ["...frame 1...", "..."]
  },
  "asm": { "available": true, "binary_bytes": 12345, "lines": 4567 },
  "bench": { "program": "fib(27) + a 1M-step loop", "results": [ { "name": "Interpreter", "ms": 1234 }, ... ], "speedup": 42.3 },
  "examples": { "count": 16, "names": ["..."] },
  "facts": { "potato_fact": "..." },
  "placeholder": false
}
```

The program snippets live as `.ptl` files in `scripts/snippets/` so they are real, runnable
programs. Use `POTATO_SEED=42 POTATO_NO_SLEEP=1` and `NO_COLOR=1` when running. If the x86-64 asm
backend (`potato bake x.ptl --to asm`) is not available yet, fill asm fields with clearly-marked
placeholder values and set `"placeholder": true` and `asm.available: false`; the final render
MUST be made with `placeholder: false` (the orchestrator re-runs gather at the end).

## 7. Engine contract (foundation agent builds it; details go into `API.md`)

- `src/scenes/index.js` exports `SCENES = [{ id, start, end, draw(ctx, t, info) , cues }]`
  where `t` is local seconds since `start`, `info = { T (global s), frame, data, W:1920, H:1080, rng }`.
- The frame compositor clears, draws every scene whose `[start - pad, end + pad]` covers T in
  order, then applies global FX (grain, vignette, optional flash/shake from a global FX bus).
- Each scene module exports `cues: [{ t: <global seconds>, sfx: 'click'|'boing'|'impact'|'whoosh'|'pop'|'glitch'|'ding'|'riser'|'error'|'tvoff'|'type', gain?: 0..1, pan?: -1..1 }]`.
  The audio renderer imports `SCENES`, collects all cues, and mixes the SFX on top of the score.
- `still.mjs`: `node src/still.mjs --at 8.0,9.5,12 [--scale 0.5]` writes `out/stills/frame-<t>.png`;
  `node src/still.mjs --sheet 16,28 --cols 6 --rows 4` writes one contact-sheet PNG with frames
  sampled across the range (each labelled with its time). Agents review their work by rendering
  stills and contact sheets and LOOKING at them (Read the PNG).
- `render.mjs`: `node src/render.mjs [--from 0 --to 72] [--workers 4] [--scale 1] [--out out/x.mp4] [--no-audio]`.
  Workers render frame ranges into segment files, then concat (stream copy), then mux
  `out/soundtrack.wav` when present. Print progress and frames/s.

## 8. Quality bar (checklist every agent applies to its own work)

1. Nothing clipped or overlapping by accident; all text inside the safe area.
2. Every motion has easing; nothing pops without anticipation or overshoot unless it is a hard cut on a beat.
3. On-beat: the key moment of each animation lands on a beat (check cue times).
4. Consistent palette and type; no default black/white, no default system fonts.
5. Real data only. Code is syntax-coloured and monospace-aligned.
6. Looks good in a still frame AND in motion (check a contact sheet with ≥ 24 frames).
7. Rendering is deterministic and ≤ 60 ms per frame on average.
