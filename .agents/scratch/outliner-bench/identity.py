"""How often one file's symbols share a kind and path, and whether attributes tell them apart: identity.py <binary> <crates>"""
import collections, json, subprocess, sys
from pathlib import Path
total = shared = by_cfg = alike = 0
examples, kinds = [], collections.Counter()
for path in Path(sys.argv[2]).rglob("*.rs"):
    read = json.loads(subprocess.run([sys.argv[1]], input=path.read_bytes(), capture_output=True, check=True).stdout)
    table = collections.defaultdict(list)
    for symbol in read["symbols"]:
        kinds[symbol["kind"]] += 1
        kinds["member"] += len(symbol["members"])
        table[(symbol["kind"], *symbol["scope"], symbol["container"], symbol["name"])].append(symbol)
        total += 1
    for key, held in table.items():
        if len(held) > 1:
            shared += len(held)
            told = {tuple(attr for attr in symbol["attrs"] if "cfg" in attr) for symbol in held}
            if len(told) == len(held):
                by_cfg += len(held)
            else:
                alike += len(held)
                examples.append(f"{path.relative_to(sys.argv[2])} {key} x{len(held)}")
print(f"{total} symbols, {shared} sharing a path in their file: {by_cfg} told apart by their cfg, {alike} not")
print(kinds.most_common())
print("\n".join(examples[:14]))
