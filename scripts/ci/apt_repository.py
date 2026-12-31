"""Offers the Linux package of a release to installed copies, as the files Packages and InRelease.

  apt_repository.py <dist> <tag> <channel>

Installed copies name an apt repository per channel at the download address, and the address serves these two
files of the release there. Packages names the one package in <dist>; InRelease signs that list with the secret
DOWNLOADS_APT_SIGNING_KEY, whose public key packaging/linux/apt-source.sh puts in the package. A copy names the
channel as the Suite, and older packages name it as the Codename, so neither may change.

Without the secret it warns and writes neither file, and Linux copies are not offered this build.
"""
import hashlib, os, subprocess, sys, tempfile
from email.utils import formatdate
from pathlib import Path

SECRET = "DOWNLOADS_APT_SIGNING_KEY"
PUBLIC_KEY = Path(__file__).parents[2] / "packaging/linux/coppercraft-archive-keyring.asc"


def index(deb, tag):
    control = subprocess.run(["dpkg-deb", "-f", str(deb)], check=True, capture_output=True, text=True).stdout.strip()
    data = deb.read_bytes()
    # apt adds Filename to the address in its source. /github/ tells that address where the file is.
    return (f"{control}\nFilename: releases/download/{tag}/github/{deb.name}\nSize: {len(data)}\n"
            f"SHA256: {hashlib.sha256(data).hexdigest()}\n").encode()


def signed(packages, channel, key, public_key):
    """InRelease for this list, which installed copies will accept."""
    release = (f"Origin: CopperCraft\nLabel: CopperCraft\nSuite: {channel}\nCodename: raw/branch/main/apt/{channel}/\n"
               f"Date: {formatdate(usegmt=True)}\nArchitectures: amd64\n"
               f"SHA256:\n {hashlib.sha256(packages).hexdigest()} {len(packages)} Packages\n")
    with tempfile.TemporaryDirectory() as home:
        env = {name: value for name, value in os.environ.items() if name != SECRET} | {"GNUPGHOME": home}

        def run(*command, data):
            done = subprocess.run(command, input=data, capture_output=True, env=env)
            if done.returncode:
                sys.exit(f"::error::{command[0]} failed: {done.stderr.decode(errors='replace')}")
            return done.stdout

        try:
            run("gpg", "--batch", "--import", data=key.encode())
            text = run("gpg", "--batch", "--digest-algo", "SHA512", "--clearsign", data=release.encode())
            ring = Path(home, "public.gpg")
            ring.write_bytes(run("gpg", "--batch", "--dearmor", data=public_key.read_bytes()))
            # A key that is not the one in the package would stop updates for everybody.
            run("gpgv", "--keyring", str(ring), "-", data=text)
        finally:
            subprocess.run(["gpgconf", "--kill", "all"], env=env, capture_output=True)
    return text


def main(dist, tag, channel, public_key=PUBLIC_KEY):
    if channel not in ("main", "staging"):
        sys.exit(f"::error::There is no {channel!r} channel")
    key = os.environ.get(SECRET)
    if not key:
        return print(f"::warning::There is no secret {SECRET}, so Linux copies are not offered this build. "
                     "The other packages and feed.xml are not affected.")
    debs = list(dist.glob("*-linux-amd64.deb"))
    if len(debs) != 1:
        sys.exit(f"::error::{dist} must hold one Linux package")
    packages = index(debs[0], tag)
    release = signed(packages, channel, key, public_key)
    (dist / "Packages").write_bytes(packages)
    (dist / "InRelease").write_bytes(release)
    print(f"Signed the apt list of the {channel} channel for {debs[0].name}.")


if __name__ == "__main__":
    main(Path(sys.argv[1]), *sys.argv[2:]) if len(sys.argv) == 4 else sys.exit(__doc__)
