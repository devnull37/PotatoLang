/* PotatoLang playground worker: runs programs off the main thread so that
 * infinite loops and long sleeps never freeze the page.
 *
 * page -> worker:
 *   { type: 'init', module }                  compiled WebAssembly.Module
 *   { type: 'run', source, stdin, seed }      run a classic program (one at a time)
 *   { type: 'sandbox', source, files, dialect, fuel }
 *                                             run in the capability sandbox
 * worker -> page:
 *   { type: 'ready' }                         after 'init'
 *   { type: 'out', text }                     program output (buffered, may hold partial lines)
 *   { type: 'clear' }                         program cleared the screen
 *   { type: 'error', text }                   rendered error report (plain text)
 *   { type: 'done', code, ms, crashed }       finished; exit code and wall time in ms
 *   { type: 'receipt', receipt, json, ms }    a sandbox run finished (ptl.receipt/1)
 */
'use strict';
importScripts('potato-host.js');

var wasmModule = null;
var CLEAR = '\x1b[2J\x1b[H';
var FLUSH_MS = 30;
var buffer = '';
var lastFlush = 0;

// Real blocking sleep when we can, busy-wait otherwise (this is a worker, so that is fine).
var sleepCell = null;
try {
  if (self.crossOriginIsolated && typeof SharedArrayBuffer === 'function' && typeof Atomics === 'object') {
    sleepCell = new Int32Array(new SharedArrayBuffer(4));
  }
} catch (e) {
  sleepCell = null;
}

function flush(final) {
  var keep = 0;
  if (!final) {
    // Do not split a clear-screen sequence across two messages.
    var k = buffer.lastIndexOf('\x1b');
    if (k !== -1 && buffer.length - k < CLEAR.length && CLEAR.indexOf(buffer.slice(k)) === 0) {
      keep = buffer.length - k;
    }
  }
  var out = buffer.slice(0, buffer.length - keep);
  buffer = buffer.slice(buffer.length - keep);
  if (out) postMessage({ type: 'out', text: out });
  lastFlush = performance.now();
}

function onPrint(text) {
  buffer += text;
  var i;
  while ((i = buffer.indexOf(CLEAR)) !== -1) {
    // Anything before the clear would be wiped anyway.
    buffer = buffer.slice(i + CLEAR.length);
    postMessage({ type: 'clear' });
  }
  if (performance.now() - lastFlush >= FLUSH_MS) flush(false);
}

function onError(text) {
  flush(true);
  postMessage({ type: 'error', text: text });
}

function onSleep(ms) {
  flush(true);
  ms = Number(ms);
  if (!(ms > 0)) return;
  if (sleepCell) {
    Atomics.wait(sleepCell, 0, 0, ms);
  } else {
    var end = performance.now() + ms;
    while (performance.now() < end) { /* spin */ }
  }
}

function crashText(err) {
  var msg = (err && err.message) || String(err);
  if (err instanceof RangeError || /call stack|stack overflow|recursion/i.test(msg)) {
    return '\u{1F954} Potato problem: the program went too deep (stack overflow).\n' +
      '   = hint: Is a function calling itself forever?';
  }
  if (typeof WebAssembly !== 'undefined' && err instanceof WebAssembly.RuntimeError) {
    return '\u{1F954} Spud tripped over a bug inside the interpreter (' + msg + ').\n' +
      '   This is not your fault. Please report it at https://github.com/devnull37/PotatoLang/issues';
  }
  return '\u{1F954} The playground could not run the program: ' + msg;
}

self.onmessage = async function (e) {
  var msg = e.data || {};
  if (msg.type === 'init') {
    wasmModule = msg.module;
    postMessage({ type: 'ready' });
    return;
  }
  if (msg.type === 'sandbox') {
    var started = performance.now();
    try {
      if (!wasmModule) throw new Error('potato.wasm is not loaded yet');
      var sb = await PotatoHost.create(wasmModule, {});
      started = performance.now();
      var r = sb.sandbox(String(msg.source || ''), msg.files || {}, msg.dialect || 'python', msg.fuel || 0);
      postMessage({ type: 'receipt', receipt: r.receipt, json: r.json, ms: Math.round(performance.now() - started) });
    } catch (err) {
      postMessage({ type: 'error', text: crashText(err) });
      postMessage({ type: 'done', code: 1, ms: Math.round(performance.now() - started), crashed: true });
    }
    return;
  }
  if (msg.type !== 'run') return;

  buffer = '';
  lastFlush = performance.now();
  var t0 = performance.now();
  var code = 0;
  var crashed = false;
  try {
    if (!wasmModule) throw new Error('potato.wasm is not loaded yet');
    var host = await PotatoHost.create(wasmModule, { print: onPrint, error: onError, sleep: onSleep });
    t0 = performance.now();
    code = host.run(String(msg.source || ''), String(msg.stdin || ''), msg.seed | 0);
  } catch (err) {
    crashed = true;
    code = 1;
    onError(crashText(err));
  }
  flush(true);
  postMessage({ type: 'done', code: code, ms: Math.round(performance.now() - t0), crashed: crashed });
};
