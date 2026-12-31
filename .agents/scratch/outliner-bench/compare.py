#!/usr/bin/env -S uv run --quiet --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["tree-sitter>=0.25,<0.26", "tree-sitter-rust>=0.24,<0.25"]
# ///
"""One commit's concept diff by the script and by the prototype outliner, their output side by side.

    compare.py <outliner binary> <commit> <out dir>     run from the commit's repository

The diff around the outline is the script's in both, so a difference is the outliner's.
"""

import importlib.util
import json
import subprocess
import sys
import time
from pathlib import Path

SCRIPT = Path.home() / "me/factory/.agents/scripts/concept_diff.py"
spec = importlib.util.spec_from_file_location("concept_diff", SCRIPT)
script = importlib.util.module_from_spec(spec)
sys.modules["concept_diff"] = script
spec.loader.exec_module(script)

BINARY, COMMIT, OUT = sys.argv[1], sys.argv[2], Path(sys.argv[3])


class BeetOutline:
    def __init__(self, source: bytes, all_tests: bool):
        done = subprocess.run([BINARY, *(["--tests"] if all_tests else [])], input=source, capture_output=True, check=True)
        read = json.loads(done.stdout)
        self.broken = read["broken"]
        self.module_doc = read["module_doc"].split("\n")
        self.symbols = [self.symbol(symbol) for symbol in read["symbols"]]

    def symbol(self, read: dict) -> "script.Symbol":
        before = script.squash(read["before"])
        after = script.squash(read["after"]).rstrip(";= ").rstrip()
        after = after if after[:1] in ("", "(", "<", ":", ",") else " " + after
        kind, container = read["kind"], read["container"]
        qualified = f"{container}::{read['name']}" if container else read["name"]
        if kind in ("impl", "use"):
            signature = shape = before.rstrip(";")
        elif kind in ("field", "variant"):
            signature = shape = script.squash(read["before"] + read["name"] + read["after"])
        else:
            signature, shape = f"{before} {qualified}{after}".strip(), f"{before} §{after}".strip()
        return script.Symbol(
            kind=kind,
            name=script.squash(read["name"]),
            scope=tuple(read["scope"]),
            container=container,
            public=read["public"],
            signature=signature,
            shape=shape,
            doc=read["doc"],
            attrs=tuple(script.squash(attr) for attr in read["attrs"]),
            body=read["body"],
            line=read["line"],
            test=read["test"],
            is_case=read["is_case"],
            members=[self.symbol(member) for member in read["members"]],
        )


OUT.mkdir(parents=True, exist_ok=True)
base, tree = script.sides(f"{COMMIT}~1", COMMIT)
for name, outline in (("script", script.RustOutline), ("beet", BeetOutline)):
    script.LANGUAGES[".rs"] = outline
    start = time.monotonic()
    diff = script.ConceptDiff(base, tree)
    text = diff.render()
    (OUT / f"{name}.md").write_text(text)
    broken = [module.name for module in diff.modules.values() if module.broken]
    print(f"{name}: {len(text.splitlines())} lines, {sum(len(m.entries) for m in diff.modules.values())} entries, "
          f"{time.monotonic() - start:.1f}s, parsed with errors {broken}")
added, removed = script.line_counts((OUT / "script.md").read_text(), (OUT / "beet.md").read_text())
print(f"between them: +{added} -{removed} lines")
