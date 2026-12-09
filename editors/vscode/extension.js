// PotatoLang VS Code client: starts `potato lsp` (stdio) and lets vscode-languageclient do the rest.
// Install dependencies once with `npm install` before packaging; nothing here needs a build step.
const vscode = require("vscode");
const { LanguageClient, TransportKind } = require("vscode-languageclient/node");

let client;

function activate(context) {
  const config = vscode.workspace.getConfiguration("potatolang");
  const command = config.get("server.path") || "potato";
  const serverOptions = {
    run: { command, args: ["lsp"], transport: TransportKind.stdio },
    debug: { command, args: ["lsp"], transport: TransportKind.stdio },
  };
  const clientOptions = {
    documentSelector: [{ scheme: "file", language: "potatolang" }, { scheme: "untitled", language: "potatolang" }],
    outputChannelName: "PotatoLang",
  };
  client = new LanguageClient("potatolang", "PotatoLang", serverOptions, clientOptions);
  client.start().catch((err) => {
    vscode.window.showErrorMessage(
      `PotatoLang: could not start "${command} lsp" (${err.message}). Install potato or set potatolang.server.path.`
    );
  });
  context.subscriptions.push({ dispose: () => client && client.stop() });
}

function deactivate() {
  return client ? client.stop() : undefined;
}

module.exports = { activate, deactivate };
