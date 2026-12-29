# Security

Please do not report a security problem in a public issue. Use **Security > Report a vulnerability** in this repository, which only we can see.

## What counts

A security problem lets someone else do harm on your computer or see what is yours. In CopperCraft, for example:

- Opening or importing a design, library or 3D model runs a program, or changes or deletes files outside its own folder.
- The updater installs something we did not sign, or puts an older version in place of a newer one.
- A web page, or another person's account on the same computer, controls the open CopperCraft window.
- An AI agent in the Agents panel gets past the setting you chose there, such as **Read and check only**.
- The CLI or the MCP server reads or writes a file that the command did not name and the design does not use.
- A design, password or access token leaves your computer, or shows up in a message, without you asking for it.

## What is a normal bug

Use a [public issue](../../issues/new/choose) for these:

- A broken file makes CopperCraft crash, hang or refuse to open it, and nothing more happens.
- A check misses a mistake, or an exported file is wrong. This can cost you a board, so do tell us.
- The CLI or the MCP server uses a file you named in another folder. Both have the same access to files as the account that starts them. A project may also use sheets and models from other folders.

Not sure? Report it privately, and we will sort it out from there.

## What to send

- The version (it is in the About window, or run `coppercraft-cli --version`) and your operating system.
- The steps, what happened, and what someone could do with it.
- A small file that shows it, made for the report. Leave out private designs, passwords and tokens.

## Which versions get fixes

Fixes go into the next version, a release or a beta. Older versions do not get their own fixes, so please check that the problem is still there in the [newest release](../../releases/latest).
