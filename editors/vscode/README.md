# FASM++ for VS Code

Colours, faults as you type, definitions, hover, completion and formatting for `.fasmpp` and `.fasm` files.
The extension starts `fasm-toolkit lsp`, so install [fasm-toolkit](https://github.com/KelvinChung2000/fasm-toolkit) first.

To build and install the extension with [Bun](https://bun.sh):

```sh
bun install
bun run package
code --install-extension fasm-toolkit-0.1.0.vsix
```

| Setting | Value |
|---|---|
| `fasm-toolkit.command` | Command that starts fasm-toolkit. The default is `fasm-toolkit`. |
| `fasm-toolkit.chipdb` | Chip database. A relative path is from the workspace folder. Without it, designs are not checked against a device. |
