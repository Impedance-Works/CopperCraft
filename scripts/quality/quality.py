#!/usr/bin/env python3
"""Code health checks: measures the Rust source without building it and says what got worse.

  quality.py compare --base REF --head REF [--clippy clippy.json] [--md out.md]
  quality.py trend --head REF [--md out.md] [--alert-file FILE]   now, a day ago and a week ago
  cargo clippy ... --message-format=json | quality.py clippy > clippy.json
  quality.py post --md out.md (--pr N | --issue TITLE) [--alert-file FILE]

`compare` exits 1 only for the things limits.json forbids; the rest are warnings.
Tests are never counted. Needs Python 3.9 and git, nothing else.
"""
import argparse, collections, io, json, os, re, subprocess, sys, tarfile, urllib.parse, urllib.request
from pathlib import Path

LIMITS = json.loads(Path(__file__).with_name("limits.json").read_text())
MARK = "<!-- code-health -->"
TOKEN = re.compile(
    r"""(?P<skip>//[^\n]*|/\*.*?\*/|\s+)|(?P<str>b?r(?P<h>\#*)".*?"(?P=h)|b?"(?:\\.|[^"\\])*"|b?'(?:\\[^\n]{1,10}?|[^'\\\n])')"""
    r"""|(?P<life>'\w+)|(?P<num>\d[\w]*(?:\.\d\w*)?)|(?P<word>[A-Za-z_]\w*)|(?P<op>.)""", re.S)
SHARED = re.compile(r"^(Mutex|RwLock|RefCell|Cell|Atomic\w+)$")


def lex(text):
    """(kind, text, line) for each token, without comments."""
    out, line = [], 1
    for m in TOKEN.finditer(text):
        if m.lastgroup != "skip" and m.group("skip") is None:
            kind = "str" if m.group("str") else m.lastgroup
            out.append((kind, m.group(), line))
        line += m.group().count("\n")
    return out


def close(t, i):
    """Index just past the bracket that closes the one at t[i]."""
    depth = 0
    while i < len(t):
        if t[i][0] == "op":
            depth += (t[i][1] in "([{") - (t[i][1] in ")]}")
        i += 1
        if depth == 0:
            return i
    return i


def is_op(t, i, s):
    return i < len(t) and t[i][0] == "op" and t[i][1] == s


def drop_tests(t):
    """The tokens outside `#[cfg(test)]` and `#[test]` items, and the test-only file modules named."""
    out, mods, i = [], [], 0
    while i < len(t):
        if is_op(t, i, "#") and is_op(t, i + 1, "["):
            end = close(t, i + 1)
            attr = "".join(x[1] for x in t[i + 2:end - 1])
            if attr in ("cfg(test)", "test") or attr.startswith("cfg(all(test"):
                i = end
                while is_op(t, i, "#") and is_op(t, i + 1, "["):
                    i = close(t, i + 1)
                start = i
                while i < len(t) and not is_op(t, i, ";") and not is_op(t, i, "{"):
                    i = close(t, i) if t[i][0] == "op" and t[i][1] in "([" else i + 1
                words = [x[1] for x in t[start:i]]
                if is_op(t, i, ";") and "mod" in words:
                    mods.append(words[words.index("mod") + 1])
                i = close(t, i) if is_op(t, i, "{") else i + 1
                continue
        out.append(t[i])
        i += 1
    return out, mods


def functions(t):
    """(name, first line, length in lines) of each function."""
    seen = collections.Counter()
    for i in range(len(t) - 1):
        if t[i][1] != "fn" or t[i][0] != "word" or t[i + 1][0] != "word":
            continue
        j = i + 2
        while j < len(t) and not is_op(t, j, ";") and not is_op(t, j, "{"):
            j = close(t, j) if t[j][0] == "op" and t[j][1] in "([" else j + 1
        if is_op(t, j, "{"):
            name, n = t[i + 1][1], t[close(t, j) - 1][2] - t[i][2] + 1
            seen[name] += 1
            yield (name if seen[name] == 1 else f"{name}#{seen[name]}"), t[i][2], n


def read_tree(ref):
    """{path: text} of the Rust and Cargo.toml files at a git ref."""
    raw = subprocess.run(["git", "archive", ref, "crates", "apps"], capture_output=True, check=True).stdout
    with tarfile.open(fileobj=io.BytesIO(raw)) as tar:
        return {m.name: tar.extractfile(m).read().decode("utf-8", "replace") for m in tar if m.isfile() and m.name.endswith((".rs", "Cargo.toml"))}


def crate_of(path):
    return path.split("/")[1]


def measure(tree):
    files, tests = {}, set()
    for path, text in tree.items():
        if not path.endswith(".rs") or "/src/" not in path:
            continue
        files[path], mods = drop_tests(lex(text))
        base = Path(path)
        here = base.parent if base.name in ("lib.rs", "main.rs", "mod.rs") else base.with_suffix("")
        tests.update(str(here / m) for m in mods)
    files = {p: t for p, t in files.items() if not any(p == m + ".rs" or p.startswith(m + "/") for m in tests)}
    out = dict(lines={}, funcs={}, shared={}, threads={}, allows={}, macros={}, locks={}, deps=set())
    for path, t in files.items():
        out["lines"][path] = len({x[2] for x in t})
        for name, line, n in functions(t):
            out["funcs"][f"{path} {name}"] = (n, line)
        for i, (kind, s, line) in enumerate(t):
            if kind != "word":
                continue
            nxt = lambda k: t[i + k][1] if i + k < len(t) else ""
            if s == "static" and nxt(2) == ":" and nxt(1) not in ("mut",):
                j = i + 3
                while j < len(t) and t[j][1] not in ("=", ";"):
                    if t[j][0] == "word" and SHARED.match(t[j][1]):
                        out["shared"][f"{path} {nxt(1)}"] = line
                        break
                    j += 1
            elif s == "thread" and nxt(1) + nxt(2) == "::" and nxt(3) in ("spawn", "Builder"):
                out["threads"][f"{path} #{sum(k.startswith(path + ' ') for k in out['threads']) + 1}"] = line
            elif s == "allow" and i > 1 and t[i - 1][1] == "[" and nxt(1) == "(":
                out["allows"][f"{path} #{sum(k.startswith(path + ' ') for k in out['allows']) + 1}"] = line
            elif s in ("todo", "unimplemented", "dbg") and nxt(1) == "!":
                out["macros"][f"{path} {s}! #{sum(k.startswith(path + ' ') for k in out['macros']) + 1}"] = line
            elif s in ("lock", "read", "write") and t[i - 1][1] == "." and nxt(1) + nxt(2) + nxt(3) == "()." and nxt(4) in ("unwrap", "expect"):
                out["locks"][f"{path} #{sum(k.startswith(path + ' ') for k in out['locks']) + 1}"] = line
    for path, text in tree.items():
        if path.endswith("Cargo.toml"):
            section = ""
            for l in text.splitlines():
                if l.startswith("["):
                    section = l.strip("[] ")
                m = re.match(r"(coppercraft[\w-]*)\s*[.=]", l)
                if m and section.endswith("dependencies") and "dev-" not in section:
                    out["deps"].add(f"{crate_of(path)} -> {m[1]}")
    out["runs"], out["repeated"] = repeats(files)
    return out


def repeats(files):
    """Runs of tokens that also appear elsewhere. Literals count as equal, names do not."""
    n, where, norm = LIMITS["repeat_tokens"], collections.defaultdict(list), {}
    for path, t in files.items():
        words = [k if k in ("str", "num") else s for k, s, _ in t]
        norm[path] = t
        for i in range(len(words) - n + 1):
            where[tuple(words[i:i + n])].append((path, i))
    lines, runs = collections.defaultdict(set), collections.Counter()
    first = {}
    for key, at in where.items():
        # A long table of like rows matches itself one row on: that is not a copy.
        at = [x for k, x in enumerate(at) if k == 0 or at[k - 1][0] != x[0] or x[1] - at[k - 1][1] >= n]
        if len(at) < 2:
            continue
        for path, i in at[1:]:
            lines[path].update(x[2] for x in norm[path][i:i + n])
        runs[key] = len(at)
        first[key] = [(p, norm[p][i][2], norm[p][i + n - 1][2]) for p, i in at]
    return {k: (runs[k], first[k]) for k in runs}, sum(map(len, lines.values()))


def new_repeats(base, head):
    """[(place, other place)] copied since base, longest first."""
    spans = []
    for key, (count, at) in head["runs"].items():
        if count > base["runs"].get(key, (1,))[0]:
            for a, b in zip(at[1:], at):
                spans.append((a[0], b[0], a[1], a[2], b[1]))
    spans.sort()
    out = []
    for f, g, lo, hi, glo in spans:
        if out and out[-1][0] == f and out[-1][1] == g and lo <= out[-1][3] + 1:
            out[-1][3] = max(out[-1][3], hi)
        else:
            out.append([f, g, lo, hi, glo])
    out = [r for r in out if r[3] - r[2] + 1 >= LIMITS["repeat_report_lines"]]
    return sorted(out, key=lambda r: r[2] - r[3])


def totals(m):
    big = LIMITS["file_lines"], LIMITS["function_lines"]
    return collections.OrderedDict([
        ("Code lines", sum(m["lines"].values())),
        ("Repeated lines", m["repeated"]),
        (f"Files over {big[0]} lines", sum(n > big[0] for n in m["lines"].values())),
        (f"Functions over {big[1]} lines", sum(n > big[1] for n, _ in m["funcs"].values())),
        ("Shared mutable globals", len(m["shared"])),
        ("Hand-made threads", len(m["threads"])),
        ("Silenced lints", len(m["allows"])),
    ])


def table(cols):
    names = list(cols[0][1])
    out = ["| | " + " | ".join(c for c, _ in cols) + " |", "|---|" + "---:|" * len(cols)]
    for n in names:
        out.append(f"| {n} | " + " | ".join(f"{v[n]:,}" for _, v in cols) + " |")
    return "\n".join(out)


def compare(base, head, clippy=None):
    """(problems that fail the check, warnings)."""
    bad, warn = [], []
    for edge in sorted(head["deps"] - set(LIMITS["crate_dependencies"])):
        bad.append(f"New crate dependency `{edge}`. If it is meant, add it to `scripts/quality/limits.json` in this change and say why.")
    for k, line in head["macros"].items():
        p, what = k.split(" ")[:2]
        bad.append(f"`{what}` left in `{p}:{line}`")
    for k, line in head["locks"].items():
        bad.append(f"`{k.split(' ')[0]}:{line}` crashes if another thread crashed while holding the lock: use `.unwrap_or_else(std::sync::PoisonError::into_inner)`")
    if clippy is not None:
        for lint, n in sorted(clippy["counts"].items()):
            limit = LIMITS["clippy"].get(lint, 0)
            if n > limit:
                where = ", ".join(f"`{w}`" for w in clippy["places"][lint][:5]) if limit == 0 else "run `scripts/quality/clippy.sh` to see them"
                bad.append(f"`{lint}`: {n}, limit {limit} ({where})")
        for lint, limit in sorted(LIMITS["clippy"].items()):
            if clippy["counts"].get(lint, 0) < limit:
                warn.append(f"`{lint}` is down to {clippy['counts'].get(lint, 0)}: lower its limit from {limit} so it stays down")
    lim = LIMITS["file_lines"]
    for p, n in sorted(head["lines"].items(), key=lambda x: -x[1]):
        was = base["lines"].get(p, 0)
        if n > lim and (was <= lim or n - was > LIMITS["file_growth"]):
            warn.append(f"`{p}` is {n} lines (was {was}; aim for under {lim})")
    lim = LIMITS["function_lines"]
    for k, (n, line) in sorted(head["funcs"].items(), key=lambda x: -x[1][0]):
        was = base["funcs"].get(k, (0, 0))[0]
        if n > lim and (was <= lim or n - was > LIMITS["function_growth"]):
            p, name = k.split(" ")
            warn.append(f"`{name}` in `{p}:{line}` is {n} lines (was {was}; aim for under {lim})")
    for f, g, lo, hi, glo in new_repeats(base, head)[:10]:
        warn.append(f"`{f}:{lo}-{hi}` repeats `{g}:{glo}`: share one function")
    for key, text in (("shared", "new shared mutable global: keep state in `Shell` or `Session`"), ("threads", "new hand-made thread: use the shared background runner"), ("allows", "new silenced lint")):
        for k in sorted(set(head[key]) - set(base[key])):
            p, name = k.split(" ", 1)
            warn.append(f"`{p}:{head[key][k]}` {text}" + (f" (`{name}`)" if key == "shared" else ""))
    return bad, warn


def report(base, head, bad, warn, clippy):
    a, b = totals(base), totals(head)
    out = [MARK, "### Code health", ""]
    if bad:
        out += ["**Must fix**", ""] + [f"- {x}" for x in bad] + [""]
    if warn:
        out += ["**Worth a look** (does not block)", ""] + [f"- {x}" for x in warn[:25]] + ([f"- and {len(warn) - 25} more"] if len(warn) > 25 else []) + [""]
    if not bad and not warn:
        out += ["Nothing got worse.", ""]
    out.append(table([("Before", a), ("After", b)]))
    if clippy is not None:
        out += ["", f"Clippy: {sum(clippy['counts'].values()):,} findings, limit {sum(LIMITS['clippy'].values()):,}."]
    return "\n".join(out) + "\n"


def rev(*args):
    return subprocess.run(["git", *args], capture_output=True, text=True, check=True).stdout.strip()


def trend(head):
    """(markdown, alert text or '') for the first-parent history of head."""
    now = totals(measure(read_tree(head)))
    cols, alerts = [], []
    for name, days in (("A week ago", 7), ("Yesterday", 1)):
        when = int(rev("show", "-s", "--format=%ct", head)) - days * 86400
        old = rev("rev-list", "-1", "--first-parent", f"--before={when}", head)
        if not old:
            continue
        try:
            was = totals(measure(read_tree(old)))
        except subprocess.CalledProcessError:
            continue
        cols.append((name, was))
        for k, pct in LIMITS["alert_growth_percent"]["week" if days == 7 else "day"].items():
            if k in was and now[k] > was[k] * (1 + pct / 100) and now[k] - was[k] >= LIMITS["alert_min_change"]:
                alerts.append(f"{k}: {was[k]:,} to {now[k]:,} since {name.lower()}")
    text = "\n".join([MARK, f"Measured at `{rev('rev-parse', '--short', head)}`. Tests are not counted.", "", table(cols + [("Now", now)])]) + "\n"
    return text, "\n".join(f"- {a}" for a in alerts)


def clippy_counts(stream):
    seen, places = set(), collections.defaultdict(list)
    ok = False
    for line in stream:
        if not line.startswith("{"):
            continue
        m = json.loads(line)
        if m.get("reason") == "build-finished":
            ok = m["success"]
        msg = m.get("message") or {}
        code = (msg.get("code") or {}).get("code") if isinstance(msg, dict) else None
        if m.get("reason") != "compiler-message" or msg.get("level") not in ("warning", "error") or not code:
            continue
        span = next((s for s in msg["spans"] if s["is_primary"]), None)
        if span is None or (code, span["file_name"], span["byte_start"]) in seen:
            continue
        seen.add((code, span["file_name"], span["byte_start"]))
        places[code].append(f"{span['file_name']}:{span['line_start']}")
    if not ok:
        sys.exit("clippy did not finish: the build failed, see above")
    return dict(counts={k: len(v) for k, v in sorted(places.items())}, places={k: sorted(v) for k, v in sorted(places.items())})


def api(method, path, data=None):
    base = os.environ["GITHUB_API_URL"] + "/repos/" + os.environ["GITHUB_REPOSITORY"]
    req = urllib.request.Request(f"{base}/{path}", method=method, data=json.dumps(data).encode() if data is not None else None,
                                 headers={"Authorization": "token " + os.environ["API_TOKEN"], "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.loads(r.read() or "null")


def post(md, pr=None, issue=None, alert=""):
    """Keep one comment on a pull request, or one open issue with the newest numbers in its body."""
    if pr:
        old = next((c for c in api("GET", f"issues/{pr}/comments") if MARK in c["body"]), None)
        api("PATCH", f"issues/comments/{old['id']}", {"body": md}) if old else api("POST", f"issues/{pr}/comments", {"body": md})
        return
    found = api("GET", "issues?type=issues&state=all&q=" + urllib.parse.quote(issue))
    old = next((i for i in found if i["title"] == issue and MARK in i["body"]), None)
    if old:
        api("PATCH", f"issues/{old['number']}", {"body": md, "state": "open"})
    else:
        old = api("POST", "issues", {"title": issue, "body": md, "assignees": os.environ.get("ALERT_ASSIGNEES", "").split()})
    if alert:
        api("POST", f"issues/{old['number']}/comments", {"body": alert})


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("compare"); c.add_argument("--base", required=True); c.add_argument("--head", required=True); c.add_argument("--clippy"); c.add_argument("--md")
    t = sub.add_parser("trend"); t.add_argument("--head", required=True); t.add_argument("--md"); t.add_argument("--alert-file")
    sub.add_parser("clippy")
    p = sub.add_parser("post"); p.add_argument("--md", required=True); p.add_argument("--pr"); p.add_argument("--issue"); p.add_argument("--alert-file")
    a = ap.parse_args()
    if a.cmd == "clippy":
        return print(json.dumps(clippy_counts(sys.stdin), indent=1))
    if a.cmd == "post":
        alert = Path(a.alert_file).read_text() if a.alert_file and Path(a.alert_file).exists() else ""
        return post(Path(a.md).read_text(), a.pr, a.issue, alert)
    code = 0
    if a.cmd == "trend":
        text, alert = trend(a.head)
        if a.alert_file and alert:
            Path(a.alert_file).write_text("The code got worse faster than the limits allow:\n\n" + alert + "\n")
    else:
        clippy = json.loads(Path(a.clippy).read_text()) if a.clippy else None
        base, head = measure(read_tree(a.base)), measure(read_tree(a.head))
        bad, warn = compare(base, head, clippy)
        text, code = report(base, head, bad, warn, clippy), int(bool(bad))
    print(text)
    if a.md:
        Path(a.md).write_text(text)
    sys.exit(code)


if __name__ == "__main__":
    main()
