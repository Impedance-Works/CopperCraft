# Connect: set up the MCP server, or drive the open window

`coppercraft-cli mcp setup` adds this server to the AI tools on this computer (Claude Code, Claude Desktop, Codex, Cursor, VS Code, Gemini CLI, opencode).
It shows each change and asks first; `--yes` does not ask (for scripts), `--print` only shows the settings to copy, `--remove` takes them out again, `--tool <name>` picks one.

By hand, for one project in Claude Code: `claude mcp add coppercraft -s project -- <path>/coppercraft-cli mcp --project design.ccprj`
(it lists five tools: find_commands, call_command, run_script, screenshot, skill_reference, and every command runs through `call_command`; add `--all` to list each command as its own tool too).

To work in the user's open CopperCraft window instead, use `coppercraft-cli mcp --attach` (no `--project`):
every command runs in the app, so the user watches it land and can undo it there, and `screenshot` shows the
window's design. The app listens on 127.0.0.1 (port 27879, or the next free one) with a token file in its data
folder; `--port <port>` picks another. Without `--attach` the server works headless on its own copy.
In the window, `project.new`, `project.open`, `project.import_altium`, `project.import_kicad`, `project.recover`, `vcs.open` and `vcs.discard` are refused while the
project or an open part has unsaved changes: save them (`project.save`, `part.save`), or, when the user says they can go, add
`"discard_unsaved": true`.

In the app's own Agents panel (View > Panels > Agents) this connection is already made. There the window decides what runs:
reading and checks run at once, design changes follow the user's setting (ask before each by default), and saving, exporting,
importing or anything else that touches files always asks. A refusal is the user's answer: say what you wanted to do instead of
trying another command. Each request names the `editor` in front, and the guide of that name comes with it when the user has changed
editor. All changes for one request undo as one step; `edit.undo` alone takes back your own last change.
