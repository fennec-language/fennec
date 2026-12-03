#!/usr/bin/env python3
"""test-programs.py OUT [ROOT]: writes every Fennec program the workspace's Rust tests hold as a
string literal into the folder OUT, one a file, for the nightly to hold to the oracle
(`oracle-programs.sh`). A program is a literal with `def main(` in it.

Each is named by where it's written, `CRATE__FILE__ITEM.fen`, ITEM being the test function or
constant it's in, with `-2`, `-3` after for a second and third there. A name stays the same as
lines are added around it, so a list can name one. The same program written twice is kept once,
under its first name.

It reads Rust's string literals as Rust does: `"..."` with its escapes, and a `\\` ending a line,
which drops the newline and the next line's leading spaces; and raw strings, `r"..."` and
`r#"..."#`. Comments and character literals are stepped over. A literal with `{{` or `}}`, or a
`{name}` hole outside an f-string, is a `format!` template, not a program, and is left out.

It prints how many it wrote and left out for each file, and the total last, as
`programs: N written`."""
import hashlib
import os
import re
import sys


def literals(text):
    """Each string literal's value and where it starts."""
    at, size = 0, len(text)
    while at < size:
        ch = text[at]
        if text.startswith("//", at):
            end = text.find("\n", at)
            at = size if end < 0 else end
        elif text.startswith("/*", at):
            end = text.find("*/", at + 2)
            at = size if end < 0 else end + 2
        elif ch == "'":
            # A character literal, or a lifetime, which is stepped over a character at a time.
            match = re.match(r"'(\\x[0-9a-fA-F]{2}|\\u\{[0-9a-fA-F]+\}|\\.|[^\\'])'", text[at:at + 16])
            at += len(match.group(0)) if match else 1
        elif ch == "r" and re.match(r'r#*"', text[at:at + 12]) and (
            at == 0 or not (text[at - 1].isalnum() or text[at - 1] == "_")
        ):
            hashes = len(re.match(r'r(#*)"', text[at:at + 12]).group(1))
            start = at + 2 + hashes
            end = text.find('"' + "#" * hashes, start)
            if end < 0:
                return
            yield text[start:end], at
            at = end + 1 + hashes
        elif ch == '"':
            start, out, at = at, [], at + 1
            while at < size and text[at] != '"':
                c = text[at]
                if c == "\\":
                    nxt = text[at + 1]
                    if nxt == "\n":
                        at += 2
                        while at < size and text[at] in " \t\r\n":
                            at += 1
                        continue
                    if nxt == "u":
                        close = text.find("}", at)
                        out.append(chr(int(text[at + 3:close], 16)))
                        at = close + 1
                        continue
                    if nxt == "x":
                        out.append(chr(int(text[at + 2:at + 4], 16)))
                        at += 4
                        continue
                    escapes = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}
                    out.append(escapes.get(nxt, nxt))
                    at += 2
                    continue
                out.append(c)
                at += 1
            yield "".join(out), start
            at += 1
        else:
            at += 1


def template(value):
    """Whether a literal is a `format!` template rather than a program."""
    if "{{" in value or "}}" in value:
        return True
    return bool(re.search(r"\{[a-z_]*\}", value)) and 'f"' not in value and "print(f" not in value


def item_at(text, at):
    """The function or constant the text at `at` is in: the last one opened before it."""
    found = None
    for match in re.finditer(r"\b(?:fn|const|static)\s+([A-Za-z_][A-Za-z0-9_]*)", text[:at]):
        found = match.group(1)
    return found or "top"


def main():
    if len(sys.argv) not in (2, 3):
        print("usage: test-programs.py OUT [ROOT]", file=sys.stderr)
        return 2
    out = sys.argv[1]
    root = sys.argv[2] if len(sys.argv) == 3 else "."
    os.makedirs(out, exist_ok=True)
    seen, total = set(), 0
    crates = os.path.join(root, "crates")
    for crate in sorted(os.listdir(crates)):
        tests = os.path.join(crates, crate, "tests")
        for folder, dirs, files in sorted(os.walk(tests)):
            dirs.sort()
            # A fixture folder holds programs as files, which the nightly reads as they are.
            dirs[:] = [name for name in dirs if name != "fixtures"]
            for file in sorted(files):
                if not file.endswith(".rs"):
                    continue
                path = os.path.join(folder, file)
                text = open(path, encoding="utf-8").read()
                stem = os.path.relpath(path, tests)[:-3].replace(os.sep, "_")
                wrote = left = 0
                count = {}
                for value, at in literals(text):
                    if "def main(" not in value:
                        continue
                    if template(value):
                        left += 1
                        continue
                    body = value.lstrip("\n")
                    body = body if body.endswith("\n") else body + "\n"
                    digest = hashlib.sha256(body.encode("utf-8")).hexdigest()
                    item = item_at(text, at)
                    count[item] = count.get(item, 0) + 1
                    if digest in seen:
                        continue
                    seen.add(digest)
                    name = f"{crate}__{stem}__{item}" + (f"-{count[item]}" if count[item] > 1 else "")
                    with open(os.path.join(out, name + ".fen"), "w", encoding="utf-8") as program:
                        program.write(body)
                    wrote += 1
                if wrote or left:
                    print(f"{crate}/tests/{os.path.relpath(path, tests)}: wrote {wrote}, left out {left} that look like templates")
                total += wrote
    print(f"programs: {total} written")
    return 0


sys.exit(main())
