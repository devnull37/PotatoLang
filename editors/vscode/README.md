# PotatoLang for VS Code

Freshly dug language support for [PotatoLang](https://github.com/devnull37/PotatoLang) 2.0
"Yukon", the small, strict language built for AI agents (and friendly to humans), where
`say "hi"` is a program and `draw potato` is a very important statement.

## Features

- **Syntax highlighting** for `.ptl` files: `let`/`var`, `fn` ... `end`, `ret`, `if`/`elif`/`else`,
  `while`, `for x in xs`, `for i in 0..10` (with the `..` operator), `repeat`, `break`,
  `continue`, `test` and `assert`, `say`/`write`, the statement calls `sleep()`, `exit()`,
  `clear()` and `remove()`, word operators (`and`, `or`, `not`, `in`), `#` comments, and
  `"double quoted"` text with escapes (`\n \t \r \0 \" \\ \{ \}`) and `{interpolation}`.
- **Built-in functions** from the Pantry are highlighted, including `ask()`, `ask_num()` and
  the spud shelf: `potato()`, `potato_fact()`, `spud()`, `mash()` and `peel()`.
- **Function definitions** highlight the name and parameters (`fn greet(who, greeting)`).
- **Smart indentation**: blocks indent after `if`, `elif`, `else`, `while`, `for`, `repeat`,
  `fn` and `test`, and dedent on `elif`, `else` and `end`. Tabs are 4 spaces, like
  `potato fmt` writes them.
- **Snippets** for the usual crop: `if`, `ife`, `ifel`, `while`, `forever`, `repeat`, `for`,
  `forin`, `fn`, `test`, `let`, `var`, `ask`, `asknum`, `sleep`, `hello`.
- `Ctrl+/` toggles `#` comments. Brackets and quotes close themselves.

## Language server

The extension starts `potato lsp` (put `potato` on your PATH or set `potatolang.server.path`) for:
diagnostics with the real `E`/`W` codes, quick fixes and "Apply all machine fixes", hover
(inferred type, one-line builtin doc), go to definition, outline, format document, and completion
for locals, builtins, module members and methods. Run `npm install` once in this folder to fetch
`vscode-languageclient`; the TextMate grammar and snippets work without it.

## Install

Either:

```sh
# symlink (or copy) this folder into your extensions directory
ln -s "$(pwd)" ~/.vscode/extensions/devnull37.potatolang-2.0.0
```

or package it with [`vsce`](https://github.com/microsoft/vscode-vsce):

```sh
npx @vscode/vsce package
code --install-extension potatolang-2.0.0.vsix
```

Restart VS Code and open any `.ptl` file. `sample.ptl` in this folder shows off every construct.

## A tiny taste

```
fn greet(who)
    say "Hello, {who}!"
end

for name in ["Russet", "Yukon Gold", "Maris Piper"]
    greet(name)
end

draw potato
```

Got a 1.0 program? `potato migrate old.ptl -o new.ptl` brings it to 2.0. The full language
reference lives in [LANGUAGE.md](https://github.com/devnull37/PotatoLang/blob/main/LANGUAGE.md)
(the one-page version is [SPEC.md](https://github.com/devnull37/PotatoLang/blob/main/SPEC.md)).
Happy harvesting.
