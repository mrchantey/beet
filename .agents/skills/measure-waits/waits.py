#!/usr/bin/env python3
"""Every wait a person using Beet meets, timed from where they sit: the command they
type, the page they open, the button they press.

    waits.py --beet=PATH [--package=NAME=FOLDER ..] [--only=WORD ..] [--rounds=5] [--json]

With no `--package` it measures only what no package has a part in: a press, a long
conversation and signing in, over fixtures of this repository. `--only` keeps the
waits whose name holds one of its words.

It drives a `beet` binary as a person does, knowing nothing of its insides, so any
installed one can be measured: `cargo build --release -p beet-cli --no-default-features
--features full` makes the one a person downloads. Each package is copied out of its
folder's last commit and served on ports of its own, and nothing of the machine's own
beet is touched. The browser's waits need a chromium and its `chromedriver`, those over
ssh an `ssh`: one that is not there is said and its waits left out.

A wait that fails is said, the rest are still measured and it exits 1. A time is the
middle of its rounds, with the quickest and the slowest beside it. A press
and signing in run in the browser's runtimes, built beforehand:

    beet build-runtimes tests/thin
    beet build-runtimes tests/sign_in

"""
import argparse, base64, contextlib, fcntl, http.server, json, os, platform, pty, re, secrets, select, shutil, signal, socket, statistics
import struct, subprocess, sys, tempfile, termios, threading, time, unicodedata, urllib.error, urllib.parse, urllib.request
from pathlib import Path

# how often a wait in progress is looked at, what a time is right to within
POLL = 0.005
# how long anything is waited for before it is taken to have failed
LONGEST = 180
# straight to this machine, whatever proxy the environment names
HTTP = urllib.request.build_opener(urllib.request.ProxyHandler({}))

# this repository, whose fixtures and examples are borrowed
BEET = Path(__file__).resolve().parents[3]

# the entry given to a package with none of its own: every document a page, an
# issue's its board, as `beet_project`'s README shows one
ENTRY = """<CliServer always=true {CallOnReady}>
<Router {HelpHandler}>
	<Route path="serve" {(HttpServer, SshTuiServer)}>
		<Router {Layout(Document("templates/Layout.bsx"))}>
			<RoutesFolder src="." filter=GlobFilter{exclude:["templates/**"]}/>
		</Router>
	</Route>
</Router>
</CliServer>
"""
# the entry `check` is run from, a package's own holding it or not
CHECK = """<CliServer always=true {CallOnReady}>
<Router {HelpHandler}><Route path="check" {Check}/></Router>
</CliServer>
"""
LAYOUT = """<PageShell flow=ShellFlow::Document>
	<Header/>
	<div class="container">
		<RouteSidebar home=false/>
		<main><IssueBoard/><slot/></main>
	</div>
</PageShell>
"""


class Failed(Exception):
	"""A wait that never ended, or ended in something other than what was waited for."""


def until(done, what, longest=LONGEST):
	"""Seconds until `done` answers something true, and what it answered."""
	started = time.perf_counter()
	while True:
		if found := done():
			return time.perf_counter() - started, found
		if time.perf_counter() - started > longest:
			raise Failed(f"{what} never came, in {longest} seconds")
		time.sleep(POLL)


def get(url, wait=LONGEST):
	"""The page at `url`, `None` where nothing listens yet."""
	try:
		return HTTP.open(urllib.request.Request(url, headers={"Accept": "text/html"}), timeout=wait).read().decode()
	except (OSError, urllib.error.URLError):
		return None


def free_port():
	with socket.socket() as probe:
		probe.bind(("127.0.0.1", 0))
		return probe.getsockname()[1]


class Beet:
	"""The binary measured, run with a home of its own, so the cache and the sign ins of
	whoever runs this are neither used nor touched."""

	def __init__(self, binary, home):
		self.binary = str(Path(binary).resolve())
		self.env = {**os.environ, "HOME": str(home), "XDG_CACHE_HOME": f"{home}/.cache", "NO_COLOR": "1"}

	def run(self, *args, folder, says):
		"""Seconds one command takes, from the key pressed to the prompt again, its answer
		holding `says`."""
		started = time.perf_counter()
		done = subprocess.run([self.binary, *args], cwd=folder, env=self.env, capture_output=True, text=True)
		taken = time.perf_counter() - started
		if says not in done.stdout:
			raise Failed(f"`beet {' '.join(args)}` answered no `{says}`:\n{done.stdout[-1000:]}{done.stderr[-2000:]}")
		return taken

	@contextlib.contextmanager
	def serving(self, folder, *args, port=None, env={}):
		"""A server started in `folder`, its ports and when it was started, stopped as this
		is left."""
		port, ssh = port or free_port(), free_port()
		with open(Path(self.env["HOME"]) / "serve.log", "ab") as log:
			started = time.perf_counter()
			process = subprocess.Popen([self.binary, *args, f"--port={port}", f"--ssh-port={ssh}"],
				cwd=folder, env={**self.env, **env}, stdout=log, stderr=log, stdin=subprocess.DEVNULL)
		try:
			yield argparse.Namespace(url=f"http://127.0.0.1:{port}", port=port, ssh=ssh, started=started, process=process)
		finally:
			process.send_signal(signal.SIGINT)
			try:
				process.wait(10)
			except subprocess.TimeoutExpired:
				process.kill()
				process.wait()


class Browser:
	"""A headless chromium with nothing kept from before, driven through its `chromedriver`."""

	def __init__(self, chromium, driver):
		self.port = free_port()
		self.driver = subprocess.Popen([driver, f"--port={self.port}"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
		self.session = ""
		until(lambda: get(f"http://127.0.0.1:{self.port}/status"), "chromedriver")
		self.session = "/session/" + self.ask("POST", "/session", {"capabilities": {"alwaysMatch": {
			"browserName": "chrome",
			"goog:chromeOptions": {"binary": chromium, "args": ["--headless=new", "--no-sandbox", "--no-proxy-server", "--window-size=1280,900"]},
		}}})["sessionId"]

	def __enter__(self):
		return self

	def __exit__(self, *_):
		with contextlib.suppress(Exception):
			self.ask("DELETE", "")
		self.driver.terminate()
		self.driver.wait()

	def ask(self, method, path, body=None):
		request = urllib.request.Request(f"http://127.0.0.1:{self.port}{self.session}{path}", method=method,
			data=None if body is None else json.dumps(body).encode(), headers={"Content-Type": "application/json"})
		try:
			return json.load(HTTP.open(request, timeout=LONGEST))["value"]
		except urllib.error.HTTPError as error:
			raise RuntimeError(json.load(error)["value"]["message"].splitlines()[0]) from None

	def script(self, code, *args):
		return self.ask("POST", "/execute/sync", {"script": code, "args": args})

	def before_each_page(self, code):
		"""Run `code` in every page before a script of its own."""
		self.ask("POST", "/goog/cdp/execute", {"cmd": "Page.addScriptToEvaluateOnNewDocument", "params": {"source": code}})

	def open(self, url):
		"""Seconds until the page at `url` is loaded, every file it names among it."""
		started = time.perf_counter()
		self.ask("POST", "/url", {"url": url})
		return time.perf_counter() - started

	def follow(self, address):
		"""Seconds from a press on the link to `address` until its page is loaded."""
		pressed = self.script("""
			const link = [...document.links].find(link => link.getAttribute('href') === arguments[0]);
			const pressed = performance.timeOrigin + performance.now();
			link.click();
			return pressed;""", address)
		_, loaded = until(lambda: self.script("""
			const [page] = performance.getEntriesByType('navigation');
			return performance.timeOrigin > arguments[0] && page.loadEventEnd > 0
				&& performance.timeOrigin + page.loadEventEnd""", pressed), f"the page at {address}")
		return (loaded - pressed) / 1000

	def element(self, selector, text=""):
		"""The element of `selector` whose own text holds `text`, waited for."""
		return until(lambda: self.script("""
			return [...document.querySelectorAll(arguments[0])]
				.find(element => (element.textContent + (element.value || '')).includes(arguments[1]) && element.checkVisibility())""",
			selector, text), f"`{selector}` saying `{text}`", 30)[1]["element-6066-11e4-a52e-4f735466cecf"]

	def press(self, selector, text=""):
		self.ask("POST", f"/element/{self.element(selector, text)}/click", {})

	def write(self, selector, text):
		self.ask("POST", f"/element/{self.element(selector)}/value", {"text": text})

	def shows(self, text, longest=30):
		"""Seconds until the open page, whichever it is by then, shows `text`."""
		def shown():
			# a page on its way out answers nothing
			with contextlib.suppress(RuntimeError):
				return text in self.script("return document.body ? document.body.innerText : ''")
		try:
			return until(shown, f"`{text}`", longest)[0]
		except Failed as error:
			page = self.script("return location.pathname + ' ' + document.body.innerText")
			raise Failed(f"{error}, the page saying: {page[:600]}") from None

	def leads(self, selector, text, to):
		"""Seconds from a press on the `selector` saying `text` until a page shows `to`,
		the press itself answered only once a page it leads to has loaded."""
		element = self.element(selector, text)
		started = time.perf_counter()
		self.ask("POST", f"/element/{element}/click", {})
		self.shows(to)
		return time.perf_counter() - started

	def answers(self, selector, text):
		"""Seconds from a press on the button saying `text` until `selector` says otherwise,
		by the page's own clock, up to the frame it is painted in."""
		return self.ask("POST", "/execute/async", {"script": """
			const [selector, text, done] = arguments;
			const button = [...document.querySelectorAll('button')].find(button => button.textContent.includes(text));
			const shown = document.querySelector(selector), before = shown.textContent;
			const pressed = performance.now();
			new MutationObserver((_, watching) => {
				if (document.querySelector(selector).textContent === before) return;
				watching.disconnect();
				requestAnimationFrame(() => setTimeout(() => done(performance.now() - pressed)));
			}).observe(document.body, { subtree: true, childList: true, characterData: true });
			button.click();""", "args": [selector, text]}) / 1000


def terminal(port, path, quiet=0.5):
	"""Seconds until a page over ssh is drawn, its last byte the one a quiet follows."""
	started = last = time.perf_counter()
	child, screen = pty.fork()
	if child == 0:
		os.execvp("ssh", ["ssh", "-tt", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
			"-o", "LogLevel=ERROR", "-p", str(port), "127.0.0.1", path])
	fcntl.ioctl(screen, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 100, 0, 0))
	drawn = b""
	try:
		while time.perf_counter() - started < LONGEST:
			if select.select([screen], [], [], 0.02)[0]:
				try:
					drawn += os.read(screen, 1 << 16)
				except OSError:
					break
				last = time.perf_counter()
			elif len(drawn) > 2000 and time.perf_counter() - last > quiet:
				break
	finally:
		os.close(screen)
		os.kill(child, signal.SIGKILL)
		os.waitpid(child, 0)
	if len(drawn) <= 2000:
		raise Failed(f"nothing was drawn over ssh: {drawn[-300:]!r}")
	return last - started


class Directory(http.server.BaseHTTPRequestHandler):
	"""The public directory of accounts, stood in for on this machine, so no account made
	to measure with is ever entered in the real one. It checks nothing."""
	operations = {}

	def answer(self, status, body=None):
		text = json.dumps(body).encode() if body is not None else b""
		self.send_response(status)
		self.send_header("Content-Type", "application/json")
		self.send_header("Content-Length", str(len(text)))
		self.send_header("Access-Control-Allow-Origin", "*")
		self.end_headers()
		self.wfile.write(text)

	def do_POST(self):
		did = urllib.parse.unquote(self.path[1:])
		self.operations[did] = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
		self.answer(200)

	def do_GET(self):
		did, *rest = urllib.parse.unquote(self.path[1:]).split("/")
		if did not in self.operations:
			return self.answer(404, {"message": f"DID not registered: {did}"})
		last = self.operations[did]
		if rest:
			return self.answer(200, last)
		self.answer(200, {
			"@context": ["https://www.w3.org/ns/did/v1"],
			"id": did,
			"alsoKnownAs": last["alsoKnownAs"],
			"verificationMethod": [{"id": f"{did}#{name}", "type": "Multikey", "controller": did,
				"publicKeyMultibase": key.removeprefix("did:key:")} for name, key in last["verificationMethods"].items()],
			"service": [{"id": f"#{name}", "type": service["type"], "serviceEndpoint": service["endpoint"]}
				for name, service in last["services"].items()],
		})

	def log_message(self, *_):
		pass


class Waits:
	"""What was measured, each wait a row, printed as it is known."""

	def __init__(self, args, beet, work):
		self.args, self.beet, self.work, self.rows, self.failed = args, beet, work, [], False

	@contextlib.contextmanager
	def told(self):
		"""Say a wait that failed and go on to the rest."""
		try:
			yield
		except Failed as error:
			self.failed = True
			print(f"FAILED: {error}", file=sys.stderr, flush=True)

	def wants(self, *names):
		return any(not self.args.only or any(word in name for word in self.args.only) for name in names)

	def tell(self, name, times, over="", note=""):
		if not self.wants(name):
			return
		row = {"wait": name, "over": over, "median_ms": round(statistics.median(times) * 1000, 1),
			"min_ms": round(min(times) * 1000, 1), "max_ms": round(max(times) * 1000, 1), "rounds": len(times), "note": note}
		self.rows.append(row)
		if not self.args.json:
			print(f"{name:34} {over:22} {row['median_ms']:>9} ms   {row['min_ms']:>9} to {row['max_ms']:<9} {note}", flush=True)

	def rounds(self, func):
		return [func() for _ in range(self.args.rounds)]

	def browser(self):
		return Browser(self.args.chromium, self.args.chromedriver)

	def has_browser(self):
		if os.path.exists(self.args.chromium) and shutil.which(self.args.chromedriver):
			return True
		print("no chromium with its chromedriver here, so the browser's waits are left out", file=sys.stderr)

	def package(self, name, folder):
		"""The waits over one package, a copy of its last commit."""
		copy = self.work / name
		subprocess.run(["git", "clone", "-q", "--depth=1", Path(folder).resolve().as_uri(), copy], check=True)
		if not (copy / "main.bsx").exists():
			(copy / "main.bsx").write_text(ENTRY)
			(copy / "templates").mkdir(exist_ok=True)
			(copy / "templates/Layout.bsx").write_text(LAYOUT)
		# a package answering over http alone answers a terminal too
		entry = (copy / "main.bsx").read_text()
		if "SshTuiServer" not in entry:
			(copy / "main.bsx").write_text(re.sub(r"\{(HttpServer(\{[^}]*\})?)\}", r"{(\1, SshTuiServer)}", entry, count=1))
		documents = sum(path.suffix in (".md", ".mdx", ".bsx", ".html") for path in copy.rglob("*"))
		over = f"{name}, {documents} docs"
		if self.wants("help"):
			with self.told():
				self.tell("help", self.rounds(lambda: self.beet.run("--help", folder=copy, says="serve")), over)
		if self.wants("check"):
			tools = self.work / "tools"
			tools.mkdir(exist_ok=True)
			(tools / "main.bsx").write_text(CHECK)
			# what it says last, whatever it found
			with self.told():
				self.tell("check", self.rounds(lambda: self.beet.run("check", str(copy), folder=tools, says="released")), over)
		if self.wants("serve", "page", "ssh", "edit"):
			with self.told():
				self.serve(copy, over)

	def serve(self, copy, over):
		serve = ("serve", "--server=http,ssh", "--watch")
		root = "" if (copy / "index.bsx").exists() or (copy / "index.md").exists() else "issues"

		def starts():
			with self.beet.serving(copy, *serve) as server:
				until(lambda: server.process.poll() is not None or get(f"{server.url}/{root}"), "the first page")
				return time.perf_counter() - server.started
		if self.wants("serve"):
			self.tell("serve, first page answered", self.rounds(starts), over)
		if not self.wants("page", "ssh", "edit"):
			return
		with self.beet.serving(copy, *serve) as server:
			until(lambda: get(f"{server.url}/{root}"), "the first page")
			if self.wants("page") and self.has_browser():
				with self.told():
					self.pages(server, root, over)
			if self.wants("ssh") and shutil.which("ssh"):
				with self.told():
					self.tell("ssh, page drawn", self.rounds(lambda: terminal(server.ssh, f"/{root}")), over)
			if self.wants("edit"):
				with self.told():
					self.tell("edit, page shows it", self.edits(copy, server), over)

	def pages(self, server, root, over):
		first = []
		for _ in range(self.args.rounds):
			with self.browser() as browser:
				first.append(browser.open(f"{server.url}/{root}"))
				# a spread of the pages it links, each opened once from it
				links = browser.script("""return [...new Set([...document.links].filter(link =>
					link.origin === location.origin && link.pathname !== location.pathname && !link.hash)
					.map(link => link.getAttribute('href')))]""")
				links = links[::max(1, len(links) // 12)][:12]
				nexts = {}
				for link in links:
					nexts[link] = browser.follow(link)
					browser.open(f"{server.url}/{root}")
		self.tell("page, first in a new browser", first, over)
		slowest = max(nexts, key=nexts.get)
		self.tell("page, next by a link", list(nexts.values()), over, f"slowest {slowest}")

	def edits(self, copy, server):
		"""An edit of one document until its page answers with it."""
		def served(path):
			parts = path.relative_to(copy).with_suffix("").parts
			return len(parts) > 1 and all(re.fullmatch(r"[a-z][a-z-]*", part) for part in parts) and parts[-1] != "index"
		document = min(filter(served, copy.rglob("*.md")), key=str)
		url = f"{server.url}/{document.relative_to(copy).with_suffix('')}"
		if not get(url):
			raise Failed(f"{document} is served no page")

		def edit():
			word = f"heron{secrets.token_hex(4)}"
			document.write_text(f"{document.read_text()}\n\n{word}\n")
			return until(lambda: word in (get(url) or ""), f"the edit of {document}")[0]
		return self.rounds(edit)

	def presses(self):
		"""A page's own change after a press, shown by a script alone and by a runtime in the
		tab, the first press before that runtime is up."""
		if not self.wants("press") or not self.has_browser():
			return
		folder = BEET / "tests/thin"
		for path, name, runtime in (("", "press, a script's page", "beet-thin"), ("full", "press, a runtime's page", "beet-ui")):
			if not (folder / "runtime" / runtime).exists():
				print(f"no `{runtime}` built in tests/thin, so `{name}` is left out", file=sys.stderr)
				continue
			first, later = [], []
			with self.beet.serving(BEET, f"--entry={folder}", "--server=http") as server:
				until(lambda: get(f"{server.url}/{path}"), "the page")
				for _ in range(self.args.rounds):
					with self.browser() as browser:
						browser.open(f"{server.url}/{path}")
						first.append(browser.answers("p", "Plant"))
						later += [browser.answers("p", "Plant") for _ in range(5)]
			self.tell(f"{name}, first", first)
			self.tell(name, later)

	def conversation(self):
		"""A stored thread opened in a browser and over ssh, at growing lengths."""
		if not self.wants("conversation"):
			return
		folder = self.work / "chat"
		shutil.copytree(BEET / "examples/thread", folder / "examples/thread")
		for count in (100, 1000, 10000):
			self.write_thread(folder / "target/group_chat", count)
			with self.beet.serving(folder, "--entry=examples/thread/group_chat.bsx", "--server=http,ssh") as server:
				until(lambda: get(server.url), "the conversation")
				over = f"{count} posts"
				if self.has_browser():
					with self.browser() as browser:
						self.tell("conversation, in a browser", self.rounds(lambda: browser.open(server.url)), over)
				if shutil.which("ssh"):
					self.tell("conversation, over ssh", self.rounds(lambda: terminal(server.ssh, "/")), over)

	@staticmethod
	def write_thread(folder, count):
		"""The rows of a conversation of `count` posts, as `{JsonTableStore}` keeps them."""
		def key(micros):
			value, digits = micros << 10, ""
			for _ in range(13):
				value, digits = value >> 5, "234567abcdefghijklmnopqrstuvwxyz"[value & 31] + digits
			return digits
		started = 1_750_000_000_000_000
		thread = key(started)
		index = {"$type": "org.beet.document",
			"org.beet.core#docMeta": {"title": "The garden"},
			"org.beet.thread#participants": {"actors": [{"actor": "actors/ann", "role": "user"}]},
			"org.beet.thread#thread": {"mount": "group_chat"}}
		rows = {"actors:ann": {"$type": "org.beet.document", "org.beet.core#docMeta": {"title": "Ann"}}, "index": index}
		for post in range(count):
			rows[f"posts:{key(started + (post + 1) * 1_000_000)}"] = {"$type": "org.beet.document",
				"org.beet.core#docMeta": {"authors": ["../actors/ann"]},
				"org.beet.thread#post": {"content": "org.beet.thread#postText", "status": "completed"},
				"org.beet.thread#postText": {"text": f"Row {post} has **six** beets in it, and the `heron` has been at two.\n\n- water the rest\n- mend the net"}}
		shutil.rmtree(folder, ignore_errors=True)
		folder.mkdir(parents=True)
		(folder / f"{thread}.json").write_text(json.dumps({"org.beet.document": rows}))
		(folder / "@root.json").write_text(json.dumps({"document_partitions": {thread: {}},
			"org.beet.document": {f"{thread}:index": index}}))

	def sign_in(self):
		"""Signing in to a site with an account kept by a host on this machine, each wait
		between what the person does."""
		if not self.wants("sign in") or not self.has_browser():
			return
		if not (BEET / "tests/sign_in/runtime/beet-ui").exists():
			print("no `beet-ui` built in tests/sign_in, so signing in is left out", file=sys.stderr)
			return
		directory = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Directory)
		threading.Thread(target=directory.serve_forever, daemon=True).start()
		plc, port = f"http://127.0.0.1:{directory.server_port}", free_port()
		folder = self.work / "pds"
		shutil.copytree(BEET / "examples/pds", folder, ignore=shutil.ignore_patterns("data", "backups"))
		entry = (folder / "main.bsx").read_text()
		entry = entry.replace('url="http://localhost:8337"', f'url="http://127.0.0.1:{port}" handle_domains=["pds.example"] plc_directory="{plc}"')
		(folder / "main.bsx").write_text(entry.replace("invite_only=true", "invite_only=false"))
		keys = {name: secrets.token_hex(32) for name in ("PDS_SECRET", "PDS_ROTATION_KEY", "PDS_PASSWORD_KEYS")}
		waits = {"the host asks": [], "the host lets in": [], "back, signed in": []}
		with self.beet.serving(folder, "serve", port=port, env=keys) as host, \
				self.beet.serving(BEET, "--entry=tests/sign_in", "--server=http") as site:
			until(lambda: get(f"{host.url}/account"), "the account host")
			until(lambda: get(site.url), "the site")
			password = "seven quiet lanterns"
			with self.browser() as browser:
				browser.open(f"{host.url}/account/create")
				browser.write("input[name=handle]", "ada")
				browser.write("input[type=password]", password)
				browser.press("button", "Create my account")
				browser.shows("ada.pds.example")
			for _ in range(self.args.rounds):
				with self.browser() as browser:
					browser.before_each_page(NETWORK.replace("HOST", host.url).replace("DIRECTORY", plc))
					browser.open(site.url)
					browser.write("input", "ada.pds.example")
					waits["the host asks"].append(browser.leads("button", "Sign in", "Your account is kept by"))
					browser.write("input[type=password]", password)
					waits["the host lets in"].append(browser.leads("button", "Sign in", "Allow"))
					waits["back, signed in"].append(browser.leads("button", "Allow", "Signed in as"))
		directory.shutdown()
		for name, times in waits.items():
			self.tell(f"sign in, {name}", times)


# the network a page reaches, answered on this machine: the account's host, the public
# directory, and names nobody published
NETWORK = """
	const real = globalThis.fetch;
	globalThis.fetch = (input, init) => {
		const url = new URL(input.url ?? input, location.href);
		for (const [service, local] of [['https://pds.example', 'HOST'], ['https://plc.directory', 'DIRECTORY']])
			if (url.href.startsWith(service)) return real(local + url.href.slice(service.length), init);
		if (url.hostname !== '127.0.0.1') return Promise.reject(new TypeError('Failed to fetch'));
		return real(input, init);
	};"""


def main():
	parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
	parser.add_argument("--beet", required=True, help="the binary to measure")
	parser.add_argument("--package", action="append", default=[], metavar="NAME=FOLDER", help="a git checkout holding a package")
	parser.add_argument("--only", action="append", help="only the waits whose name holds this")
	parser.add_argument("--rounds", type=int, default=5)
	parser.add_argument("--json", action="store_true", help="the machine and every wait as JSON")
	parser.add_argument("--chromium", default=next((path for name in ("chromium", "google-chrome") if (path := shutil.which(name))), "/opt/pw-browsers/chromium"))
	parser.add_argument("--chromedriver", default="chromedriver")
	args = parser.parse_args()
	memory = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / 2**30
	machine = f"{platform.machine()}, {os.cpu_count()} cores, {memory:.0f} GB"
	with tempfile.TemporaryDirectory(prefix="beet-waits-") as work:
		home = Path(work) / "home"
		home.mkdir()
		waits = Waits(args, Beet(args.beet, home), Path(work))
		if not args.json:
			print(machine)
		for package in args.package:
			waits.package(*package.split("=", 1))
		for wait in (waits.presses, waits.conversation, waits.sign_in):
			with waits.told():
				wait()
	if args.json:
		print(json.dumps({"machine": machine, "waits": waits.rows}, indent=1))
	sys.exit(waits.failed)


if __name__ == "__main__":
	main()
