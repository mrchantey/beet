//! The site's how-to guides followed as a reader follows them, so the code on
//! each page is code that runs.
//!
//! A [`Guide`] takes its page's fences in order, in a directory of its own. A
//! markup or script fence led by a comment naming a path is written there, and
//! each `beet` line of a shell fence is run by the `beet` this package builds,
//! refused where it fails.
beet::test_main!();

use beet::prelude::*;
use std::path::Path;
use std::process::Child;
use std::process::Command;

/// A guide's page and the directory it is followed in.
struct Guide {
	/// The page's markdown.
	page: String,
	/// Where its files are written and its commands run.
	dir: TempDir,
}

impl Guide {
	/// The guide at `page`, a path of the workspace.
	fn new(page: &str) -> Self {
		Self {
			page: fs_ext::read_to_string(
				AbsPath::new_workspace_rel(page).unwrap(),
			)
			.unwrap(),
			dir: TempDir::new().unwrap(),
		}
	}

	/// This guide with a font at `path`, the one its reader is asked to bring.
	fn with_font(self, path: &str) -> Self {
		fs_ext::write(self.dir.path().join(path), FontFace::TEST_FONT).unwrap();
		self
	}

	/// The page's fences in order, each its language and its body.
	fn fences(&self) -> Vec<(&str, &str)> {
		self.page
			.split("```")
			.skip(1)
			.step_by(2)
			.map(|fence| fence.split_once('\n').unwrap())
			.collect()
	}

	/// Writes `body` where its leading comment names, answering whether it
	/// names one.
	fn write(&self, body: &str) -> bool {
		let markup = body
			.strip_prefix("<!-- ")
			.and_then(|rest| rest.split_once(" -->"));
		let script = body
			.strip_prefix("// ")
			.and_then(|rest| rest.split_once('\n'))
			.filter(|(path, _)| path.ends_with(".js"));
		let Some((path, _)) = markup.or(script) else {
			return false;
		};
		fs_ext::write(self.dir.path().join(path), body).unwrap();
		true
	}

	/// Runs `line` in the guide's directory, its `beet` this package's,
	/// answering what it prints.
	fn run(&self, line: &str) -> String {
		let beet = env!("CARGO_BIN_EXE_beet");
		let output = Command::new("sh")
			.arg("-c")
			.arg(line.replacen("beet", beet, 1))
			.current_dir(self.dir.path())
			.output()
			.unwrap();
		if !output.status.success() {
			panic!(
				"`{line}` failed:\n{}",
				String::from_utf8_lossy(&output.stderr)
			);
		}
		String::from_utf8(output.stdout).unwrap()
	}

	/// The guide's package served by `command`, on a port of its own.
	fn serve(&self, command: &[&str]) -> Served {
		let port = HttpServer::free_port().unwrap();
		Command::new(env!("CARGO_BIN_EXE_beet"))
			.args(command)
			.arg(format!("--port={port}"))
			.current_dir(self.dir.path())
			.spawn()
			.unwrap()
			.xmap(|child| Served { child, port })
	}

	/// The file at `path` in the guide's directory.
	fn read(&self, path: &str) -> Vec<u8> {
		fs_ext::read(self.dir.path().join(path)).unwrap()
	}
}

/// A guide's package while it is served, stopped once dropped.
struct Served {
	/// The `beet` serving it.
	child: Child,
	/// Where it listens.
	port: u16,
}

impl Served {
	/// The address of `path` on it.
	fn url(&self, path: &str) -> String {
		format!("http://127.0.0.1:{}{path}", self.port)
	}

	/// The page at `path`, asked for until the server is up.
	async fn get(&self, path: &str) -> String {
		loop {
			let answer = Request::get(self.url(path))
				.with_accept(MediaType::Html)
				.send()
				.await;
			match answer {
				Ok(answer) => {
					return answer
						.into_result()
						.await
						.unwrap()
						.text()
						.await
						.unwrap();
				}
				Err(_) => time_ext::sleep_millis(50).await,
			}
		}
	}
}

impl Drop for Served {
	fn drop(&mut self) {
		self.child.kill().ok();
		self.child.wait().ok();
	}
}

/// The vector crate's README draws its example, its command as printed.
#[beet::test(timeout_ms = 120_000)]
async fn draws_the_vector_readmes_example() {
	let guide =
		Guide::new("crates/beet_vector/README.md").with_font("fonts/inter.ttf");
	guide.write(
		r#"<!-- main.bsx -->
<CallOnReady {CliServer}>
<Router>
	<Route path="render" {RenderPackage}/>
	<FontFace family="Inter" src=["fonts/inter.ttf"]/>
</Router>
</CallOnReady>"#,
	);
	let [(_, picture), (_, command)] = guide.fences()[..2] else {
		panic!("the example is a picture, then its command");
	};
	guide.write(&format!("<!-- dot.bsx -->\n{picture}"));
	guide.run(&command.replace("<package>", "."));
	Raster::from_png(&guide.read("sheet.png")).unwrap();
}

/// The picture guide's every step but the two needing more than `beet`, the
/// server a reader leaves running and the video `ffmpeg` encodes.
#[beet::test(timeout_ms = 120_000)]
async fn animates_a_picture() {
	let guide = Guide::new("site/routes/docs/animate-a-picture.md")
		.with_font("fonts/FiraSans-Bold.ttf");
	for (lang, body) in guide.fences() {
		match lang {
			"jsx" if guide.write(body) => {}
			// the one line added to the picture
			"jsx" => {
				let picture = "pictures/sprout.bsx";
				let text = String::from_utf8(guide.read(picture)).unwrap();
				let parallel = "\t<Parallel>\n";
				text.contains(parallel).xpect_true();
				guide.write(&text.replacen(
					parallel,
					&format!("{parallel}{body}"),
					1,
				));
			}
			"sh" => body
				.lines()
				.filter(|line| {
					!line.contains("--server") && !line.contains("export-video")
				})
				.for_each(|line| {
					guide.run(line);
				}),
			lang => panic!("a guide has no `{lang}` fence"),
		}
	}

	// the frames looked at are drawn, the sheet of 0s to 1.8s two rows of four
	let sheet = Raster::from_png(&guide.read("sheet.png")).unwrap();
	let gap = TimelineFrameSheet::GAP;
	sheet.width().xpect_eq(gap + 4 * (240 + gap));
	// the drawing is there, a leaf left of its middle
	let still = Raster::from_png(&guide.read("still.png")).unwrap();
	still.pixel(148, 200).xpect_eq([0x6a, 0xa8, 0x4f, 255]);
	// the page plays the picture and its sound
	for path in ["assets/sprout/sprout.svg", "sprout.svg"] {
		String::from_utf8(guide.read(path))
			.unwrap()
			.xpect_contains("#E69138");
	}
	(guide.read("assets/sprout/sprout.ogg").len() > 1000).xpect_true();
}

/// The shared list as its reader makes it: the page served with its form, an
/// entry posted as the page posts one, the server stopped, then the entry read
/// back by the guide's own command, a process of its own.
#[beet::test(timeout_ms = 120_000)]
async fn shares_a_list() {
	let guide = Guide::new("site/routes/docs/how-to/shared-list.md");
	for (lang, body) in guide.fences() {
		if matches!(lang, "jsx" | "html" | "js") {
			guide.write(body).xpect_true();
		}
	}
	let read = guide
		.fences()
		.into_iter()
		.flat_map(|(_, body)| body.lines())
		.find(|line| line.contains(".listRecords --collection"))
		.unwrap()
		.to_string();
	guide.run(&read).xpect_contains(r#""records":[]"#);

	let server = guide.serve(&["--server=http"]);
	server
		.get("/")
		.await
		.xpect_contains(r#"<form id="add" hidden"#)
		.xpect_contains(r#"name="title""#)
		.xpect_contains(r#"src="/scripts/list.js""#);
	server
		.get("/scripts/list.js")
		.await
		.xpect_contains("setInterval(show, 3000)");
	Request::post(
		server.url(
			"/xrpc/org.beet.records.changeRecord?collection=org.example.bug",
		),
	)
	.with_json_body(&value!({
		"ops": [{ "verb": "create", "value": { "title": "login" } }],
	}))
	.unwrap()
	.send()
	.await
	.unwrap()
	.into_result()
	.await
	.unwrap();
	// what a terminal shows of the same page
	server.get("/").await.xpect_contains("login");
	drop(server);

	guide
		.run(&read)
		.xpect_contains(r#""title":"login","done":false"#);
}

/// Writes the files `guide` has its reader make for a board into `dir`:
/// frontmatter opens each, so the page names them in its text alone.
fn board_documents(guide: &Guide, dir: &Path) {
	let documents = [
		"issues/index.md",
		"issues/order-paint.md",
		"issues/paint-shed.md",
		"actors/robin.md",
	];
	let fences = guide.fences();
	for (path, (_, body)) in documents
		.into_iter()
		.zip(fences.iter().filter(|(lang, _)| *lang == "md"))
	{
		fs_ext::write(dir.join(path), body).unwrap();
	}
}

/// The board as its reader makes it, checked and served: the painting waits on
/// the paint, and may be started once the paint's own file says it is done.
#[beet::test(timeout_ms = 120_000)]
async fn keeps_work_on_a_board() {
	let guide = Guide::new("site/routes/docs/how-to/work-board.md");
	let fences = guide.fences();
	for (_, body) in fences.iter().filter(|(lang, _)| *lang == "jsx") {
		guide.write(body).xpect_true();
	}
	board_documents(&guide, guide.dir.path());
	guide.run("beet check .");
	guide.run("beet schema Issue").xpect_contains("waits");

	let server = guide.serve(&["serve", "--watch", "--server=http"]);
	let board = server.get("/").await;
	board
		.as_str()
		.xpect_contains("Doing (1)")
		.xpect_contains("Needs attention (1)")
		.xpect_contains(r#"href="/?show=leaves""#);
	server
		.get("/?show=leaves")
		.await
		.xpect_contains("Doing (1)");
	server
		.get("/paint-shed")
		.await
		.xpect_contains("Waits on <a")
		.xnot()
		.xpect_contains("Waited on");

	let paint = String::from_utf8(guide.read("issues/order-paint.md")).unwrap();
	fs_ext::write(
		guide.dir.path().join("issues/order-paint.md"),
		paint.replace("[Issue]\n", "[Issue]\noutcome = \"completed\"\n"),
	)
	.unwrap();
	while !server.get("/paint-shed").await.contains("Waited on <a") {
		time_ext::sleep_millis(50).await;
	}
	server.get("/").await.xpect_contains("Done (1)");
}

/// The board put on the site its reader already has, drawn once in the site's
/// own chrome.
#[beet::test(timeout_ms = 120_000)]
async fn puts_a_board_on_a_site() {
	let site = Guide::new("site/routes/docs/how-to/markdown-site.md");
	let board = Guide::new("site/routes/docs/how-to/work-board.md");
	let write = |path: &str, body: &str| {
		fs_ext::write(site.dir.path().join(path), body).unwrap()
	};
	let find = |guide: &Guide, text: &str| {
		guide
			.fences()
			.into_iter()
			.map(|(_, body)| body.to_string())
			.find(|body| body.starts_with(text))
			.unwrap()
	};
	write("templates/Layout.bsx", &find(&site, "<PageShell"));
	write("routes/index.md", "# Field Notes\n");
	write("templates/Board.bsx", &find(&board, "<FrontmatterHeader"));
	board_documents(&board, site.dir.path());
	let routes = "\t<RoutesFolder src=\"routes\"/>\n";
	write(
		"main.bsx",
		&find(&site, "<RuntimeConfig").replace(
			routes,
			&format!("{routes}{}", find(&board, "<Route path=\"work\"")),
		),
	);
	site.run("beet check .");

	let server = site.serve(&["--server=http"]);
	let page = server.get("/work").await;
	page.matches("<html").count().xpect_eq(1);
	page.matches("id=\"page-footer\"").count().xpect_eq(1);
	page.as_str()
		.xpect_contains("The shed")
		.xpect_contains("Paint the shed");
}
