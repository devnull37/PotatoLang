# Launch video engine: API reference

Read `BRIEF.md` first. This file lists what the engine exports, how a scene module is built,
what `data/facts.json` contains, and how to review frames. All paths are relative to
`/root/PotatoLang/launch-video/`.

## 0. Rules for scene code

- Draw only in the logical space: the layer is always 1920 x 1080 (`W`, `H`). Shadows and blur are in layer px.
- Use the engine helpers for text, shapes, springs and code. Do not call `Math.random()`: use `makeRng(seed)` or `valueNoise1/2`.
- Every draw call must be a pure function of `(t, info.data)`. A frame at time T must always render the same pixels.
- Use `ctx.save()` / `ctx.restore()` around transforms, alpha and shadows. The compositor also resets state before each scene.
- Keep text inside the safe margin `SAFE` (96 px). Body text at least 34 px, code at least 28 px, titles 120 to 260 px.
- Emoji: `drawText` and `drawTerminal` draw emoji with Noto Color Emoji. `drawCodeBlock` does not: keep code lines ASCII. Keep astral characters out of code too (they break column math).
- Real data only. Program output, error text, baked code and numbers come from `info.data` (`data/facts.json`).

## 1. Scene module contract

Each file in `src/scenes/` default-exports one object:

```js
export default {
  id: 's3-english',          // must equal the file name without .js
  start: 16,                 // global seconds, fixed by BRIEF section 5
  end: 28,
  cues: [],                  // see section 6
  draw(ctx, t, info) { ... } // t = seconds since start (negative inside the lead-in pad, > end-start inside the tail pad)
};
```

`info` (the same object every call, one per scene per frame):

| field | meaning |
|---|---|
| `T` | global time in seconds (`frame / 60`) |
| `t` | local time, `T - start` (same as the `t` argument) |
| `frame` | global frame index, `round(T * 60)` |
| `dur` | `end - start` |
| `fps` | 60 |
| `W`, `H` | 1920, 1080 |
| `scene` | the scene id |
| `data` | parsed `data/facts.json` (see section 5) |
| `rng` | a seeded PRNG (`makeRng`) reset every frame, seeded from the scene id. Same sequence each frame. |
| `fx` | per-frame FX bus: `fx.shake(amountPx, seed?)`, `fx.flash(amount0to1, color?)` (section 3) |

Drawing rules: the compositor calls `draw` for every scene whose `[start - 0.5, end + 0.5]` contains the global time, in registry order (later scenes are on top). Draw nothing outside `0 <= t <= dur` unless you are building a transition. Each scene should paint its own background or wipe.

Registry: `src/scenes/index.js` exports `SCENES` (array in order) and `SCENE_BY_ID`. It throws at import if the scene times do not line up.

Frame compositor: `src/frame.js` exports `renderFrame(ctx, T, data, opts?)` and `SCENE_PAD` (0.5). Options: `{ only: [ids], grain: 0.04, vignette: 0.5, noFx: false }`. `ctx` may be any size: the frame is laid out at 1920x1080 and scaled to fit.

Stubs: all eight files are placeholders with the right id, start and end. Replace the whole file. Keep each scene self-contained (import only from `../engine/*`).

## 2. Engine exports

Import with relative paths, for example `import { drawText } from '../engine/draw.js';`.

### 2.1 `engine/timeline.js`

Constants: `W`=1920, `H`=1080, `FPS`=60, `BPM`=120, `BEAT`=0.5 (s), `BAR`=2 (s), `DURATION`=72, `TOTAL_FRAMES`=4320, `SAFE`=96.

| export | example |
|---|---|
| `beat(n)` / `bar(n)` | `beat(8) === 4.0`, `bar(4) === 8.0` |
| `beatOf(t)` / `barOf(t)` | `beatOf(4) === 8` |
| `snapBeat(t)` / `nextBeat(t)` | `snapBeat(8.23) === 8`, `nextBeat(8.1) === 8.5` |
| `timeToFrame(t)` / `frameToTime(f)` / `framesFor(sec)` | `framesFor(2) === 120` |
| `beatPhase(t)` | 0..1 position inside the current beat |
| `blink(t, period=0.5, duty=0.5)` | `blink(t)` is on for half of each beat (on the grid) |
| `clamp(x, a=0, b=1)`, `lerp(a,b,t)`, `invLerp(a,b,x)`, `wrap(x,m)` | `lerp(0, 100, 0.25) === 25` |
| `remap(x, inA, inB, outA, outB)` | `remap(5, 0, 10, 100, 200) === 150` |
| `progress(t, a, b)` | 0..1 clamped: `progress(8.5, 8, 9) === 0.5` |
| `smoothstep(e0, e1, x)` | Hermite 0..1 |
| `hashString(str)`, `hashInts(...n)`, `hash01(...n)` | `hash01(frame, 3)` in [0,1) |
| `mulberry32(seed)` | returns `next()` in [0,1) |
| `makeRng(seed)` | `{next, float(a,b), int(a,b), pick(arr), chance(p), shuffle(arr)}`; `int` includes both ends |
| `valueNoise1(x, seed=0)` | smooth noise in [-1, 1]: `valueNoise1(t * 3, 7)` |
| `valueNoise2(x, y, seed=0)` | 2D smooth noise in [-1, 1] |
| `typedChars(t, start, cps=14)` | characters typed by time t (integer): `drawCodeBlock(..., {visibleChars: typedChars(t, 1.0)})` |

### 2.2 `engine/ease.js`

All easings take `t` in [0,1] and return the eased value.

| export | example |
|---|---|
| `linear` | `linear(0.5) === 0.5` |
| `inQuad`, `outQuad`, `inOutQuad` (same for `Cubic`, `Quart`, `Quint`, `Expo`, `Sine`) | `outCubic(0.5) === 0.875` |
| `inBack(t, overshoot=1.70158)`, `outBack(...)`, `inOutBack(...)` | `outBack(t, 3)` = bigger boing |
| `outElastic(t, amplitude=1, period=0.3)`, `inElastic(...)`, `inOutElastic(t, amplitude=1, period=0.45)` | `outElastic(t, 1.2, 0.4)` |
| `EASE` | grouped: `EASE.quad.out(t)`, `EASE.expo.inOut(t)`, `EASE.back.out(t)`, `EASE.linear(t)` |
| `cubicBezier(x1, y1, x2, y2)` | returns `f(t)`, CSS-style: `const ease = cubicBezier(0.2, 0.8, 0.2, 1)` |
| `spring(t, {freq=2.2, damping=0.45})` | analytic damped spring, 0 to 1 from rest. Overshoots about 20 % at the default. `freq` is in Hz. `damping` 1 is critical. |
| `springBetween(t, from, to, opts?)` | `springBetween(t, 0, 100, {freq: 2.6, damping: 0.5})` |
| `eased(t, start, dur, fn=outCubic)` | tween clock: `eased(t, 8, 0.4, outExpo)` runs from t=8 to t=8.4 |

Use `spring` for pops and drops. Use `outExpo`/`outQuint` for entrances and `inOut` for moves. Use `inQuad`/`inCubic` for exits.

### 2.3 `engine/color.js`

| export | example |
|---|---|
| `PALETTE` | `PALETTE.gold`, `.night`, `.soil`, `.loam`, `.bark`, `.cream`, `.paper`, `.straw`, `.amber`, `.ember`, `.leaf`, `.leafDeep`, `.blush`, `.coral`, `.skin`, `.lilac`, `.spudStroke`, `.spudEye`, `.spudSpot`, `.spudShine`, `.spudLeafLight`, `.crt` (#0B0805), `.phosphor` (#FFB000) |
| `SYNTAX` | `SYNTAX.kw` (#F0A06A), `.str`, `.num`, `.comment`, `.fn` (lilac), `.literal`, `.ident`, `.punct`, `.type`, `.reg`, `.label` (gold), `.interp` (gold) |
| `hexToRgb(hex)` / `rgbToHex([r,g,b])` | `hexToRgb('#E8B945')` -> `[232, 185, 69]` |
| `mix(a, b, t)` | returns hex: `mix(PALETTE.loam, PALETTE.gold, 0.5)` |
| `withAlpha(hex, a)` / `rgba` (alias) | `withAlpha(PALETTE.night, 0.82)` -> `'rgba(20, 13, 8, 0.82)'` |
| `lighten(hex, t)` / `darken(hex, t)` | `darken(PALETTE.loam, 0.3)` |

Palette rule: use the named tokens only. No default black or white. Backgrounds are `night`, `soil`, `loam` or `cream`/`paper` for light scenes.

### 2.4 `engine/fonts.js`

Fonts are registered once by `registerFonts()` (frame.js, still.mjs and the render worker call it).

| alias | face | use |
|---|---|---|
| `Display` (`FAMILY.display`) | Lilita One | titles, big words, numbers |
| `Mono` (`FAMILY.mono`) | JetBrains Mono Regular | code, terminal |
| `MonoBold` / `MonoExtra` | JetBrains Mono Bold / ExtraBold | emphasis in code |
| `Inter` (`FAMILY.inter`) | Inter Regular | body |
| `InterSemi` / `InterBold` / `InterBlack` | Inter SemiBold / Bold / Black | taglines, headers |

Also: `FAMILY` (object of the aliases), `FONT_FILES`, `font(alias, size)` -> CSS string `'120px Display, monospace'`, `registerFonts()`, `ALIASES`. Max two families on screen (Display + Mono, or Inter + Mono).

### 2.5 `engine/draw.js`

Shapes:

| export | example |
|---|---|
| `roundRectPath(ctx, x, y, w, h, r)` | adds a sub-path, no fill |
| `fillRoundRect(ctx, x, y, w, h, r, fill?)` | `fillRoundRect(ctx, 96, 96, 400, 200, 24, PALETTE.loam)` |
| `strokeRoundRect(ctx, x, y, w, h, r, stroke?, lineWidth=2)` | |
| `clipRoundRect(ctx, x, y, w, h, r)` | clip, inside `ctx.save()` |
| `pill(ctx, x, y, w, h, fill, stroke=null, lineWidth=2)` | pill-shaped terminal or button |
| `circle(ctx, x, y, r, fill?)` | |
| `line(ctx, x1, y1, x2, y2, color, width=2, cap='round')` | |
| `fillBackground(ctx, color, w=W, h=H)` | `fillBackground(ctx, PALETTE.soil)` |
| `plate(ctx, x, y, w, h, {r=24, color, shadow=true})` | translucent dark plate behind callouts |

Text:

| export | example |
|---|---|
| `drawText(ctx, text, x, y, opts)` | `drawText(ctx, 'Hi', 960, 540, {font:'Display', size:200, color:PALETTE.gold, align:'center', baseline:'middle', letterSpacing:4, alpha:a, shadow:{color, blur:30, dy:10}, stroke:{color, width:6}})`. `align` is left, center or right. Returns the advance width. |
| `measureText(ctx, text, {font, size, letterSpacing})` | -> `{width, ascent, descent, height}` |
| `drawEmoji(ctx, ch, cx, cy, size=96)` | a single emoji centred on (cx, cy) |
| `splitEmoji(text)`, `hasEmoji(text)`, `EMOJI_FAMILY` | helpers for emoji runs |
| `layoutLetters(ctx, text, {font, size, letterSpacing})` | -> `{letters: [{ch, x, w}], total}` (kerning-aware) |
| `drawTextLetters(ctx, text, x, y, fn, opts)` | kinetic type, see below |
| `wrapText(ctx, text, {font, size, maxWidth, letterSpacing})` | -> string[] |
| `fitFontSize(ctx, text, {font, maxSize, minSize, maxWidth, letterSpacing})` | largest size that fits |
| `badge(ctx, text, cx, cy, opts)` | stamp badge centred on (cx, cy); `opts`: font (Display), size (96), color (bark), bg (gold), border (ember), borderWidth (8), radius (24), padX, padY, rotation (rad), letterSpacing, shadow. Returns `{w, h}`. |
| `windowChrome(ctx, {x, y, w, h, title, radius, bg, barColor, dots, dotR, barH=56, tab, titleFont, titleSize, titleColor})` | panel with 3 dots and file tab. Returns the content rect `{x, y, w, h, barH}`. |

`drawTextLetters(ctx, text, x, y, fn, opts)`: calls `fn(ctx, meta)` once per letter inside save/restore. The canvas is already translated to the letter's baseline-left origin, then the letter is drawn at (0, 0) unless `fn` returns `false`. `opts`: `font` (Display), `size` (120), `color` (gold), `letterSpacing`, `align`, `baseline`. `meta`: `{i, n, ch, text, x, y, w, cx, cy, size, total, font, color}`, where `cx, cy` is the glyph centre relative to the origin (use it to scale around the glyph). Example:

```js
drawTextLetters(ctx, 'PotatoLang', 960, 600, (c, m) => {
  const s = spring(t - m.i * (2 / 60), { freq: 2.2, damping: 0.4 });
  c.globalAlpha = clamp(s * 2);
  c.translate(m.cx, m.cy); c.scale(s, s); c.translate(-m.cx, -m.cy);
}, { font: 'Display', size: 230, align: 'center' });
```

Shadows and gradients:

| export | example |
|---|---|
| `setShadow(ctx, {color, blur, dx, dy})` / `clearShadow(ctx)` | state setters |
| `softShadow(ctx, opts?)` | defaults: rgba(0,0,0,.55), blur 40, dy 18 |
| `withShadow(ctx, shadowOpts, fn)` | save, shadow, `fn(ctx)`, restore |
| `groundShadow(ctx, cx, cy, rx, ry, alpha=0.4, color=night)` | soft contact shadow under Spud |
| `linearGradient(ctx, x0, y0, x1, y1, stops)` / `radialGradient(ctx, x, y, r0, r1, stops, x2?, y2?)` | stops: colours (evenly spaced) or `[[offset, colour], ...]`. Returns a CanvasGradient. |

Blocks of text are not auto-wrapped: call `wrapText` first.

### 2.6 `engine/spud.js`

`drawSpud(ctx, opts)` draws Spud from the real logo paths.

| option | meaning |
|---|---|
| `x, y` | position of the FEET (bottom centre of the body). Land Spud on a line at `y = line`. |
| `size` | px width of the 64-unit viewBox. Default 256 (body about 0.73 * size wide). |
| `squash` | `a` gives squashX = 1 + a and squashY = 1 / (1 + a). Volume stays the same. Negative a stretches. |
| `squashX`, `squashY` | explicit factors about the feet. Use `volumeSquash(a)` to keep volume. |
| `rotation` | radians. `pivot: 'feet'` (default) or `'centre'`. |
| `blink` | 0 open, 1 closed (closed eyes become arcs). |
| `squint` | 0..1, narrows the eyes and draws lids. |
| `look` | `{x, y}` in -1..1, moves the pupils. |
| `mouth` | `'smile'` (default), `'o'`, `'grin'`, `'flat'`, `'worry'`, `'none'`. |
| `sprout` | 0..1 grows the stem and two leaves (0 = no sprout). |
| `cheeks` | 0..1 blush. |
| `arm` | `{side: 'right'|'left', angle}`: a waving arm over the body edge. angle in radians from the outward horizontal, negative is up (-0.6 is a friendly hand). |
| `alpha` | 0..1 |

Example: `drawSpud(ctx, { x: 960, y: groundY, size: 300, squash: squashAmt, mouth: 'o', look: {x: 0.5, y: -0.2}, sprout: growT })`.

Returns geometry in px: `{x, y, size, scale, topY, bodyCentreX, bodyCentreY, leftX, rightX, bottomY, rotation}`. `spudMetrics(x, y, size, rotation)` gives the same numbers without drawing. `spudCentreOffset(size)` is the px distance from the feet to the body centre. `volumeSquash(a)` returns `{squashX, squashY}`.

### 2.7 `engine/highlight.js`

Syntax colouring. Concatenating the token texts always gives back the source line exactly.

| export | example |
|---|---|
| `highlightLines(lang, lines)` | -> `[[{text, color, type}, ...], ...]` (one array per line) |
| `highlight(lang, text)` | same, from a string split on `\n` |
| `tokenizeLine(lang, line, state={})` | low-level, returns `{tokens, state}` |
| `resolveLang(name)` | `'ptl'`, `'potatolang'` -> `'potato'`; `'rs'` -> `'rust'`; `'javascript'`, `'node'` -> `'js'`; `'py'` -> `'python'`; `'x86-64'`, `'nasm'`, `'gas'` -> `'asm'` |
| `TOKEN_COLORS`, `POTATO_KEYWORDS`, `POTATO_BUILTINS`, `POTATO_LITERALS`, `POTATO_TYPES` | word lists and colour map |
| `isPotatoCommentLine(line)` | whole-line comment check |

Languages: `'potato'`, `'rust'`, `'js'`, `'python'`, `'asm'` (GNU as, Intel syntax). Token types: `kw str num comment fn literal ident punct type reg label interp directive plain`. Builtins are coloured `fn` when followed by `(` or ` of `.

### 2.8 `engine/code.js`

| export | example |
|---|---|
| `drawCodeBlock(ctx, opts)` -> layout | see below |
| `drawTerminal(ctx, opts)` -> layout | plain coloured output lines, caret, prompt |
| `measureMono(ctx, fontSize, alias='Mono')` | -> `{adv, ascent, descent}` (advance = 0.6 * size for JetBrains Mono) |

`drawCodeBlock` options: `lines` (string[]), `lang` (default 'potato'), `x, y` (top-left of line 1), `fontSize` (28), `lineHeight` (1.5 * size), `font` ('Mono'), `visibleChars` (Infinity, or N for typing across all lines, or a number[] per line; counts UTF-16 units), `showLineNumbers` (gutter; the line being typed is gold), `cursor` (`true` = after the last visible character, or `{line, col, shape: 'block'|'bar'|'underscore', color, on}`), `cursorColor` (gold), `highlight` (`{line, color}` or an array: full-width plate), `colors` (overrides by token type), `alpha`.

`drawTerminal` options: `lines` (string | `{text, color}` | segment arrays), `x, y`, `fontSize` (34), `lineHeight`, `font`, `color` (cream), `visibleChars` (same as code), `caret` (`true` or `{on, color}`: blinking-style block after the last visible character; pass `on: blink(T)`), `prompt` (e.g. `'$ '`), `promptColor` (leaf), `alpha`.

Layout returned by both: `{x0, y0, adv, lineHeight, width, height, gutter, visible, lastLine, baseline(i), lineTop(i), charX(line, col)}`. Use `charX` to attach callouts to a token and `baseline(i)` to aim a caret or an underline.

Typing pattern: `visibleChars` = `Math.floor((t - startT) * 14)` for about 14 characters per second. Use `visibleChars` per line when the lines type one after another.

### 2.9 `engine/fx.js`

| export | example |
|---|---|
| `getGrainTiles(count=4, size=512, seed=7)` | cached noise tiles (built once) |
| `drawGrain(ctx, frame, {opacity=0.04, blend='overlay', size=512})` | whole-frame grain (renderFrame calls it) |
| `drawVignette(ctx, {strength=0.5, inner=0.55, color=night})` | corner darkening (renderFrame calls it) |
| `drawFlash(ctx, amount, color='#FFFFFF')` | full-frame flash 0..1 |
| `drawScanlines(ctx, {alpha=0.14, period=3, color='#000', region?})` | CRT lines |
| `withGlow(ctx, color, blur, fn)` | soft coloured glow around everything `fn` draws |
| `shakeOffset(frame, amount, seed=1)` | -> `{x, y}`, deterministic, peak `amount` px |
| `createFxBus()` | renderFrame creates one per frame |
| `motionSamples(ctx, drawAt, t, {samples=6, shutter=1/60})` | motion blur by time sampling: `drawAt(ctx, tSample)` draws one moving element; it runs `samples` times across the shutter with alpha 1/samples. drawAt must not reset `globalAlpha`. |
| `rgbSplit(ctx, {dx=6, dy=0, region?})` | RGB fringe on the whole layer (device space). Call last in the scene. |
| `glitch(ctx, {seed=1, amount=1, bands=10, maxShift=60, rgb=8})` | slice displacement plus RGB split, deterministic per seed. Call last. |

FX bus (scenes only use `info.fx`):

```js
// inside draw(ctx, t, info), on frames where the impact is active:
if (t < 0.15) info.fx.shake(10 * (1 - t / 0.15), 3);  // px, decays over 9 frames
if (t < 1 / 60 * 2) info.fx.flash(0.6);              // 2-frame flash
```

Shake amounts take the maximum over the calls in one frame. The compositor zooms by `1 + 2*amount/1080` so no edge shows.

### 2.10 `engine/particles.js`

Deterministic bursts: no state, evaluated analytically.

```js
const b = burst({ seed: 3, x: 960, y: 540, count: 40, speed: 900, kind: 'chip' });
drawBurst(ctx, b, t - impactT, { colors: [PALETTE.gold, PALETTE.amber, PALETTE.skin] });
```

| `burst` option | default | meaning |
|---|---|---|
| `seed` | 1 | same seed, same particles |
| `x, y` | 0 | origin (px) |
| `count` | 24 | particles |
| `speed` | 700 | px/s (each particle varies 0.45 to 1.2x) |
| `angle`, `spread` | -PI/2, 2PI | direction (up) and spread (rad) |
| `gravity` | 1600 | px/s^2, positive is down |
| `drag` | 0 | linear drag per second |
| `life`, `lifeJitter` | 1.2, 0.35 | seconds |
| `kind` | 'chip' | `'chip'` (potato-chip wedges), `'spark'` (glowing dots), `'confetti'` (3D flip rectangles) |
| `size`, `spin` | 14, 8 | px, rad/s |

`drawBurst(ctx, b, t, {colors, alpha})`: `t` is seconds since the burst. `burstPositions(b, t)` returns `[[x, y], ...]` for attaching labels.

### 2.11 `engine/` also

`engine/fonts.js`, `engine/color.js` and the other modules above have no side effects except `registerFonts()`, which you should not need to call inside scenes.

### 2.12 `src/data.js`

`loadFacts(path?)` returns the parsed `data/facts.json` (cached). Throws if gather has not run. `ROOT`, `FACTS_PATH`.

## 3. Compositor and FX order

For each frame: fill the 1920x1080 layer with `night`, draw each active scene in order, copy the layer to the output (with shake zoom and offset from `info.fx`), then flash, vignette and grain.

## 4. Review commands (use them, then look at the PNG)

```sh
cd /root/PotatoLang/launch-video
node src/still.mjs --at 8.0,9.5,12 [--scale 0.5]      # -> out/stills/frame-8.png, frame-9.5.png, frame-12.png
node src/still.mjs --sheet 16,28 [--cols 6 --rows 4] [--cell 320] [--no-fx]
                                                      # -> out/sheets/sheet-16-28.png (24 frames, labelled with time and frame)
node src/still.mjs --at 9 --no-fx                     # no vignette or grain: check raw shapes and alignment
node src/render.mjs --from 8 --to 10 --scale 0.5 --no-audio --out out/tmp/check.mp4   # quick clip
node scripts/gather.mjs                               # refresh data/facts.json from the real potato binary
```

Read the PNG with the Read tool to look at it. A contact sheet should have at least 24 frames (BRIEF section 8).

Full render: `node src/render.mjs [--from 0 --to 72] [--workers 4] [--scale 1] [--out out/potatolang-launch.mp4] [--no-audio] [--keep]`. Frames render in parallel (`src/render-worker.mjs`) into `out/segments/`, join with the concat demuxer (stream copy), then mux `out/soundtrack.wav` when present (AAC 48 kHz stereo 192k, trimmed to the same range, `-shortest`). Output: H.264 High, yuv420p, CRF 18, 60 fps, `+faststart`.

## 5. `data/facts.json` (as produced by `scripts/gather.mjs`)

Never hand-edit it. Re-run gather. The gather run prints a summary table.

```jsonc
{
  "version": "1.0.0",                // from `potato --version`
  "codename": "Russet",
  "generated_by": "scripts/gather.mjs",
  "snippets": {
    "hello":   { "code": "say \"hello world\"", "output": "hello world\n" },
    "english": { "code": "...15 lines...", "output": "POTATO PARTY TIME!\nRusset goes in the ground\n...mash!\n" },   // 15 code lines, 7 output lines
    "error": {
      "code": "new var harvest = 42\nsay \"Harvest: \" + harvets",
      "stderr": "🥔 Potato problem in farm.ptl, line 2 (while running)\n   |\n 2 | say ...\n   |   ^^^^^^^ There is no variable called 'harvets'.\n   = hint: Did you mean 'harvest'?\n",   // NO_COLOR, real
      "exit_code": 1,
      "file": "farm.ptl",
      "fixed_code": "new var harvest = 42\nsay \"Harvest: \" + harvest",
      "fixed_output": "Harvest: 42\n"
    },
    "bake": {
      "source": "...bake.ptl source (11 lines)...",
      "rust":   "...program part only (after '// ---- your program ----')...",
      "js":     "...program part only...",
      "python": "...program part only (after '# ---- your program ----')...",
      "asm":    "...program part only (after the 'Your program' banner)...",   // placeholder when asm unavailable
      "asm_full": "...whole x86-64 file...",
      "exe_cli_output": "...real output of potato bake hello.ptl --to exe...", // placeholder when unavailable
      "rust_full": "...whole baked file...", "js_full": "...", "python_full": "..."
    },
    "draw_potato": { "code": "draw potato", "output": "      .-~~~~~~-.\n ..." },   // real ASCII Spud
    "grow_frames": ["~~~~...\n           o", "           *\n           |\n~~~~\n         .---.\n...", "..."],  // 6 frames
    "grow_days": [0, 10, 20, 30, 40, 50]   // day label of each frame (0 = the seed)
  },
  "asm": {
    "available": false,        // true only when hello and bench both run and match the interpreter
    "placeholder": true,       // = !available
    "binary_bytes": null,      // hello.ptl built with as + ld (number when available)
    "lines": 2558,             // lines of bake.ptl asm (null if the bake fails)
    "note": "bench program failed on the x86-64 backend: exit 1: ..."
  },
  "bench": {
    "program": "fib(27) + a 1M-step loop",
    "program_file": "scripts/snippets/bench.ptl",
    "runs_per_backend": 3,
    "statistic": "median wall-clock ms of the whole process (startup included, rustc compile excluded)",
    "output": "fib(27) = 196418\nsum of 1 to 1000000 = 500000500000",
    "outputs_match": true,
    "results": [
      { "name": "Interpreter", "backend": "potato run", "ms": 784, "runs": [782, 809, 821], "output_ok": true },
      { "name": "Python", "backend": "potato bake --to python, python3", "ms": 1669, "runs": [...], "output_ok": true },
      { "name": "JavaScript", "backend": "potato bake --to js, node", "ms": 281, "runs": [...], "output_ok": true },
      { "name": "Rust", "backend": "potato bake --to rust, rustc -O", "ms": 45, "runs": [...], "output_ok": true, "compile_ms_not_counted": 2400 },
      { "name": "x86-64 ASM", "backend": "...", "ms": null, "runs": [], "output_ok": null, "placeholder": true }   // numbers when available
    ],
    "speedup": null,           // interpreter_ms / asm_ms, 1 decimal; null when asm is a placeholder
    "speedups": { "Interpreter": 1, "Python": 0.5, "JavaScript": 2.9, "Rust": 18 },   // vs interpreter
    "placeholder": true        // = !asm.available
  },
  "examples": {
    "count": 16,
    "names": ["99_potatoes", "countdown", "..."],
    "items": [{ "name": "countdown", "description": "Rocket launch countdown ..." }]
  },
  "facts": { "potato_fact": "Potatoes belong to the nightshade family, together with tomatoes and eggplants." },
  "placeholder": true          // true while the x86-64 backend is not verified
}
```

Notes for scene agents:

- Read `facts.placeholder` before showing asm numbers. When it is true, show the placeholder state, not the value. The final render must be made after gather runs with the working backend.
- `bench.results[].ms` values are integers (ms). Scene 6 wants lane times scaled so the slowest lands at 54.5 s; scale from these numbers.
- The `speedup` shown in scene 6 (`bench.speedup`) is native ASM vs the interpreter, 1 decimal.
- `snippets.bake.rust|js|python|asm` are the program part (the user code after the runtime). Show ~8 lines of them. The full text is in `*_full`.
- `examples.count` counts every example that `potato examples` lists (16 at this build).

## 6. Cue list contract (audio)

Each scene exports `cues: [{ t, sfx, gain?, pan? }]`:

- `t`: global seconds (not scene-local). Put the cue on the beat when it is a beat-locked moment.
- `sfx`: one of `'click' | 'boing' | 'impact' | 'whoosh' | 'pop' | 'glitch' | 'ding' | 'riser' | 'error' | 'tvoff' | 'type'`.
- `gain` (0..1, default 1), `pan` (-1..1, default 0).

The audio renderer imports `SCENES`, collects every `cues` array, and mixes the sounds over the score. Keep cues static (computed from constants and `info.data`, no randomness that changes between runs).

## 7. Files

- `src/engine/*.js`: the engine modules above. `src/engine/fonts.js` registers fonts.
- `src/scenes/index.js`: registry. `src/scenes/s1-cold-open.js` ... `s8-outro.js`: scene modules (stubs).
- `src/frame.js`: `renderFrame`. `src/data.js`: `loadFacts`.
- `src/still.mjs`: review stills and contact sheets. `src/render.mjs`, `src/render-worker.mjs`: full render.
- `scripts/gather.mjs`, `scripts/snippets/*.ptl`: real data. `data/facts.json`: its output.
- `fonts/`: the TTFs plus licence files.
