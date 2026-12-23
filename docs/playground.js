/* PotatoLang Playground. Plain JS, no dependencies. */
(function () {
  'use strict';

  // ---------------------------------------------------------------- helpers
  var $ = function (id) { return document.getElementById(id); };
  var KEYS = { source: 'potato-source', sourcePy: 'potato-source-py', stdin: 'potato-stdin', theme: 'potato-theme', mode: 'potato-mode', fuel: 'potato-fuel' };
  var store = {
    get: function (k) { try { return localStorage.getItem(k); } catch (e) { return null; } },
    set: function (k, v) { try { localStorage.setItem(k, v); } catch (e) { /* private mode */ } }
  };
  var TARGET_NAMES = { rust: 'Rust', javascript: 'JavaScript', python: 'Python', asm: 'x86-64 assembly' };

  var FALLBACK_EXAMPLES = [{
    name: 'hello',
    title: 'Hello',
    description: 'Say hello to Spud',
    source: [
      '# Say hello to Spud',
      'say "Hello, World!"',
      '',
      'let name = "friend"',
      'say "Hi {name}, welcome to PotatoLang {spud()}"',
      'draw potato',
      ''
    ].join('\n'),
    stdin: ''
  }];

  var FALLBACK_SANDBOX = [{
    name: 'hello_py',
    title: 'Hello, sandbox',
    description: 'Python 3 in the capability sandbox',
    source: 'names = ["russet", "yukon", "purple"]\nfor n in names:\n    print(f"hello, {n}")\nlen(names)\n'
  }];

  var POTATO_FACTS = [
    'Potatoes were the first vegetable grown in space, on Space Shuttle Columbia in 1995.',
    'Potatoes were first domesticated in the Andes of South America, thousands of years ago.',
    'There are more than 4,000 varieties of native potatoes, most of them in the Andes.',
    'A raw potato is about 80% water.',
    'Potatoes are in the nightshade family, together with tomatoes, peppers and eggplants.',
    'A potato is a tuber: a swollen underground stem, not a root.',
    'Sweet potatoes are not close relatives of potatoes; they belong to the morning glory family.',
    'China grows more potatoes than any other country.',
    'The United Nations named 2008 the International Year of the Potato.',
    'The Irish Potato Famine (1845 to 1852) was caused by the late blight, Phytophthora infestans.',
    'Antoine-Augustin Parmentier made potatoes popular in France in the late 1700s.',
    'Potatoes that turn green have been in the light; peel off the green parts before you cook them.'
  ];

  function escapeHtml(s) {
    return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }

  function toBase64Url(str) {
    var bytes = new TextEncoder().encode(str);
    var bin = '';
    for (var i = 0; i < bytes.length; i += 0x8000) {
      bin += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
    }
    return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  }
  function fromBase64Url(s) {
    s = s.replace(/-/g, '+').replace(/_/g, '/').replace(/\s+/g, '');
    while (s.length % 4) s += '=';
    var bin = atob(s);
    var bytes = new Uint8Array(bin.length);
    for (var i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  }

  var toastTimer = 0;
  function toast(msg) {
    var el = $('toast');
    el.textContent = msg;
    el.classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(function () { el.classList.remove('show'); }, 2600);
  }

  function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) {
      return navigator.clipboard.writeText(text).then(function () { return true; }, function () { return legacyCopy(text); });
    }
    return Promise.resolve(legacyCopy(text));
  }
  function legacyCopy(text) {
    var ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    var ok = false;
    try { ok = document.execCommand('copy'); } catch (e) { ok = false; }
    document.body.removeChild(ta);
    return ok;
  }

  // ---------------------------------------------------------------- elements
  var editorBox = $('editor');
  var src = $('source');
  var hlCode = $('highlight');
  var gutterLines = $('gutter-lines');
  var stdinEl = $('stdin');
  var stdinBox = $('stdin-box');
  var output = $('output');
  var statusEl = $('status');
  var runBtn = $('run');
  var stopBtn = $('stop');
  var examplesSel = $('examples');
  var versionChip = $('version');
  var fuelSel = $('fuel');
  var receiptBox = $('receipt');
  var modeBtns = Array.prototype.slice.call(document.querySelectorAll('[data-mode]'));
  var mode = location.hash === '#mode=classic' || store.get(KEYS.mode) === 'classic' ? 'classic' : 'python';
  var SANDBOX_FILES = (window.POTATO_SANDBOX_FILES && typeof window.POTATO_SANDBOX_FILES === 'object') ? window.POTATO_SANDBOX_FILES : {};

  // ---------------------------------------------------------------- theme
  var darkQuery = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;
  function currentTheme() {
    var t = document.documentElement.getAttribute('data-theme');
    if (t === 'light' || t === 'dark') return t;
    return darkQuery && darkQuery.matches ? 'dark' : 'light';
  }
  function updateThemeButton() {
    var dark = currentTheme() === 'dark';
    var btn = $('theme');
    btn.textContent = dark ? '☀ Light' : '☾ Dark';
    btn.setAttribute('aria-pressed', dark ? 'true' : 'false');
  }
  $('theme').addEventListener('click', function () {
    var next = currentTheme() === 'dark' ? 'light' : 'dark';
    document.documentElement.setAttribute('data-theme', next);
    store.set(KEYS.theme, next);
    updateThemeButton();
  });
  if (darkQuery && darkQuery.addEventListener) darkQuery.addEventListener('change', updateThemeButton);
  updateThemeButton();

  // ---------------------------------------------------------------- Spud
  var spudClicks = 0;
  $('spud').querySelector('.spud').addEventListener('animationend', function (ev) {
    ev.currentTarget.classList.remove('wiggling');
  });
  $('spud').addEventListener('click', function () {
    var btn = $('spud');
    // restart the wiggle
    var svg = btn.querySelector('.spud');
    svg.classList.remove('wiggling');
    void svg.getBoundingClientRect();
    svg.classList.add('wiggling');
    spudClicks++;
    if (spudClicks === 5) {
      btn.classList.add('sprouted');
      toast('Spud sprouted! Somebody left him in the cupboard too long.');
    } else if (spudClicks === 10) {
      btn.classList.remove('sprouted');
      spudClicks = 0;
      toast('Spud got a haircut.');
    }
  });

  // ---------------------------------------------------------------- facts
  var factIndex = Math.floor(Math.random() * POTATO_FACTS.length);
  function showFact() { $('fact').textContent = '\u{1F954} ' + POTATO_FACTS[factIndex]; }
  $('fact').addEventListener('click', function () {
    factIndex = (factIndex + 1 + Math.floor(Math.random() * (POTATO_FACTS.length - 1))) % POTATO_FACTS.length;
    showFact();
  });
  showFact();

  // ---------------------------------------------------------------- highlighting
  var KEYWORDS = new Set((
    'let var fn ret if elif else end while for in repeat break continue test assert say write ' +
    'draw potato and or not'
  ).split(' '));
  var LITERALS = new Set(['true', 'false', 'nothing']);
  var PY_KEYWORDS = new Set((
    'def class return if elif else for while in not and or is import from as with try except ' +
    'finally raise lambda pass break continue yield global nonlocal assert del async await'
  ).split(' '));
  var PY_LITERALS = new Set(['True', 'False', 'None', 'self']);
  var PY_BUILTINS = new Set((
    'print len range sum min max sorted list dict set tuple int float str bool abs round enumerate ' +
    'zip map filter any all isinstance open reversed super'
  ).split(' '));
  var BUILTINS = new Set((
    'len upper lower trim split join contains replace starts_with ends_with chars index_of slice ' +
    'number int float text round floor ceil abs sqrt min max random time range sort reverse copy pop pick ' +
    'shuffle sum type_of ask ask_num potato potato_fact mash peel spud sleep exit clear remove'
  ).split(' '));

  function tok(cls, s) { return '<span class="tok-' + cls + '">' + escapeHtml(s) + '</span>'; }

  function highlightLine(line) {
    var trimmed = line.replace(/^\s+/, '');
    if (/^#/.test(trimmed)) return tok('com', line);
    var out = '';
    var i = 0;
    var n = line.length;
    while (i < n) {
      var c = line[i];
      if (c === '"') {
        var j = i + 1;
        while (j < n && line[j] !== '"') j += line[j] === '\\' ? 2 : 1;
        j = Math.min(j + 1, n);
        out += tok('str', line.slice(i, j));
        i = j;
      } else if (c === "'") {
        var k = line.indexOf("'", i + 1);
        k = k === -1 ? n : k + 1;
        out += tok('str', line.slice(i, k));
        i = k;
      } else if (c === '#') {
        out += tok('com', line.slice(i));
        i = n;
      } else if (c >= '0' && c <= '9') {
        var m = /^\d+(\.\d+)?/.exec(line.slice(i));
        out += tok('num', m[0]);
        i += m[0].length;
      } else if (/[A-Za-z_]/.test(c)) {
        var w = /^[A-Za-z_][A-Za-z0-9_]*/.exec(line.slice(i))[0];
        var after = line.slice(i + w.length).match(/^\s*\(/);
        var py = mode === 'python';
        var lits = py ? PY_LITERALS : LITERALS;
        var kws = py ? PY_KEYWORDS : KEYWORDS;
        var fns = py ? PY_BUILTINS : BUILTINS;
        if (lits.has(w)) out += tok('lit', w);
        else if (after && fns.has(w)) out += tok('fn', w);
        else if (kws.has(w)) out += tok('kw', w);
        else if (fns.has(w) && !py) out += tok('fn', w);
        else out += escapeHtml(w);
        i += w.length;
      } else {
        var start = i;
        while (i < n && !/["'#\/0-9A-Za-z_]/.test(line[i])) i++;
        if (i === start) i++;
        out += escapeHtml(line.slice(start, i));
      }
    }
    return out;
  }

  var highlightOn = true;
  function highlight(text) {
    try {
      return text.split('\n').map(highlightLine).join('\n');
    } catch (e) {
      // Never let a highlighter bug hide the code: fall back to plain text.
      highlightOn = false;
      editorBox.classList.remove('hl');
      return escapeHtml(text);
    }
  }

  // ---------------------------------------------------------------- editor
  var lineCount = 0;
  function refreshEditor() {
    var v = src.value;
    var lines = 1;
    for (var i = 0; i < v.length; i++) if (v.charCodeAt(i) === 10) lines++;
    if (lines !== lineCount) {
      lineCount = lines;
      var s = '';
      for (var l = 1; l <= lines; l++) s += l + '\n';
      gutterLines.textContent = s;
    }
    if (highlightOn) hlCode.innerHTML = highlight(v) + '\n';
    syncScroll();
  }
  function syncScroll() {
    var y = src.scrollTop;
    var x = src.scrollLeft;
    gutterLines.style.transform = 'translateY(' + (-y) + 'px)';
    hlCode.style.transform = 'translate(' + (-x) + 'px,' + (-y) + 'px)';
  }
  if (highlightOn) editorBox.classList.add('hl');

  // Insert text at the selection, keeping the browser's undo history when possible.
  function insertText(text) {
    src.focus();
    var ok = false;
    try { ok = document.execCommand('insertText', false, text); } catch (e) { ok = false; }
    if (!ok) {
      src.setRangeText(text, src.selectionStart, src.selectionEnd, 'end');
      src.dispatchEvent(new Event('input'));
    }
  }
  function replaceAll(text) {
    if (text === src.value) return;
    src.focus();
    src.select();
    insertText(text);
    src.setSelectionRange(0, 0);
    src.scrollTop = 0;
    src.scrollLeft = 0;
    refreshEditor();
  }

  function indentSelection(dedent) {
    var v = src.value;
    var s = src.selectionStart;
    var e = src.selectionEnd;
    var multi = v.slice(s, e).indexOf('\n') !== -1;
    if (!dedent && !multi) {
      insertText('    ');
      return;
    }
    var lineStart = v.lastIndexOf('\n', s - 1) + 1;
    // A selection ending right at the start of a line does not include that line.
    var endAdj = e > s && v[e - 1] === '\n' ? e - 1 : e;
    var lineEnd = v.indexOf('\n', endAdj);
    if (lineEnd === -1) lineEnd = v.length;
    var lines = v.slice(lineStart, lineEnd).split('\n');
    var firstDelta = 0;
    var total = 0;
    var changed = lines.map(function (line, idx) {
      var d;
      if (dedent) {
        var m = /^( {1,4}|\t)/.exec(line);
        d = m ? -m[0].length : 0;
        line = line.slice(-d);
      } else {
        d = line.length ? 4 : 0;
        line = (line.length ? '    ' : '') + line;
      }
      if (idx === 0) firstDelta = d;
      total += d;
      return line;
    }).join('\n');
    if (total === 0) return;
    src.setSelectionRange(lineStart, lineEnd);
    insertText(changed);
    if (multi) {
      src.setSelectionRange(lineStart, lineEnd + total);
    } else {
      var caret = Math.max(lineStart, s + firstDelta);
      src.setSelectionRange(caret, caret);
    }
  }

  src.addEventListener('keydown', function (ev) {
    if (ev.key === 'Tab' && !ev.ctrlKey && !ev.metaKey && !ev.altKey) {
      ev.preventDefault();
      indentSelection(ev.shiftKey);
    } else if (ev.key === 'Enter' && !ev.ctrlKey && !ev.metaKey && !ev.altKey && !ev.shiftKey && !ev.isComposing) {
      // keep the indentation of the current line
      var v = src.value;
      var lineStart = v.lastIndexOf('\n', src.selectionStart - 1) + 1;
      var indent = /^[ \t]*/.exec(v.slice(lineStart, src.selectionStart))[0];
      if (indent) {
        ev.preventDefault();
        insertText('\n' + indent);
      }
    }
  });

  var saveTimer = 0;
  function saveSoon() {
    clearTimeout(saveTimer);
    saveTimer = setTimeout(saveNow, 300);
  }
  function saveNow() {
    clearTimeout(saveTimer);
    store.set(mode === 'python' ? KEYS.sourcePy : KEYS.source, src.value);
    if (mode === 'classic') store.set(KEYS.stdin, stdinEl.value);
  }
  src.addEventListener('input', function () {
    refreshEditor();
    saveSoon();
    // A shared link no longer matches once the code changes.
    if (/^#code=/.test(location.hash) && history.replaceState) {
      history.replaceState(null, '', location.pathname + location.search);
    }
  });
  src.addEventListener('scroll', syncScroll);
  stdinEl.addEventListener('input', saveSoon);
  window.addEventListener('pagehide', saveNow);
  window.addEventListener('beforeunload', saveNow);

  // ---------------------------------------------------------------- output
  var MAX_OUTPUT = 300000;
  var outputLen = 0;
  var ANSI = /\x1b\[[0-9;?]*[A-Za-z]/g;

  function nearBottom() {
    return output.scrollHeight - output.scrollTop - output.clientHeight < 40;
  }
  function appendOutput(text, cls) {
    if (!text) return;
    var stick = nearBottom();
    var last = output.lastChild;
    if (!cls && last && last.nodeType === 3) {
      last.appendData(text);
    } else if (cls) {
      var span = document.createElement('span');
      span.className = cls;
      span.textContent = text;
      output.appendChild(span);
    } else {
      output.appendChild(document.createTextNode(text));
    }
    outputLen += text.length;
    while (outputLen > MAX_OUTPUT && output.firstChild) {
      var first = output.firstChild;
      var over = outputLen - MAX_OUTPUT;
      var len = first.textContent.length;
      if (len <= over || first.nodeType !== 3) {
        output.removeChild(first);
        outputLen -= len;
      } else {
        first.deleteData(0, over);
        outputLen -= over;
      }
    }
    if (stick) output.scrollTop = output.scrollHeight;
  }
  function outputEndsWithNewline() {
    var t = output.lastChild ? output.lastChild.textContent : '';
    return !t || t[t.length - 1] === '\n';
  }
  function printOut(text) { appendOutput(text.replace(ANSI, '')); }
  function printErr(text) {
    if (!outputEndsWithNewline()) appendOutput('\n');
    appendOutput(text.replace(ANSI, '').replace(/\n?$/, '\n'), 'err');
  }
  function printNote(text) { appendOutput(text, 'note'); }
  function clearOutput() {
    output.textContent = '';
    outputLen = 0;
  }
  function setStatus(text, kind) {
    statusEl.textContent = text;
    statusEl.className = 'status' + (kind ? ' ' + kind : '');
  }

  // ---------------------------------------------------------------- tabs
  var tabs = Array.prototype.slice.call(document.querySelectorAll('.tab'));
  var panels = {};
  Array.prototype.forEach.call(document.querySelectorAll('.panel'), function (p) {
    panels[p.getAttribute('data-panel')] = p;
  });
  function switchTab(name) {
    tabs.forEach(function (t) {
      t.setAttribute('aria-selected', t.getAttribute('data-tab') === name ? 'true' : 'false');
    });
    Object.keys(panels).forEach(function (k) { panels[k].hidden = k !== name; });
  }
  tabs.forEach(function (t) {
    t.addEventListener('click', function () {
      var name = t.getAttribute('data-tab');
      if (name === 'output') switchTab('output');
      else bake(name);
    });
  });

  // ---------------------------------------------------------------- wasm
  var wasmModule = null;
  var wasmError = null;
  var wasmReady = loadWasm();

  function missingWasmText() {
    return '\u{1F954} Spud cannot find his oven: docs/potato.wasm did not load.\n\n' +
      'Build it from the repository root with:\n\n' +
      '    bash scripts/build-wasm.sh\n\n' +
      'then serve the docs/ folder over HTTP, for example:\n\n' +
      '    python3 -m http.server -d docs 8000\n\n' +
      '(Browsers will not load WebAssembly or workers from file:// pages.)\n' +
      (wasmError ? '\nDetails: ' + wasmError + '\n' : '');
  }

  async function loadWasm() {
    try {
      if (typeof WebAssembly !== 'object') throw new Error('this browser does not support WebAssembly');
      var resp = await fetch('potato.wasm');
      if (!resp.ok) throw new Error('HTTP ' + resp.status + ' for potato.wasm');
      var mod;
      if (WebAssembly.compileStreaming) {
        try {
          mod = await WebAssembly.compileStreaming(resp.clone());
        } catch (e) {
          mod = null; // wrong MIME type on some static hosts; fall back below
        }
      }
      if (!mod) mod = await WebAssembly.compile(await resp.arrayBuffer());
      // Smoke test: instantiate once and ask for the version.
      var host = await PotatoHost.create(mod, {});
      var version = host.version();
      wasmModule = mod;
      versionChip.textContent = version || 'PotatoLang';
      versionChip.title = 'Interpreter version: ' + (version || 'unknown');
      if (worker) worker.postMessage({ type: 'init', module: wasmModule });
      return true;
    } catch (err) {
      wasmError = (err && err.message) || String(err);
      versionChip.textContent = 'oven not built';
      versionChip.title = 'docs/potato.wasm did not load: ' + wasmError;
      clearOutput();
      printErr(missingWasmText());
      setStatus('No interpreter loaded.', 'bad');
      return false;
    }
  }

  // ---------------------------------------------------------------- worker
  var worker = null;
  var running = false;
  var runStartedAt = 0;

  function spawnWorker() {
    try {
      worker = new Worker('worker.js');
    } catch (err) {
      worker = null;
      wasmError = wasmError || ('could not start the worker: ' + ((err && err.message) || err));
      return;
    }
    worker.onmessage = onWorkerMessage;
    worker.onerror = function (ev) {
      ev.preventDefault();
      var msg = ev.message || 'the worker failed to start';
      if (running) {
        printErr('\u{1F954} The playground worker crashed: ' + msg);
        finishRun();
        setStatus('Worker crashed', 'bad');
      }
      restartWorker();
    };
    if (wasmModule) worker.postMessage({ type: 'init', module: wasmModule });
  }
  function restartWorker() {
    if (worker) worker.terminate();
    worker = null;
    spawnWorker();
  }

  function onWorkerMessage(ev) {
    var msg = ev.data || {};
    switch (msg.type) {
      case 'out':
        if (running) printOut(msg.text);
        break;
      case 'clear':
        if (running) clearOutput();
        break;
      case 'error':
        if (running) printErr(msg.text);
        break;
      case 'receipt':
        if (!running) break;
        finishRun();
        showReceipt(msg.receipt, msg.json, msg.ms);
        break;
      case 'done':
        if (!running) break;
        finishRun();
        if (msg.code === 0) {
          setStatus('Cooked in ' + msg.ms + ' ms', 'ok');
        } else if (msg.crashed) {
          setStatus('Interpreter crashed after ' + msg.ms + ' ms', 'bad');
        } else {
          var why = msg.code === 1 ? ' (runtime error)' : msg.code === 2 ? ' (syntax error)' : '';
          setStatus('Exit code ' + msg.code + why, 'bad');
        }
        break;
    }
  }

  function setRunning(on) {
    running = on;
    runBtn.disabled = on;
    runBtn.classList.toggle('running', on);
    stopBtn.disabled = !on;
  }
  function finishRun() {
    setRunning(false);
  }

  async function cook() {
    if (running) return;
    switchTab('output');
    await wasmReady;
    if (!wasmModule) {
      clearOutput();
      printErr(missingWasmText());
      setStatus('No interpreter loaded.', 'bad');
      return;
    }
    if (!worker) spawnWorker();
    if (!worker) {
      clearOutput();
      printErr(missingWasmText());
      setStatus('Could not start the worker.', 'bad');
      return;
    }
    saveNow();
    clearOutput();
    setRunning(true);
    runStartedAt = performance.now();
    if (mode === 'python') {
      receiptBox.hidden = true;
      setStatus('Running in the sandbox…');
      worker.postMessage({ type: 'sandbox', source: src.value, files: SANDBOX_FILES, dialect: 'python', fuel: Number(fuelSel.value) || 0 });
      return;
    }
    setStatus('Cooking…');
    worker.postMessage({ type: 'run', source: src.value, stdin: stdinEl.value, seed: 0 });
  }

  // ---------------------------------------------------------------- sandbox receipt
  var lastReceiptJson = '';
  function groupDigits(n) {
    return String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  }
  function showReceipt(r, json, ms) {
    r = r || {};
    if (r.stdout) printOut(r.stdout);
    var err = r.error;
    if (r.result !== null && r.result !== undefined) {
      if (!outputEndsWithNewline()) appendOutput('\n');
      printNote('=> ' + JSON.stringify(r.result) + '\n');
    }
    if (err) {
      var where = err.line ? ' (line ' + err.line + (err.col ? ', col ' + err.col : '') + ')' : '';
      var text = err.code + where + ': ' + err.message + (err.hint ? '\n  hint: ' + err.hint : '');
      printErr(text);
    }
    var denied = r.capabilities_denied || [];
    $('r-status').textContent = r.ok ? 'ok' : (err ? err.code : 'exit ' + r.exit_code);
    $('r-status').className = 'rchip ' + (r.ok ? 'good' : 'fault');
    $('r-fuel').textContent = groupDigits(r.fuel_used || 0);
    $('r-time').textContent = typeof r.elapsed_ms === 'number' ? r.elapsed_ms.toFixed(r.elapsed_ms < 10 ? 2 : 1) : String(ms);
    $('r-denied').textContent = denied.length ? denied.join(', ') : 'none';
    $('r-caps').className = 'rchip' + (denied.length ? ' fault' : '');
    try { lastReceiptJson = JSON.stringify(JSON.parse(json), null, 2); } catch (e) { lastReceiptJson = String(json || ''); }
    $('r-json').textContent = lastReceiptJson;
    receiptBox.hidden = false;
    if (r.ok) {
      setStatus('Sandbox run ok in ' + ms + ' ms', 'ok');
    } else if (err && err.code === 'R222') {
      setStatus('Blocked: ' + err.code + ' capability denied (' + (denied[0] || 'effect') + ')', 'bad');
    } else if (err && /^R22[3-6]$/.test(err.code)) {
      setStatus('Stopped by a budget: ' + err.code, 'bad');
    } else {
      setStatus('Failed: ' + (err ? err.code : 'exit ' + r.exit_code), 'bad');
    }
  }
  $('r-copy').addEventListener('click', function () {
    copyText(lastReceiptJson).then(function (ok) { toast(ok ? 'Receipt JSON copied' : 'Could not copy, select the JSON by hand'); });
  });
  fuelSel.addEventListener('change', function () { store.set(KEYS.fuel, fuelSel.value); });
  (function () {
    var f = store.get(KEYS.fuel);
    if (f && fuelSel.querySelector('option[value="' + f + '"]')) fuelSel.value = f;
  })();

  function stop() {
    if (!running) return;
    restartWorker();
    finishRun();
    if (!outputEndsWithNewline()) appendOutput('\n');
    printNote('[stopped]\n');
    setStatus('Stopped after ' + Math.round(performance.now() - runStartedAt) + ' ms', 'bad');
  }

  runBtn.addEventListener('click', cook);
  stopBtn.addEventListener('click', stop);
  document.addEventListener('keydown', function (ev) {
    if ((ev.ctrlKey || ev.metaKey) && ev.key === 'Enter') {
      ev.preventDefault();
      cook();
    } else if (ev.key === 'Escape' && running) {
      stop();
    }
  });

  // ---------------------------------------------------------------- bake & tidy
  var bakeCache = {};
  async function bake(target) {
    switchTab(target);
    var panel = panels[target];
    var pre = panel.querySelector('.baked');
    var code = pre.querySelector('code');
    await wasmReady;
    if (!wasmModule) {
      pre.classList.add('err');
      code.textContent = missingWasmText();
      return;
    }
    var source = src.value;
    if (bakeCache[target] === source) return;
    var text;
    var failed = false;
    try {
      var host = await PotatoHost.create(wasmModule, {});
      var r = host.bake(source, PotatoHost.TARGETS[target]);
      text = r.text;
      failed = r.code !== 0;
    } catch (err) {
      text = '\u{1F954} Spud tripped while baking: ' + ((err && err.message) || err);
      failed = true;
    }
    code.textContent = text.replace(ANSI, '');
    pre.classList.toggle('err', failed);
    pre.scrollTop = 0;
    if (target === 'asm' && !failed) {
      // The runtime comes first; jump straight to the code made for this program.
      var at = text.split('\n').findIndex(function (l) { return l.indexOf('#  Your program') === 0; });
      var lh = parseFloat(getComputedStyle(code).lineHeight) || 21;
      if (at > 0) pre.scrollTop = Math.max(0, (at - 1) * lh);
    }
    bakeCache[target] = failed ? null : source;
    setStatus(failed ? 'Could not bake to ' + TARGET_NAMES[target] : 'Baked to ' + TARGET_NAMES[target], failed ? 'bad' : 'ok');
  }
  Array.prototype.forEach.call(document.querySelectorAll('[data-bake]'), function (b) {
    b.addEventListener('click', function () { bake(b.getAttribute('data-bake')); });
  });
  Array.prototype.forEach.call(document.querySelectorAll('[data-copy]'), function (b) {
    b.addEventListener('click', function () {
      var target = b.getAttribute('data-copy');
      var text = panels[target].querySelector('code').textContent;
      copyText(text).then(function (ok) {
        toast(ok ? TARGET_NAMES[target] + ' code copied' : 'Could not copy, select the code by hand');
      });
    });
  });

  $('tidy').addEventListener('click', async function () {
    await wasmReady;
    if (!wasmModule) {
      switchTab('output');
      clearOutput();
      printErr(missingWasmText());
      return;
    }
    try {
      var host = await PotatoHost.create(wasmModule, {});
      var r = host.fmt(src.value);
      if (r.code === 0) {
        if (r.text === src.value) {
          toast('Already formatted');
        } else {
          replaceAll(r.text);
          toast('Formatted');
        }
        setStatus('Formatted', 'ok');
      } else {
        if (running) stop();
        switchTab('output');
        clearOutput();
        printErr(r.text);
        setStatus('fmt found a syntax error', 'bad');
      }
    } catch (err) {
      switchTab('output');
      printErr('\u{1F954} Spud tripped while formatting: ' + ((err && err.message) || err));
    }
  });

  // ---------------------------------------------------------------- share
  function shareUrl() {
    var hash = '#code=' + toBase64Url(src.value);
    if (mode === 'python') hash += '&mode=py';
    else if (stdinEl.value) hash += '&in=' + toBase64Url(stdinEl.value);
    return location.href.split('#')[0] + hash;
  }
  $('share').addEventListener('click', function () {
    var url = shareUrl();
    if (history.replaceState) history.replaceState(null, '', url);
    else location.hash = url.split('#')[1];
    copyText(url).then(function (ok) {
      toast(ok ? 'Link copied, go share your spud' : 'Link is in the address bar, copy it from there');
    });
  });

  function readHash() {
    var h = location.hash.replace(/^#/, '');
    if (!/^code=/.test(h)) return null;
    var parts = {};
    h.split('&').forEach(function (kv) {
      var i = kv.indexOf('=');
      if (i > 0) parts[kv.slice(0, i)] = kv.slice(i + 1);
    });
    try {
      return {
        source: fromBase64Url(parts.code || ''),
        stdin: parts['in'] ? fromBase64Url(parts['in']) : '',
        mode: parts.mode === 'py' ? 'python' : 'classic'
      };
    } catch (e) {
      toast('That share link looks squashed, could not read it');
      return null;
    }
  }
  window.addEventListener('hashchange', function () {
    var shared = readHash();
    if (shared) {
      if (shared.mode !== mode) setMode(shared.mode, true);
      replaceAll(shared.source);
      stdinEl.value = shared.stdin;
      if (shared.stdin) stdinBox.open = true;
      saveNow();
    }
  });

  // ---------------------------------------------------------------- examples & mode
  var classicExamples = Array.isArray(window.POTATO_EXAMPLES) && window.POTATO_EXAMPLES.length
    ? window.POTATO_EXAMPLES
    : FALLBACK_EXAMPLES;
  var sandboxExamples = Array.isArray(window.POTATO_SANDBOX_EXAMPLES) && window.POTATO_SANDBOX_EXAMPLES.length
    ? window.POTATO_SANDBOX_EXAMPLES
    : FALLBACK_SANDBOX;
  var examples = mode === 'python' ? sandboxExamples : classicExamples;

  function fillExamples() {
    while (examplesSel.options.length > 1) examplesSel.remove(1);
    examples.forEach(function (ex, i) {
      var opt = document.createElement('option');
      opt.value = String(i);
      opt.textContent = ex.title || ex.name;
      if (ex.description) opt.title = ex.description;
      examplesSel.appendChild(opt);
    });
  }
  examplesSel.addEventListener('change', function () {
    var ex = examples[Number(examplesSel.value)];
    examplesSel.value = '';
    if (!ex) return;
    replaceAll(ex.source || '');
    stdinEl.value = ex.stdin || '';
    if (ex.stdin) stdinBox.open = true;
    bakeCache = {};
    saveNow();
    setStatus('Loaded ' + (ex.title || ex.name) + (ex.description ? ': ' + ex.description : ''));
    src.focus();
  });

  /* Switch between the Python sandbox and classic PotatoLang. Each mode keeps its own code. */
  function setMode(next, quiet) {
    if (next !== 'python' && next !== 'classic') next = 'python';
    if (running) stop();
    if (!quiet && next !== mode) saveNow();
    mode = next;
    store.set(KEYS.mode, mode);
    document.body.classList.toggle('mode-python', mode === 'python');
    document.body.classList.toggle('mode-classic', mode === 'classic');
    modeBtns.forEach(function (b) {
      b.setAttribute('aria-checked', b.getAttribute('data-mode') === mode ? 'true' : 'false');
    });
    src.setAttribute('aria-label', mode === 'python' ? 'Python source code' : 'PotatoLang source code');
    examples = mode === 'python' ? sandboxExamples : classicExamples;
    fillExamples();
    switchTab('output');
    receiptBox.hidden = true;
    bakeCache = {};
    if (!quiet) {
      var saved = store.get(mode === 'python' ? KEYS.sourcePy : KEYS.source);
      src.value = saved ? saved : (examples[0].source || '');
      stdinEl.value = mode === 'classic' ? (store.get(KEYS.stdin) || examples[0].stdin || '') : '';
      src.scrollTop = 0;
      refreshEditor();
      clearOutput();
      setStatus(mode === 'python' ? 'Python sandbox: deny-by-default, with a receipt for every run.' : 'Classic PotatoLang: ready to cook.');
    }
  }
  modeBtns.forEach(function (b) {
    b.addEventListener('click', function () { setMode(b.getAttribute('data-mode')); });
  });

  // ---------------------------------------------------------------- startup
  (function init() {
    var shared = readHash();
    if (shared) mode = shared.mode;
    setMode(mode, true);
    var savedSrc = store.get(mode === 'python' ? KEYS.sourcePy : KEYS.source);
    var savedIn = mode === 'classic' ? store.get(KEYS.stdin) : '';
    if (shared) {
      src.value = shared.source;
      stdinEl.value = shared.stdin;
    } else if (savedSrc !== null && savedSrc !== '') {
      src.value = savedSrc;
      stdinEl.value = savedIn || '';
    } else {
      src.value = examples[0].source || '';
      stdinEl.value = examples[0].stdin || '';
    }
    if (stdinEl.value) stdinBox.open = true;
    refreshEditor();
    spawnWorker();
  })();
})();
