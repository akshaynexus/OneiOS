# Phone controls over MCP

[CLI reference](../README.md)

Use a trusted client and an authorized device. Connecting a client does not grant permission to change the installation.

## mcp: the phone's screen as a Model Context Protocol server

`oneios-tool mcp` serves phone controls over stdio. Actions use the phone commands and typing uses the same
native keyboard link as `phone inject text`. Typing runs in a copy of the server executable with the same
120 s deadline as other commands. A private pipe carries the text. The `ONEIOS_TOOL` override applies
only to the other phone commands. After a timeout, check the focused field before retrying.

| Tool | Runs | Notes |
|---|---|---|
| `screenshot` | `phone screenshot --out FILE` | captures the native iKernel SDR compositor and returns a PNG plus its local path |
| `tap(x, y)` | `phone inject tap X Y` | percent of the screen, 0 to 100 |
| `type(text)` | native keyboard link | one line of printable US ASCII (1 to 128 characters) into the focused field; never sends Return |
| `power_button` | `phone inject power` | the guest's power key, once |
| `swipe(x1, y1, x2, y2, steps?, ms?)` | `phone inject swipe ...` | defaults 12 steps over 200 ms |
| `seq(steps[])` | each step in order | steps are the tools above (`tap`, `type`, `power_button`, `swipe`, `screenshot`); the sequence stops at the first failing step |
| `set_serial(serial)` | - | pins the adb serial (`--serial`) for every later call; `null` returns to the default selection |

Every action tool takes `screenshot: true` to capture the screen right after the action and return the image
with the result. Each phone command has a 120 s deadline, including output collection. On timeout the
server stops the command's process group. Each output stream has a 1 MiB limit. The PNG travels separately.
Tests are synthetic (a stand-in `oneios-tool` script): `cargo test -p oneios-mcp`.

Configure an MCP client to run `oneios-tool` with the argument `mcp`. Use the absolute executable path when
the client does not inherit your shell's PATH.
