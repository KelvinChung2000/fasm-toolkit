import { type ExtensionContext, type LogOutputChannel, window, workspace } from "vscode";
import { CloseAction, ErrorAction, LanguageClient } from "vscode-languageclient/node";

const SETTINGS = "fasm-toolkit";
const NAME = "FASM++";

class LoggingClient extends LanguageClient {
  override error(message: string, data?: unknown): void {
    super.error(message, data, false);
  }
}

let client: LanguageClient | undefined;

async function showFault(output: LogOutputChannel, message: string): Promise<void> {
  if (await window.showErrorMessage(message, "Show Output")) {
    output.show();
  }
}

async function startClient(output: LogOutputChannel): Promise<void> {
  const settings = workspace.getConfiguration(SETTINGS);
  const command = settings.get("command", "");
  const chipdb = settings.get("chipdb", "");
  const next = new LoggingClient(
    SETTINGS,
    NAME,
    { command, args: chipdb ? ["lsp", "--chipdb", chipdb] : ["lsp"] },
    {
      documentSelector: [{ language: "fasmpp" }],
      outputChannel: output,
      initializationFailedHandler: () => false,
      errorHandler: {
        error: () => ({ action: ErrorAction.Continue }),
        closed: () => {
          if (client === next) {
            void showFault(output, "The FASM++ language server stopped. Read the output, then reload the window.");
          }
          return { action: CloseAction.DoNotRestart };
        },
      },
    },
  );
  try {
    await next.start();
    client = next;
  } catch {
    void showFault(
      output,
      `The FASM++ language server \`${command}\` does not start. Read the output, then correct \`${SETTINGS}.command\` or \`${SETTINGS}.chipdb\`.`,
    );
  }
}

async function stopClient(): Promise<void> {
  const running = client;
  client = undefined;
  await running?.dispose();
}

export function activate(context: ExtensionContext): void {
  const output = window.createOutputChannel(NAME, { log: true });
  let started = startClient(output);
  context.subscriptions.push(
    output,
    workspace.onDidChangeConfiguration((change) => {
      if (change.affectsConfiguration(SETTINGS)) {
        started = started.then(stopClient).then(() => startClient(output));
      }
    }),
  );
}

export const deactivate = stopClient;
