/* PotatoLang playground: tiny glue around potato.wasm.
 * Shared by the page (bake / tidy / version) and worker.js (running programs).
 * No wasm-bindgen: the module imports four functions from "env" and exports a
 * small C-style API (potato_run for classic programs, potato_sandbox for the
 * capability sandbox that returns a ptl.receipt/1 JSON receipt). */
(function (root) {
  'use strict';

  var REQUIRED = [
    'memory', 'potato_alloc', 'potato_free', 'potato_run', 'potato_bake',
    'potato_fmt', 'potato_version', 'potato_result_ptr', 'potato_result_len'
  ];
  var TARGETS = { rust: 0, javascript: 1, python: 2, asm: 3 };
  var DIALECTS = { python: 0, yukon: 1 };
  var encoder = new TextEncoder();

  function noop() {}

  /* module: a compiled WebAssembly.Module.
   * hooks: { print(text), error(text), sleep(ms) } (all optional). */
  async function create(module, hooks) {
    hooks = hooks || {};
    var onPrint = hooks.print || noop;
    var onError = hooks.error || noop;
    var onSleep = hooks.sleep || noop;
    var ex = null;
    // Streaming decoder: a multi-byte character may be split across two host_print calls.
    var printDecoder = new TextDecoder('utf-8');

    function bytes(ptr, len) {
      return new Uint8Array(ex.memory.buffer, ptr >>> 0, len >>> 0).slice();
    }
    function text(ptr, len) {
      return new TextDecoder('utf-8').decode(bytes(ptr, len));
    }

    var env = {
      host_print: function (ptr, len) {
        var t = printDecoder.decode(bytes(ptr, len), { stream: true });
        if (t) onPrint(t);
      },
      host_error: function (ptr, len) { onError(text(ptr, len)); },
      host_sleep: function (ms) { onSleep(ms); },
      host_time: function () { return Date.now(); }
    };

    var instance = await WebAssembly.instantiate(module, { env: env });
    ex = instance.exports;
    var missing = REQUIRED.filter(function (n) { return !(n in ex); });
    if (missing.length) {
      throw new Error('potato.wasm is missing the exports ' + missing.join(', ') +
        '. It may be out of date: rebuild it with `bash scripts/build-wasm.sh`.');
    }

    function put(str) {
      var b = encoder.encode(str);
      var ptr = ex.potato_alloc(b.length) >>> 0;
      new Uint8Array(ex.memory.buffer, ptr, b.length).set(b);
      return [ptr, b.length];
    }
    function withStrings(strs, fn) {
      var held = [];
      try {
        for (var i = 0; i < strs.length; i++) held.push(put(strs[i]));
        return fn(held);
      } finally {
        for (var j = 0; j < held.length; j++) {
          try { ex.potato_free(held[j][0], held[j][1]); } catch (e) { /* instance may be dead after a trap */ }
        }
      }
    }
    function result() {
      return text(ex.potato_result_ptr(), ex.potato_result_len());
    }

    return {
      run: function (src, stdin, seed) {
        var code = withStrings([src, stdin || ''], function (h) {
          return ex.potato_run(h[0][0], h[0][1], h[1][0], h[1][1], seed | 0);
        });
        var tail = printDecoder.decode();
        if (tail) onPrint(tail);
        return code;
      },
      bake: function (src, target) {
        var code = withStrings([src], function (h) {
          return ex.potato_bake(h[0][0], h[0][1], target | 0);
        });
        return { code: code, text: result() };
      },
      fmt: function (src) {
        var code = withStrings([src], function (h) {
          return ex.potato_fmt(h[0][0], h[0][1]);
        });
        return { code: code, text: result() };
      },
      version: function () {
        ex.potato_version();
        return result();
      },
      /* Whether this potato.wasm has the capability sandbox (potato_sandbox). */
      hasSandbox: function () {
        return typeof ex.potato_sandbox === 'function';
      },
      /* Run src in the strict capability sandbox. files: { path: text } mounted read-only.
       * dialect: 'python' or 'yukon'. fuel: instruction budget (0 = the default 1,000,000).
       * Returns { code, receipt } where receipt is the parsed ptl.receipt/1 object. */
      sandbox: function (src, files, dialect, fuel) {
        if (typeof ex.potato_sandbox !== 'function') {
          throw new Error('this potato.wasm has no sandbox: rebuild it with `bash scripts/build-wasm.sh`');
        }
        var packed = '';
        Object.keys(files || {}).forEach(function (k) { packed += k + '\0' + files[k] + '\0'; });
        var code = withStrings([src, packed], function (h) {
          return ex.potato_sandbox(h[0][0], h[0][1], h[1][0], h[1][1], dialect === 'yukon' ? 1 : 0, Number(fuel) || 0);
        });
        var text = result();
        return { code: code, json: text, receipt: JSON.parse(text) };
      }
    };
  }

  root.PotatoHost = { create: create, REQUIRED: REQUIRED, TARGETS: TARGETS, DIALECTS: DIALECTS };
})(typeof self !== 'undefined' ? self : globalThis);
