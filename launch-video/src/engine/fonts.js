// Font registration. Every weight is its own static TTF with its own alias, so weight selection
// never depends on variable-font support. Call registerFonts() once before drawing text
// (frame.js, still.mjs and the render worker all do this).
//
//   Display     Lilita One Regular      titles, big words, numbers
//   Mono        JetBrains Mono Regular  code, terminal
//   MonoBold    JetBrains Mono Bold
//   MonoExtra   JetBrains Mono ExtraBold
//   Inter       Inter Regular           body
//   InterSemi   Inter SemiBold          taglines
//   InterBold   Inter Bold
//   InterBlack  Inter Black

import { GlobalFonts } from '@napi-rs/canvas';
import { existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
export const FONT_DIR = join(HERE, '..', '..', 'fonts');

/** Alias names to use in ctx.font strings (or with font(alias, size)). */
export const FAMILY = Object.freeze({
  display: 'Display',
  mono: 'Mono',
  monoBold: 'MonoBold',
  monoExtra: 'MonoExtra',
  inter: 'Inter',
  interSemi: 'InterSemi',
  interBold: 'InterBold',
  interBlack: 'InterBlack',
});

/** The registration table: alias -> file inside fonts/. */
export const FONT_FILES = Object.freeze({
  Display: 'LilitaOne-Regular.ttf',
  Mono: 'JetBrainsMono-Regular.ttf',
  MonoBold: 'JetBrainsMono-Bold.ttf',
  MonoExtra: 'JetBrainsMono-ExtraBold.ttf',
  Inter: 'Inter-Regular.ttf',
  InterSemi: 'Inter-SemiBold.ttf',
  InterBold: 'Inter-Bold.ttf',
  InterBlack: 'Inter-Black.ttf',
});

let registered = false;

/** Register all fonts with GlobalFonts. Safe to call many times. Throws if a file is missing. */
export function registerFonts() {
  if (registered) return;
  for (const [alias, file] of Object.entries(FONT_FILES)) {
    const path = join(FONT_DIR, file);
    if (!existsSync(path)) {
      throw new Error(`Missing font ${path}. Re-download it as described in BRIEF section 3.`);
    }
    const ok = GlobalFonts.registerFromPath(path, alias);
    if (!ok) throw new Error(`Could not register font ${alias} from ${path}`);
  }
  registered = true;
}

/** CSS font string for ctx.font, e.g. font('Display', 120) -> '120px Display'. */
export function font(alias, size) {
  return `${size}px ${alias}, monospace`;
}

/** Aliases of families that are all registered (for a quick self-check). */
export const ALIASES = Object.freeze(Object.keys(FONT_FILES));
