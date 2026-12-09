// Loads data/facts.json (written by scripts/gather.mjs from the real potato binary).
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
export const FACTS_PATH = join(ROOT, 'data', 'facts.json');

let cached = null;

/** Parsed facts.json. Throws a clear message if gather has not been run yet. */
export function loadFacts(path = FACTS_PATH) {
  if (cached && path === FACTS_PATH) return cached;
  if (!existsSync(path)) {
    throw new Error(`No ${path}. Run:  node scripts/gather.mjs`);
  }
  const data = JSON.parse(readFileSync(path, 'utf8'));
  if (path === FACTS_PATH) cached = data;
  return data;
}
