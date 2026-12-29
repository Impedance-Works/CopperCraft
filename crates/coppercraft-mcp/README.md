# coppercraft-mcp

CopperCraft's MCP server: every engine command as a tool, `find_commands` / `call_command` / `run_script`,
headless `screenshot` (PNG of a sheet or board) and `skill_reference` (the guides in `skills/`).

`coppercraft-cli mcp setup` adds it to the AI tools on this computer: it shows each change and asks first.
By hand in Claude Code, for one project (one line, from the project folder):

    claude mcp add coppercraft -s project -- <path>/coppercraft-cli mcp --project design.ccprj

`--core` lists only the five core tools; every command still runs through `call_command`. Use it unless the client
loads tools on demand, as Claude Code does: the full list is over 400 tools.
