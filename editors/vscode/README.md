# FASM++ for VS Code

Colours, faults as you type, definitions, hover, completion and formatting for `.fasmpp` and `.fasm` files.
The extension starts `fasm-toolkit lsp`, so install [fasm-toolkit](https://github.com/KelvinChung2000/fasm-toolkit) first.

```fasmpp
design blink for "eFPGA"

macro stage(at: Bel<FABULOUS_LC>) {
  ff = at {
    FF = ON
  }
  q = ff.O
}

for i in 0..4 {
  s[i] = stage(X1Y13.A + (0, -i))
}
pad = X0Y14.A {}
s[3].q ~> pad.I
```

- The syntax has colours without the server. With it, each name gets the colour of what it is, such as a
  parameter, a net or a Bel.
- The faults come from the program after its evaluation. A fault in a macro also shows the call that has it.
- Hover on a name shows its type and its value. In a macro, it shows the values of the first calls.
- Hover on a Bel shows its pins and its settings. Hover on a setting shows its options.
- Completion after `.` and `/` has the parts of the value before it. In `{ }` it has the settings of the Bel.
- `~>` has another colour than `->`, because the path is still open there. `fasm-toolkit route` fills it.

To build and install the extension with [Bun](https://bun.sh):

```sh
bun install
bun run package
code --install-extension fasm-toolkit-0.1.0.vsix
```

| Setting | Value |
|---|---|
| `fasm-toolkit.command` | Command that starts fasm-toolkit. The default is `fasm-toolkit`. |
| `fasm-toolkit.chipdb` | Chip database. A relative path is from the workspace folder. Without it, there is no evaluation, hover or completion. |

A colour theme can use the modifiers `cell`, `net`, `instance`, `wire`, `pin`, `link` and `gap`, for example in
`editor.semanticTokenColorCustomizations` with the rule `keyword.gap:fasmpp`.
