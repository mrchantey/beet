"""variant_reasons.py PROFILE/build/CRATE: count a crate's variants by each fingerprint field,
so the field that splits them (features, profile, deps) stands out. Run by `just target-report`."""
import os, sys, json, glob, collections
build_crate = sys.argv[1]
rows = []
for h in os.listdir(build_crate):
    for fp in glob.glob(os.path.join(build_crate, h, "fingerprint", "*.json")):
        j = json.load(open(fp))
        rows.append(dict(kind=os.path.basename(fp).split("-")[0], rustc=j.get("rustc"), features=j.get("features"),
                         profile=j.get("profile"), target=j.get("target"), rustflags=" ".join(j.get("rustflags", [])),
                         config=j.get("config"),
                         deps=tuple(sorted(d[1] if isinstance(d, list) else str(d) for d in j.get("deps", [])))))
print(len(rows), "fingerprints")
for key in ["kind", "rustc", "features", "profile", "target", "rustflags", "config", "deps"]:
    c = collections.Counter(str(r[key])[:140] for r in rows)
    print(f"{key}: {len(c)} distinct", "" if len(c) > 6 else dict(c))
