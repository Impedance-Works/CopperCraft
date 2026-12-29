"""Makes the bundles that an AI app installs by opening them (.mcpb), and the entry for the MCP registry.

  mcp_bundle.py <dist> <version>

<dist> holds the packages of a release. Each bundle carries the program of one of them, byte for byte, under the
name that makes it the command line. server.json names the bundles by address and SHA-256, so it goes to the
registry only once the release is public. Needs dpkg-deb and 7z.
"""
import hashlib, json, subprocess, sys, tempfile, zipfile
from pathlib import Path

REPOSITORY = "https://github.com/Impedance-Works/CopperCraft"
NAME = "io.github.Impedance-Works/coppercraft"
# The registry takes at most 100 characters.
SHORT = "Design PCBs: schematic, board, rule checks and fab files. Runs on your computer, no account."
LONG = (
    "CopperCraft is a free, open source PCB editor. This server gives an AI agent its commands: draw a schematic, "
    "lay out and route a board, run the rule checks, look at pictures of any sheet or board, and make the fab files. "
    "It opens KiCad and Altium projects. It is an open alpha: check the fab files before you order a board."
)
# The end of the package's name, the program in it (the installer renames it once it is there), the folder with its licences, and the system as a bundle names it.
SYSTEMS = {
    "linux-x64": ("linux-amd64.deb", "usr/bin/coppercraft", "usr/share/doc/coppercraft", "linux"),
    "macos": ("macos-universal.zip", "Coppercraft.app/Contents/MacOS/coppercraft", "Coppercraft.app/Contents/Resources", "darwin"),
    "windows-x64": ("windows-x64-Setup.exe", "coppercraft.new", ".", "win32"),
}
LICENCES = {"license.txt", "copyright", "copyright.txt", "third-party.txt"}


def unpack(package, folder):
    if package.suffix == ".zip":
        with zipfile.ZipFile(package) as z:
            z.extractall(folder)
        return
    command = ["dpkg-deb", "-x", package, folder] if package.suffix == ".deb" else ["7z", "x", "-y", f"-o{folder}", package]
    subprocess.run(command, check=True, stdout=subprocess.DEVNULL)


def manifest(version, system, file):
    return {
        "manifest_version": "0.3",
        "name": "coppercraft",
        "display_name": "CopperCraft",
        "version": version,
        "description": SHORT,
        "long_description": LONG,
        "author": {"name": "Impedance Works", "url": "https://coppercraft.app"},
        "repository": {"type": "git", "url": REPOSITORY},
        "homepage": "https://coppercraft.app",
        "support": f"{REPOSITORY}/issues",
        "icon": "icon.png",
        "license": "GPL-3.0-or-later",
        "keywords": ["pcb", "electronics", "eda", "kicad", "altium", "gerber"],
        "server": {
            "type": "binary",
            "entry_point": f"server/{file}",
            "mcp_config": {"command": f"${{__dirname}}/server/{file}", "args": ["mcp", "--core"], "env": {}},
        },
        "tools_generated": True,
        "compatibility": {"platforms": [system]},
    }


def bundle(path, version, system, binary, icon, licences):
    file = "coppercraft-cli" + (".exe" if system == "win32" else "")
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:

        def add(name, data, mode=0o644):
            entry = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            entry.compress_type, entry.external_attr = zipfile.ZIP_DEFLATED, (0o100000 | mode) << 16
            z.writestr(entry, data)

        add("manifest.json", json.dumps(manifest(version, system, file), indent=2) + "\n")
        add("icon.png", icon.read_bytes())
        for licence in licences:
            add(licence.name, licence.read_bytes())
        add(f"server/{file}", binary.read_bytes(), 0o755)


def entry(version, bundles):
    """server.json, for the bundles as they are in the release."""
    packages = [
        {
            "registryType": "mcpb",
            "identifier": f"{REPOSITORY}/releases/download/v{version}/{b.name}",
            "version": version,
            "fileSha256": hashlib.sha256(b.read_bytes()).hexdigest(),
            "transport": {"type": "stdio"},
        }
        for b in bundles
    ]
    return {
        "$schema": "https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json",
        "name": NAME,
        "title": "CopperCraft",
        "description": SHORT,
        "repository": {"url": REPOSITORY, "source": "github"},
        "websiteUrl": "https://coppercraft.app",
        "version": version,
        "packages": packages,
    }


def make(dist, version, root):
    bundles = []
    icon = root / "apps/coppercraft/assets/brand/png/logo-256.png"
    with tempfile.TemporaryDirectory() as folder:
        work = Path(folder)
        for system, (end, binary, notices, platform) in SYSTEMS.items():
            unpack(dist / f"CopperCraft-{version}-{end}", work / system)
            licences = sorted(f for f in (work / system / notices).iterdir() if f.name.lower() in LICENCES)
            if len(licences) != len(LICENCES) - 1:
                sys.exit(f"The {system} package does not hold its three licence files: {[f.name for f in licences]}")
            bundles.append(dist / f"CopperCraft-{version}-mcp-{system}.mcpb")
            bundle(bundles[-1], version, platform, work / system / binary, icon, licences)
    (dist / "server.json").write_text(json.dumps(entry(version, bundles), indent=2) + "\n")


if __name__ == "__main__":
    make(Path(sys.argv[1]), sys.argv[2], Path(__file__).resolve().parents[2])
