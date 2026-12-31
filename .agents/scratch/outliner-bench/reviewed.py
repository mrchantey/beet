"""A review's patch as a loose commit on the main it was written against: prints `<commit> <base>`.

    reviewed.py <factory commit>:<patch path> <landed beet commit>
"""
import os, re, subprocess, sys, tempfile

def git(*args, cwd="/runners/r10/repos/beet", env=None, data=None, check=True):
    return subprocess.run(["git", *args], cwd=cwd, env=env, input=data, capture_output=True, check=check)

patch = git("show", sys.argv[1], cwd=os.path.expanduser("~/me/factory")).stdout
patch = b"".join(part for part in re.split(rb"(?m)^(?=diff --git )", patch) if part.startswith(b"diff --git a/beet/"))
candidates = git("log", "--first-parent", "-80", "--format=%H", f"{sys.argv[2]}~1").stdout.decode().split()
errors = ""
with tempfile.TemporaryDirectory(dir=os.environ["SCRATCH"]) as folder:
    env = {**os.environ, "GIT_INDEX_FILE": f"{folder}/index"}
    for base in candidates:
        git("read-tree", base, env=env)
        done = git("apply", "--cached", "-p2", "--include=*", env=env, data=patch, check=False)
        if done.returncode == 0:
            tree = git("write-tree", env=env).stdout.decode().strip()
            commit = git("commit-tree", tree, "-p", base, "-m", "reviewed").stdout.decode().strip()
            print(commit[:12], base[:9])
            break
        errors = errors or done.stderr.decode()[:600]
    else:
        print("no base takes it:", errors)
