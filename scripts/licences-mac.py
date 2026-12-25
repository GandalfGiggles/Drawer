#!/usr/bin/env python3
"""Collects the licences of everything that is inside of Drawer on the Mac, by the same rules as
scripts/licences.ps1 does for Windows.

    python3 scripts/licences-mac.py                  writes crates/app/licences-mac.txt
    python3 scripts/licences-mac.py --check          only says whether that file is still right
    python3 scripts/licences-mac.py --windows FILE   writes the list of Windows into FILE, without
                                                     the parts of MinGW, to compare with
                                                     licences.txt

Run it after every change of libraries. Only the standard library of Python is needed. CARGO and
RUSTC name other programs than the usual ones.
"""

import html
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

CODE = Path(__file__).resolve().parent.parent
APP = CODE / "crates" / "app"

# The libraries inside of the Rust Standard Library that are in the program.
STANDARD = "gimli|memchr|cfg-if|hashbrown|rustc-demangle"
# Rust's own page forgets some of them. This is from the licence in their source repositories.
# licences.txt doesn't have these yet.
FORGOTTEN = {
    "addr2line": "Copyright (c) 2016-2018 The gimli Developers",
    "object": "Copyright (c) 2015 The Gimli Developers",
}
MAC = ("aarch64-apple-darwin", "|".join([STANDARD, "libc", *FORGOTTEN]))
WINDOWS = ("x86_64-pc-windows-gnu", f"{STANDARD}|windows-link")

# Who holds the rights where a library names no authors, from the licence in its source repository.
HOLDERS = {"https://github.com/madsmtm/objc2": "Mads Marquart"}

BEGIN = (
    "Drawer is built with the work of many others, who allow everybody to use it. Thank you.\n"
    "These are their names and their licences. SQLite is in the public domain and needs none.\n"
)

MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def tool(name):
    found = os.environ.get(name.upper()) or shutil.which(name)
    if found:
        return found
    home = Path.home() / ".cargo" / "bin" / name
    if home.is_file():
        return str(home)
    raise SystemExit(f"{name} is missing. Install Rust from https://rustup.rs.")


def output(words):
    done = subprocess.run(words, cwd=CODE, capture_output=True, encoding="utf-8")
    if done.returncode:
        raise SystemExit(f"Failed: {' '.join(words)}\n{done.stderr}")
    return done.stdout


def order(text):
    """To sort as PowerShell does: capitals don't count, "-" hardly, and other signs come before
    digits, which come before letters."""

    def weight(c):
        return (2 if c.isalpha() else 1 if c.isdigit() else 0, c.casefold())

    signs = [i for i, c in enumerate(text) if c in "-'"]
    return ([weight(c) for c in text if c not in "-'"], signs)


def libraries(about):
    """Everything that the app needs, but not what only helps to build it."""
    packages = {package["id"]: package for package in about["packages"]}
    nodes = {node["id"]: node for node in about["resolve"]["nodes"]}
    found = set()
    todo = [p["id"] for p in about["packages"] if p["name"] == "app" and not p["source"]]
    while todo:
        id_ = todo.pop()
        if id_ in found or "proc-macro" in packages[id_]["targets"][0]["kind"]:
            continue
        found.add(id_)
        for needs in nodes[id_]["deps"]:
            if any(not kind["kind"] for kind in needs["dep_kinds"]):
                todo.append(needs["pkg"])
    outside = (packages[id_] for id_ in found if packages[id_]["source"])
    return sorted(outside, key=lambda p: (order(p["name"]), order(p["version"])))


def read_text(path):
    data = path.read_bytes()
    encoding = "utf-16" if data[:2] in (b"\xff\xfe", b"\xfe\xff") else "utf-8"
    text = data.decode(encoding, errors="replace")
    for old, new in (("\r", ""), ("\t", "    "), ("\ufeff", ""), ("\f", "")):
        text = text.replace(old, new)
    lines = []
    for line in text.split("\n"):
        line = line.rstrip()
        # Some have a whole paragraph in one line.
        while len(line) > 100:
            cut = line.rfind(" ", 0, 101)
            if cut <= 0:
                break
            lines.append(line[:cut])
            line = line[cut + 1 :]
        lines.append(line)
    return "\n".join(lines).strip("\n")


def licence_of(library, folders):
    """The texts that belong to one library."""
    who = f"{library['name']} {library['version']}"
    there = Path(library["manifest_path"]).parent
    begins = re.compile(r"(licen[sc]e|copying|notice)", re.I)
    files = [f for f in there.iterdir() if f.is_file() and begins.match(f.name)]
    files.sort(key=lambda f: order(f.name))
    licence = library["license"] or ""
    plain = [f for f in files if "mit" in f.name.lower()]
    allowed = [f for f in files if not re.search("apache|gpl|unlicense", f.name, re.I)]
    apache = [f for f in files if "apache" in f.name.lower()]
    # Where one can choose, the short one. Where several count, all of them.
    if " AND " in licence.upper() and files:
        take = [f for f in files if not plain or f not in apache]
    else:
        take = plain[:1] or allowed[:1] or apache[:1]
    if take:
        return [(who, read_text(f)) for f in take]
    # These say which licence they have, but forgot its text.
    names = ", ".join(re.sub(" <.*", "", author) for author in library["authors"])
    if not names:
        repository = library["repository"] or library["name"]
        names = HOLDERS.get(repository, f"the authors of {repository}")
    if "MIT" in licence.upper():
        return [(who, f"Copyright (c) {names}\n\n{MIT}")]
    for name, from_ in (("BSL-1.0", "error-code"), ("APACHE-2.0", "winit")):
        if name in licence.upper() and from_ in folders:
            return [(who, read_text(folders[from_] / "LICENSE"))]
    raise SystemExit(f"No licence for {who}, which has {licence or 'none'}")


def standard_library(names):
    """What Rust itself puts into every program."""
    own = "Copyright (c) The Rust Project Developers (see https://thanks.rust-lang.org)"
    parts = [("The Rust Standard Library", f"{own}\n\n{MIT}")]
    sysroot = Path(output([tool("rustc"), "--print", "sysroot"]).strip())
    page = (sysroot / "share/doc/rust/COPYRIGHT-library.html").read_text(encoding="utf-8")
    for section in page.split("<h3>")[1:]:
        found = re.match(rf"\W+((?:{names})-[\d.]+)</h3>", section, re.I)
        if not found:
            continue
        who = re.sub(r"-([\d.]+)$", r" \1", found[1])
        text = re.search(r"(?is)<code>[^<]*mit[^<]*</code></summary>\s*<pre>(.*?)</pre>", section)
        if not text:
            raise SystemExit(f"No licence for {who} inside of Rust")
        lines = html.unescape(text[1]).replace("\r", "").split("\n")
        parts.append((f"{who} (in the Rust Standard Library)", "\n".join(map(str.rstrip, lines))))
    named = {who.split()[0] for who, _ in parts}
    for name, holder in FORGOTTEN.items():
        if name in names.split("|") and name not in named:
            parts.append((f"{name} (in the Rust Standard Library)", f"{holder}\n\n{MIT}"))
    return [(who, text.strip("\n")) for who, text in parts]


def collect(target, names):
    """The whole list for a program of `target`, and how many libraries it has."""
    words = [tool("cargo"), "metadata", "--format-version", "1", "--locked"]
    about = json.loads(output(words + ["--filter-platform", target]))
    folders = {p["name"]: Path(p["manifest_path"]).parent for p in about["packages"]}
    found = libraries(about)
    parts = [part for library in found for part in licence_of(library, folders)]
    fonts = folders["epaint_default_fonts"] / "fonts"
    for font, file in (
        ("Font: Ubuntu Light", "UFL.txt"),
        ("Font: Noto Emoji", "OFL.txt"),
        ("Font: Hack", "Hack-Regular.txt"),
        ("Font: Emoji Icons", "emoji-icon-font-mit-license.txt"),
        ("Font: egui icons", "egui-icons.txt"),
    ):
        parts.append((font, read_text(fonts / file)))
    parts += standard_library(names)

    # The same text only once, with everybody whom it belongs to.
    groups = {}
    for who, text in parts:
        groups.setdefault(re.sub(r"\s+", " ", text), []).append((who, text))
    everything = [BEGIN]
    # Two texts of the same library (dpi): PowerShell leaves their order to chance. This is the order
    # that licences.txt has.
    for group in sorted(groups.values(), key=lambda group: (order(group[0][0]), len(group))):
        lines, line = [], ""
        for name in dict.fromkeys(who for who, _ in group):
            if len(line) + len(name) > 90:
                lines.append(f"{line},")
                line = name
            else:
                line = f"{line}, {name}" if line else name
        who = "\n".join(filter(None, lines + [line]))
        rule = "=" * 80
        everything.append(f"\n{rule}\n{who}\n{rule}\n\n{group[0][1]}\n")
    return "".join(everything), len(found)


def main(arguments):
    check = arguments == ["--check"]
    if len(arguments) == 2 and arguments[0] == "--windows":
        goal = Path(arguments[1]).resolve()
        if goal == APP / "licences.txt":
            raise SystemExit("licences.txt is made on Windows, by scripts/licences.ps1.")
        target, names = WINDOWS
        print("Left out: the two parts of MinGW-w64, whose files are only on the PC.")
    elif check or not arguments:
        goal = APP / "licences-mac.txt"
        target, names = MAC
    else:
        raise SystemExit("Usage: licences-mac.py [--check | --windows FILE]")
    everything, count = collect(target, names)
    if check:
        old = goal.read_text(encoding="utf-8").replace("\r", "") if goal.is_file() else ""
        if old != everything:
            raise SystemExit("Failed: the licences changed. Run python3 scripts/licences-mac.py.")
        print(f"The licences of {count} libraries are up to date.")
    else:
        goal.write_bytes(everything.encode("utf-8"))
        lines = len(everything.split("\n"))
        print(f"Wrote {goal} for {count} libraries, {lines} lines")


if __name__ == "__main__":
    main(sys.argv[1:])
