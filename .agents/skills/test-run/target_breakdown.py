"""target_breakdown.py PROFILE MEMBERS: break a cargo profile dir (build-dir layout) down by
owner, file kind and crate, with each crate's variant count. MEMBERS is the comma-separated
workspace package names, `_` for `-`. Sizes are uncompressed. Run by `just target-report`."""
import os, sys, time, collections
profile = sys.argv[1]
members = set(sys.argv[2].split(","))
build = os.path.join(profile, "build")
now = time.time()
by_kind = collections.Counter()
by_owner = collections.Counter()
by_crate = collections.Counter()
variants = collections.Counter()
stale = collections.Counter()
for crate in os.listdir(build):
    owner = "workspace" if crate.replace("-", "_") in members else "third-party"
    for h in os.listdir(os.path.join(build, crate)):
        hdir = os.path.join(build, crate, h)
        variants[crate] += 1
        newest = 0; total = 0
        for root, _, files in os.walk(hdir):
            for f in files:
                p = os.path.join(root, f)
                st = os.lstat(p)
                size = st.st_blocks * 512
                newest = max(newest, st.st_mtime)
                total += size
                if f.endswith(".dwo"): kind = "dwo"
                elif f.endswith(".rlib"): kind = "rlib"
                elif f.endswith(".rmeta"): kind = "rmeta"
                elif f.endswith((".so", ".wasm")): kind = "so/wasm"
                elif st.st_mode & 0o111 and "." not in f: kind = "executable"
                else: kind = "other"
                by_kind[(owner, kind)] += size
        by_owner[owner] += total
        by_crate[crate] += total
        if now - newest > 86400: stale[owner] += total
G = 1 << 30
print("owner totals (GiB):", {k: round(v / G, 1) for k, v in by_owner.items()})
print("untouched >24h (GiB):", {k: round(v / G, 1) for k, v in stale.items()})
print("by kind:")
for (o, k), v in sorted(by_kind.items(), key=lambda kv: -kv[1]): print(f"  {o:12} {k:10} {v / G:6.1f}")
print("top crates (GiB, variants):")
for c, v in by_crate.most_common(15): print(f"  {c:30} {v / G:6.1f} {variants[c]}")
print("most variants:", variants.most_common(8))
