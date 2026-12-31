"""Writes the command reference and the guides as plain Markdown, with an llms.txt that lists them.

  reference_pages.py <coppercraft-cli> <out>

Everything comes from that program (its version, `commands --json` and the guides its MCP server gives), so the pages
describe exactly that release. <out> is replaced if a run of this script made it.
"""
import json, re, shutil, subprocess, sys
from pathlib import Path

REPOSITORY = "https://github.com/Impedance-Works/CopperCraft"
ABOUT = ("CopperCraft is a free, open source schematic and PCB editor. A person can use its window; a script or an AI "
         "tool can run the same commands with `coppercraft-cli` or through its MCP server. It is an open alpha: "
         "check the fab files before you order a board.")
# A command's group is the first word of its id. A new one is listed under that word until it is named here.
GROUPS = {
    "sch": "Schematic", "pcb": "Board", "design": "Design checks and netlist", "export": "Fab and exchange files",
    "outjob": "Export sets", "template": "Export set templates", "reports": "Reports", "rules": "Design rules",
    "part": "Parts", "footprint": "Footprints", "library": "Libraries", "project": "Projects", "vcs": "Revisions",
    "edit": "Editing", "inspect": "Inspecting a design", "preferences": "Preferences",
}


def run(program, *arguments, send=None):
    done = subprocess.run([program, *arguments], input=send, capture_output=True, text=True, encoding="utf-8")
    if done.returncode:
        sys.exit(f"`{program} {' '.join(arguments)}` failed: {done.stderr.strip()}")
    return done.stdout


def guides(program, topics):
    """What `skill_reference` answers for each of `topics` (None asks for the list of them)."""
    lines = "".join(json.dumps({"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {
        "name": "skill_reference", "arguments": {"topic": t} if t else {}}}) + "\n" for i, t in enumerate(topics))
    answers = {a["id"]: a["result"] for a in map(json.loads, run(program, "mcp", send=lines).splitlines())}
    if len(answers) != len(topics) or any(a.get("isError") for a in answers.values()):
        sys.exit("The program did not give every guide")
    return [answers[i]["content"][0]["text"] for i in range(len(topics))]


def plain(text):
    """Text for a page: a `<name>` outside code would be read as a tag and vanish."""
    return "".join(part if part.startswith("`") else part.replace("<", "\\<") for part in re.split(r"(`[^`]*`)", text))


def command(c):
    out = [f"## {c['id']}", "", f"**{c['title']}**", "", plain(c["help"]), "",
           "Changes the design." if c["edits"] else "Does not change the design.", ""]
    params = c.get("params")
    if params and params.get("properties"):
        out += ["Parameters:", ""]
        for name, p in params["properties"].items():
            types = p.get("type", "any")
            if isinstance(types, list):
                types = "any value" if len(types) > 4 else " or ".join(types)
            need = "required" if name in params.get("required", []) else "optional"
            out.append(f"- `{name}` ({types}, {need}): {plain(p.get('description', ''))}".rstrip(": "))
        out.append("")
    elif params:
        out += ["Takes no parameters.", ""]
    return out + ["Example parameters:", "", "```json", json.dumps(c["example"], ensure_ascii=False), "```", ""]


def pages(version, commands, topics):
    """The files to write, as {path: text}. `topics` is [(name, text)] in the order the program lists them."""
    said = f"This page describes CopperCraft {version}."
    groups = {}
    for c in commands:
        groups.setdefault(c["id"].split(".")[0], []).append(c)
    files, guide_links, command_links = {}, [], []
    for name, text in topics:
        heading, _, body = text.partition("\n")
        files[f"guides/{name}.md"] = f"{heading}\n\n{said}\n\n{body.strip()}\n"
        guide_links.append(f"- [{heading.lstrip('# ')}](guides/{name}.md)")
    order = [g for g in GROUPS if g in groups] + sorted(set(groups) - set(GROUPS))
    for group in order:
        title, found = GROUPS.get(group, group), groups[group]
        out = [f"# {title}: the `{group}.` commands", "", said, ""]
        for c in found:
            out += command(c)
        files[f"commands/{group}.md"] = "\n".join(out)
        command_links.append(f"- [{title}](commands/{group}.md): " + ", ".join(f"`{c['id']}`" for c in found))
    files["llms.txt"] = "\n".join([
        "# CopperCraft", "", f"> {ABOUT}", "",
        f"These pages describe CopperCraft {version}: {len(commands)} commands and {len(topics)} guides. "
        f"The source and the downloads are at {REPOSITORY}.", "",
        "## Guides", "", "Start with the workflow guide: it builds a small board from a description to fab files.", "",
        *guide_links, "", "## Commands", "", *command_links, ""])
    return files


def write(files, out):
    if out.exists() and any(out.iterdir()):
        if not (out / "llms.txt").is_file():
            sys.exit(f"{out} holds other files; give an empty or new folder")
        shutil.rmtree(out)
    for path, text in files.items():
        (out / path).parent.mkdir(parents=True, exist_ok=True)
        (out / path).write_text(text, encoding="utf-8")


def main(program, out):
    version = run(program, "--version").split()[-1]
    commands = json.loads(run(program, "commands", "--json"))
    names = re.findall(r"^- ([\w-]+):", guides(program, [None])[0], re.M)
    if not commands or not names:
        sys.exit("The program listed no commands or no guides")
    files = pages(version, commands, list(zip(names, guides(program, names))))
    write(files, Path(out))
    print(f"CopperCraft {version}: {len(commands)} commands and {len(names)} guides in {out}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(*sys.argv[1:])
