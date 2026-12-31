# /// script
# requires-python = ">=3.11"
# dependencies = ["tree-sitter>=0.25,<0.26", "tree-sitter-rust>=0.24,<0.25"]
# ///
"""The public names a commit adds, one line a module: names.py <commit>"""
import sys
from pathlib import Path
commit = sys.argv[1]
source = (Path(__file__).parent / "compare.py").read_text().split("OUT.mkdir")[0]
sys.argv = ["compare.py", "-", "-", "-"]
exec(source)
diff = script.ConceptDiff(*script.sides(f"{commit}~1", commit))
for name, module in sorted(diff.modules.items()):
    names = []
    for entry in module.entries:
        if entry.symbol.public and entry.status in ("added", "renamed") and entry.symbol.kind not in ("use", "mod"):
            members = [member.name for member in entry.symbol.members if member.public]
            names.append(entry.symbol.path + (f" {{{', '.join(members)}}}" if members else ""))
        for member in entry.members:
            if entry.symbol.public and member.status == "added" and member.symbol.public:
                names.append(f"{entry.symbol.path}::{member.symbol.name}")
    if names:
        print(f"{name}: {', '.join(names)}")
