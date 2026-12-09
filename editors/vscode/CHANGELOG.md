# Changelog

## 2.0.0 "Yukon"

- Updated for PotatoLang 2.0: the grammar knows `let`, `var`, `fn`, `ret`, `elif`, `end`,
  `for ... in`, the `..` operator, `repeat`, `break`, `continue`, `test`, `assert`, `ask()`,
  `ask_num()` and the statement calls `sleep()`, `exit()`, `clear()` and `remove()`.
- Only `#` comments and double-quoted text with `{interpolation}` and the escapes
  `\n \t \r \0 \" \\ \{ \}`. The 1.0 words, `//`/`btw` comments and `'raw'` text are gone.
- Indentation follows the 2.0 blocks (`if`, `elif`, `else`, `while`, `for`, `repeat`, `fn`,
  `test` ... `end`), with 4-space tabs like `potato fmt`.
- New snippets for 2.0 forms, including `test`, `let` and `var`. `sample.ptl` is a 2.0 program.

## 1.0.0 "Russet"

- First harvest.
- TextMate grammar for PotatoLang 1.0: statements, word operators, comments (`#`, `//`, `btw`),
  strings with escapes and `{interpolation}`, raw strings, numbers, truths, `nothing`,
  function definitions and calls, and all Pantry built-ins including the spud shelf.
- Language configuration: `#` line comments, bracket and quote auto-closing, indentation rules.
- Snippets for common blocks and statements.
- Potato file icon.
