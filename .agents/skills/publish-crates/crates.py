#!/usr/bin/env python3
"""Beet's crates on their way to crates.io, run from the workspace root.

    crates.py order                what is published and in which order, one
                                   `name version manifest` a line
    crates.py serve PORT DIR       crates.io, holding the `.crate` files of DIR too
    crates.py check DIR            packages each crate and installs `beet-cli` from
                                   them alone, all of it in DIR, emptied before and,
                                   where it passes, after
    crates.py publish [--dry-run]  publishes each crate of `order` crates.io does not
                                   hold at its version, so a run that stopped carries on
"""
import functools, hashlib, http.server, io, json, os, shutil, subprocess, sys, tarfile, threading, time, tomllib
import urllib.error, urllib.request
from pathlib import Path

INDEX = "https://index.crates.io"
DOWNLOADS = "https://static.crates.io/crates"
# https://crates.io/docs/rate-limits: a burst, then one each so many seconds
NEW_NAMES = (5, 600)
NEW_VERSIONS = (30, 60)


def order():
	"""Every crate of the workspace and each fork one depends on, a crate after all
	it names: what it tests with too, which crates.io asks for by version."""
	crates, waiting = {}, ["Cargo.toml"]
	while waiting:
		output = subprocess.check_output(
			["cargo", "metadata", "--no-deps", "--format-version", "1", "--manifest-path", waiting.pop()])
		for package in json.loads(output)["packages"]:
			if package["name"] in crates or package["publish"] == []:
				continue
			# a path with no version is a crate testing itself, which cargo leaves out
			needs = {dep["name"]: dep["path"] for dep in package["dependencies"]
				if dep.get("path") and dep["req"] != "*"}
			crates[package["name"]] = (package["version"], package["manifest_path"], needs)
			waiting += [f"{path}/Cargo.toml" for name, path in needs.items() if name not in crates]
	ordered = []
	while len(ordered) < len(crates):
		# the forks first, as nothing of beet's is needed by one
		ready = sorted((name for name, (_, _, needs) in crates.items()
			if name not in ordered and needs.keys() <= set(ordered)), key=lambda name: (not name.startswith("beet_fork_"), name))
		if not ready:
			sys.exit(f"these need each other, so none can be first: {sorted(crates.keys() - set(ordered))}")
		ordered.append(ready[0])
	return [(name, *crates[name][:2]) for name in ordered]


def refuse_uncommitted(crates):
	"""Exits where a package would hold a file git does not, ie an account's data beside an
	example that has run: a manifest's `include` reaches past `.gitignore`, and `cargo`
	lists only a tracked file's changes as uncommitted."""
	# what cargo writes itself
	written = {"Cargo.lock", "Cargo.toml.orig", ".cargo_vcs_info.json"}
	for name, _, manifest in crates:
		packaged = subprocess.check_output(
			["cargo", "package", "--list", "--allow-dirty", "--manifest-path", manifest], text=True).splitlines()
		committed = subprocess.check_output(["git", "ls-files"], cwd=Path(manifest).parent, text=True).splitlines()
		if stray := sorted(set(packaged) - set(committed) - written):
			sys.exit(f"{name} would be published with files git does not hold:\n" + "\n".join(stray))


@functools.cache
def published(name):
	"""The index lines crates.io holds for a crate, none where it has no such name."""
	name = name.lower()
	folder = {1: "1", 2: "2", 3: f"3/{name[:1]}"}.get(len(name), f"{name[:2]}/{name[2:4]}")
	try:
		return urllib.request.urlopen(f"{INDEX}/{folder}/{name}").read().decode().splitlines()
	except urllib.error.HTTPError as error:
		if error.code in (404, 410, 451):
			return []
		raise


def index_line(crate):
	"""The line crates.io would write for a package, read off its normalized manifest."""
	data = crate.read_bytes()
	with tarfile.open(fileobj=io.BytesIO(data)) as tar:
		manifest = tomllib.loads(tar.extractfile(f"{crate.stem}/Cargo.toml").read().decode())
	package, deps = manifest["package"], []
	for target, table in [(None, manifest), *manifest.get("target", {}).items()]:
		for kind, key in [("normal", "dependencies"), ("dev", "dev-dependencies"), ("build", "build-dependencies")]:
			for name, dep in table.get(key, {}).items():
				dep = {"version": dep} if isinstance(dep, str) else dep
				deps.append({
					"name": name, "package": dep.get("package"), "req": dep["version"],
					"features": dep.get("features", []), "optional": dep.get("optional", False),
					"default_features": dep.get("default-features", True),
					"target": target, "kind": kind, "registry": None,
				})
	return {
		"name": package["name"], "vers": package["version"], "deps": deps,
		"cksum": hashlib.sha256(data).hexdigest(), "features": manifest.get("features", {}),
		"links": package.get("links"), "rust_version": package.get("rust-version"), "yanked": False, "v": 2,
	}


def registry(port, folder):
	"""A server standing in for crates.io, where cargo is told to replace it: a package
	of `folder` is served as published, read as it is asked for, and every other crate
	is crates.io's."""

	class Registry(http.server.BaseHTTPRequestHandler):
		protocol_version = "HTTP/1.1"
		# an answer leaves whole: its body, sent after its headers, waits 40 ms for them
		# to be acknowledged, and cargo asks for a thousand crates each time
		wbufsize = -1

		def log_message(self, *_):
			pass

		def answer(self, status, body=b"", **headers):
			self.send_response(status)
			for name, value in {"Content-Length": len(body), **headers}.items():
				self.send_header(name, str(value))
			self.end_headers()
			self.wfile.write(body)

		def do_GET(self):
			match self.path.strip("/").split("/"):
				case ["config.json"]:
					self.answer(200, json.dumps({"dl": f"http://127.0.0.1:{port}/download/{{crate}}/{{version}}"}).encode())
				case ["download", name, version] if (crate := folder / f"{name}-{version}.crate").exists():
					self.answer(200, crate.read_bytes())
				case ["download", name, version]:
					self.answer(302, Location=f"{DOWNLOADS}/{name}/{name}-{version}.crate")
				case [*_, name]:
					own = [index_line(crate) for crate in folder.glob(f"{name}-[0-9]*.crate")]
					# one packaged here stands before one published under its number
					held = {line["vers"] for line in own}
					lines = [line for line in published(name) if json.loads(line)["vers"] not in held]
					lines += [json.dumps(line) for line in own]
					self.answer(200 if lines else 404, "\n".join(lines).encode())

	server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Registry)
	# the port taken, where asked for any
	port = server.server_port
	return server


def check(folder):
	"""Installs `beet-cli` as a stranger does, by the line the docs give and with the Rust they
	would get today, from the packages publishing would upload: a file a crate reaches outside its package, a version nothing
	holds or a patch it leans on fails here, and nowhere in the workspace."""
	shutil.rmtree(folder, ignore_errors=True)
	crates, home, scratch = folder / "crates", folder / "home", folder / "scratch"
	for path in (crates, home, scratch):
		path.mkdir(parents=True)
	server = registry(0, crates)
	threading.Thread(target=server.serve_forever, daemon=True).start()
	(home / "config.toml").write_text(
		'[source.crates-io]\nreplace-with = "packaged"\n'
		f'[source.packaged]\nregistry = "sparse+http://127.0.0.1:{server.server_port}/"\n')
	# a home of its own, so no crate comes from a cache holding another build of its version
	# and nothing telling beet it is in a workspace
	env = {name: value for name, value in os.environ.items()
		if not name.startswith("BEET_") and name != "RUSTUP_TOOLCHAIN"}
	env |= {"CARGO_HOME": str(home), "CARGO_TARGET_DIR": str(folder / "build"), "CARGO_PROFILE_DEV_DEBUG": "0"}
	# the newest stable, whatever this machine builds beet with, and leaving its own alone
	env["RUSTUP_HOME"] = str(folder / "rustup")
	subprocess.run(["rustup", "toolchain", "install", "stable", "--profile", "minimal", "--no-self-update"],
		env=env, check=True)
	subprocess.run(["rustup", "default", "stable"], env=env, check=True)

	# one by one in the order they go up, so each finds only what is up before it
	crates_up = order()
	refuse_uncommitted(crates_up)
	for name, version, manifest in crates_up:
		print(f"packaging {name} {version}", flush=True)
		subprocess.run(["cargo", "package", "--quiet", "--manifest-path", manifest, "--no-verify", "--allow-dirty"],
			env=env, check=True)
		shutil.copy(folder / "build/package" / f"{name}-{version}.crate", crates)

	# away from the workspace, whose files and cargo config a stranger lacks
	runtime, version, _ = crates_up[-1]
	subprocess.run(["cargo", "install", "--locked", "--debug", runtime, "--version", f"={version}",
		"--root", str(folder)], env=env, cwd=scratch, check=True)
	(scratch / "main.bsx").write_text(
		'<CallOnReady {CliServer}><Router><Route path="/" {FixedPage}><p>installed</p></Route></Router></CallOnReady>')
	page = subprocess.run([folder / "bin/beet"], cwd=scratch, stdout=subprocess.PIPE, text=True, check=True).stdout
	if "installed" not in page:
		sys.exit(f"the installed beet answered {page!r}")
	# gigabytes nothing reads again, kept only where a failure is to be looked into
	shutil.rmtree(folder)
	print("PASS check-installs")


def publish(dry_run):
	"""Publishes in order at the pace crates.io allows one account."""
	waits = {True: list(NEW_NAMES), False: list(NEW_VERSIONS)}
	crates_up = order()
	refuse_uncommitted(crates_up)
	for name, version, manifest in crates_up:
		lines = published(name)
		if version in {json.loads(line)["vers"] for line in lines}:
			print(f"{name} {version}: held by crates.io already")
			continue
		allowance = waits[is_new := not lines]
		if allowance[0] == 0:
			print(f"waiting {allowance[1] // 60} min, crates.io's limit on {'new names' if is_new else 'versions'}")
			dry_run or time.sleep(allowance[1])
		else:
			allowance[0] -= 1
		print(f"{name} {version}: {'a new name' if is_new else 'a new version'}", flush=True)
		dry_run or subprocess.run(["cargo", "publish", "--manifest-path", manifest, "--no-verify"], check=True)


match sys.argv[1:]:
	case ["order"]:
		for crate in order():
			print(*crate)
	case ["serve", port, folder]:
		registry(int(port), Path(folder)).serve_forever()
	case ["check", folder]:
		check(Path(folder).absolute())
	case ["publish"]:
		publish(False)
	case ["publish", "--dry-run"]:
		publish(True)
	case _:
		sys.exit(__doc__)
