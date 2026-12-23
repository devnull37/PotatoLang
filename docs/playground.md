# Playground

The [playground](playground.html) runs PotatoLang in your browser, as WebAssembly. No code leaves the page.
It has two modes:

- **Python sandbox**: Python 3 with no files, network, environment or processes, and with limits on work, memory
  and output. Every run shows its result and its receipt. The browser build has no machine code, so it is slower than
  the installed program.
- **Classic PotatoLang**: the original `.ptl` language with `say`, `draw potato` and Spud.

For the same things on your machine, [install `potato`](install.md) and run `potato sandbox --dialect py FILE.py`.
