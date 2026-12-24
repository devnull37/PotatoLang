/* The demos of the start page: each one runs in the sandbox (potato.wasm) in a worker. */
(function () {
  'use strict';
  var DEMOS = {
    first: "orders = [('north', 3), ('south', 5), ('north', 4)]\n" +
      "total = {}\n" +
      "for region, count in orders:\n" +
      "    total[region] = total.get(region, 0) + count\n" +
      "total",
    deny: "import os\n\n" +
      "try:\n" +
      "    print(open('/etc/passwd').read())\n" +
      "except BaseException:\n" +
      "    print('you never see this')",
    loop: "n = 1\n" +
      "while n > 0:\n" +
      "    n += 1",
    property: "from typing import Annotated\n" +
      "from ptl_verify import check\n\n" +
      "def discount(price: int, percent: int) -> int:\n" +
      "    return price - round(price * percent / 100 + 0.5)\n\n" +
      "def prop_discount(price: int, percent: Annotated[int, range(101)]):\n" +
      "    if price >= 0:\n" +
      "        assert 0 <= discount(price, percent) <= price\n\n" +
      "print(check(prop_discount))",
    proof: "from ptl_verify import prove\n\n" +
      "def share(cents: int, people: int, who: int) -> int:\n" +
      "    each, rest = divmod(cents, people)\n" +
      "    return each + (who < rest)\n\n" +
      "def prop_no_cent_is_lost(cents: int):\n" +
      "    assert share(cents, 3, 0) + share(cents, 3, 1) + share(cents, 3, 2) == cents\n\n" +
      "print(prove(prop_no_cent_is_lost))",
    race: "import asyncio\n" +
      "from ptl_verify import check\n\n" +
      "class Account:\n" +
      "    balance = 100\n\n" +
      "    async def take(self, amount):\n" +
      "        if self.balance >= amount:\n" +
      "            await asyncio.sleep(0)      # ask the bank\n" +
      "            self.balance -= amount\n\n" +
      "async def test_two_at_once():\n" +
      "    account = Account()\n" +
      "    await asyncio.gather(account.take(60), account.take(60))\n" +
      "    assert account.balance >= 0, account.balance\n\n" +
      "print(check(test_two_at_once))",
    model: "from ptl_verify import Model, check\n\n" +
      "class Airlock(Model):\n" +
      "    def init(self):\n" +
      "        return (False, False)       # inner, outer door open\n\n" +
      "    def actions(self, state):\n" +
      "        return ['inner', 'outer']\n\n" +
      "    def step(self, state, action):\n" +
      "        inner, outer = state\n" +
      "        if action == 'inner':\n" +
      "            return None if outer else (not inner, outer)\n" +
      "        return (inner, not outer)   # forgot to look at the inner door\n\n" +
      "    def check(self, state):\n" +
      "        return state != (True, True)\n\n" +
      "print(check(Airlock))"
  };
  var LIMIT_MS = 20000;
  var worker = null;
  var ready = null;
  var current = null;

  function start() {
    if (ready) return ready;
    var broken = new Promise(function (resolve, reject) {
      worker = new Worker('worker.js');
      worker.onerror = function () { reject(new Error('worker.js did not start')); };
      setTimeout(function () { reject(new Error('the engine did not start in 60 s')); }, 60000);
    });
    var loaded = fetch('potato.wasm').then(function (r) {
      if (!r.ok) throw new Error('potato.wasm did not load (' + r.status + ')');
      return r.arrayBuffer();
    }).then(function (b) { return WebAssembly.compile(b); }).then(function (module) {
      return new Promise(function (resolve, reject) {
        worker.onmessage = function (e) {
          if (e.data.type === 'ready') { worker.onmessage = onMessage; resolve(); }
          else if (e.data.type === 'error') reject(new Error(e.data.text));
        };
        worker.postMessage({ type: 'init', module: module });
      });
    });
    ready = Promise.race([loaded, broken]);
    ready.catch(stop);
    return ready;
  }

  function stop() {
    if (worker) worker.terminate();
    worker = null;
    ready = null;
  }

  function onMessage(e) {
    var m = e.data;
    if (!current) return;
    if (m.type === 'receipt') current.done(m.receipt, null, m.ms);
    else if (m.type === 'error') current.done(null, m.text, 0);
  }

  function run(source) {
    return start().then(function () {
      return new Promise(function (resolve) {
        var timer = setTimeout(function () { stop(); finish(null, 'stopped by this page after 20 s', 0); }, LIMIT_MS);
        function finish(receipt, error, ms) {
          clearTimeout(timer);
          current = null;
          resolve({ receipt: receipt, error: error, ms: ms });
        }
        current = { done: finish };
        worker.postMessage({ type: 'sandbox', source: source, files: {}, dialect: 'python', fuel: 1000000 });
      });
    });
  }

  function toHash(text) {
    var bytes = new TextEncoder().encode(text);
    var s = '';
    bytes.forEach(function (b) { s += String.fromCharCode(b); });
    return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  }

  function build(box) {
    var source = DEMOS[box.dataset.demo];
    var text = document.createElement('textarea');
    text.value = source;
    text.spellcheck = false;
    text.setAttribute('autocapitalize', 'off');
    text.setAttribute('aria-label', 'Python program, you can change it');
    var link = document.createElement('a');
    link.textContent = 'Open in the playground';
    function fit() {
      text.rows = text.value.split('\n').length;
      link.href = 'playground.html#code=' + toHash(text.value) + '&mode=py';
    }
    text.addEventListener('input', fit);
    fit();
    var bar = document.createElement('div');
    bar.className = 'demo-bar';
    var note = document.createElement('span');
    note.setAttribute('role', 'status');
    note.textContent = 'Runs in your browser';
    var button = document.createElement('button');
    button.type = 'button';
    button.className = 'btn primary';
    button.textContent = 'Run';
    bar.append(note, link, button);
    var out = document.createElement('pre');
    out.tabIndex = 0;
    out.setAttribute('aria-label', 'Result');
    box.append(text, bar, out);

    function show(r) {
      var receipt = r.receipt;
      out.classList.toggle('bad', !receipt || !receipt.ok);
      if (!receipt) { out.textContent = r.error; note.textContent = 'Did not run'; return; }
      var lines = receipt.stdout || '';
      if (receipt.error) lines += receipt.error.code + ' ' + receipt.error.message + (receipt.error.line ? '  (line ' + receipt.error.line + ')' : '');
      else if (!lines && receipt.result !== null) lines = JSON.stringify(receipt.result);
      out.textContent = lines.replace(/\s+$/, '');
      note.textContent = (receipt.ok ? 'Finished' : 'Stopped') + ' after ' + Number(receipt.fuel_used).toLocaleString('en') + ' fuel';
    }
    function go() {
      if (current || button.disabled) return;
      document.querySelectorAll('.demo .btn').forEach(function (b) { b.disabled = true; });
      note.textContent = ready ? 'Running' : 'Loading the engine (about 4 MB)';
      run(text.value).then(show, function (e) { show({ receipt: null, error: String(e.message || e) }); }).then(function () {
        document.querySelectorAll('.demo .btn').forEach(function (b) { b.disabled = false; });
      });
    }
    button.addEventListener('click', go);
    text.addEventListener('keydown', function (e) {
      if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); go(); }
    });
  }

  document.querySelectorAll('.demo').forEach(build);
  document.querySelectorAll('[data-copy]').forEach(function (b) {
    b.addEventListener('click', function () {
      navigator.clipboard.writeText(document.getElementById(b.dataset.copy).textContent).then(function () {
        b.textContent = 'Copied';
        setTimeout(function () { b.textContent = 'Copy'; }, 1500);
      });
    });
  });
})();
