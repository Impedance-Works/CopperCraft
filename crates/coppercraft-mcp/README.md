# coppercraft-mcp

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-impedance-works-coppercraft-a3a54bff/badge.svg)](https://www.tensorblock.co/mcp/servers/github-impedance-works-coppercraft-a3a54bff)

CopperCraft's MCP server. It lists five tools: `find_commands`, `call_command`, `run_script`, headless
`screenshot` (PNG of a sheet or board) and `skill_reference` (the guides in `skills/`: a short one to start with, the rest by task, served whole, by section or by search). Every engine command
runs through them.

`coppercraft-cli mcp setup` adds it to the AI tools on this computer: it shows each change and asks first.
By hand in Claude Code, for one project (one line, from the project folder):

    claude mcp add coppercraft -s project -- <path>/coppercraft-cli mcp --project design.ccprj

`--all` also lists every command as its own tool (`pcb.route` is `pcb_route`): over 400 of them, so only for a
client that loads tools on demand. `--core`, which used to ask for the short list, is still accepted.
