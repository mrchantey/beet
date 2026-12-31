#!/usr/bin/env -S uv run --quiet --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["tree-sitter>=0.25,<0.26", "tree-sitter-rust>=0.24,<0.25"]
# ///
"""Every Rust file of beet's crates outlined by the script and by the prototype, their symbols compared.

    whole.py <outliner binary> <crates dir>
"""
import collections, sys, tempfile
from pathlib import Path
binary, root = sys.argv[1], Path(sys.argv[2])
source = (Path(__file__).parent / "compare.py").read_text().split("OUT.mkdir")[0]
sys.argv = ["compare.py", binary, "-", tempfile.gettempdir()]
exec(source)

def flat(symbols, trail=()):
    for symbol in symbols:
        yield (symbol.kind, symbol.scope, symbol.container, symbol.name, trail), symbol
        yield from flat(symbol.members, trail + (symbol.name,))

tally, examples, files, differing = collections.Counter(), collections.defaultdict(list), 0, 0
for path in sorted(root.rglob("*.rs")):
    files += 1
    bytes_read = path.read_bytes()
    held = script.RustOutline(bytes_read, False), BeetOutline(bytes_read, False)
    sides = []
    for outline in held:
        table = collections.defaultdict(list)
        for key, symbol in flat(outline.symbols):
            table[key].append(symbol)
        sides.append(table)
    found = []
    for key in sorted(set(sides[0]) | set(sides[1]), key=repr):
        old, new = sides[0].get(key, []), sides[1].get(key, [])
        if len(old) != len(new):
            found.append((f"{'only script' if len(old) > len(new) else 'only beet'} {key[0]}", key, "", ""))
        for one, two in zip(old, new):
            for field in ("public", "signature", "doc", "attrs", "body", "line", "test", "is_case"):
                if getattr(one, field) != getattr(two, field):
                    found.append((f"{field} {key[0]}", key, getattr(one, field), getattr(two, field)))
    if "\n".join(held[0].module_doc).strip() != "\n".join(held[1].module_doc).strip():
        found.append(("module doc", (), "", ""))
    differing += bool(found)
    for what, key, one, two in found:
        label = f"{what} ({'file tree-sitter broke on' if held[0].broken else 'clean file'})"
        tally[label] += 1
        if len(examples[label]) < 3:
            examples[label].append(f"{path.relative_to(root)} {key[2:4]}\n      script {str(one)[:160]!r}\n      beet   {str(two)[:160]!r}")
print(f"{files} files, {differing} differ")
for label, count in tally.most_common():
    print(f"{count:6} {label}")
    for example in examples[label]:
        print("    " + example)
