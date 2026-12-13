//! Each perceive-act entry loads with its model mocked: the shared agent, the heads it
//! names and the voice and camera each declares, guarding the shipped entries
//! against drift. Nothing boots, so no server listens and no device opens: the
//! in-process heads dial a server that is not up and wait out their backoff.
beet::test_main!();

use beet::prelude::*;

/// The shared agent, as each entry instances it, its model mocked.
const AGENT: &str = include_str!("../examples/perceive_act/agent.bsx");

/// `source` with nothing booting on load: no server called once ready.
fn unbooted(source: &str) -> String { source.replace(", CallOnReady", "") }

/// Build `entry` from a compiled package holding the mocked agent.
async fn load(entry: &str) -> App {
	let mut app = app().await;
	let package = package(entry).await;
	build(&mut app, package).await;
	app
}

/// An app registering what the entries name, nothing built.
async fn app() -> App {
	let mut app = App::new();
	app.add_plugins(MinimalPlugins)
		.install_types::<(ThreadPlugin, ThreadUiPlugin, CrateCheckPlugin)>()
		.add_plugins(PerceiveActPlugin);
	app.world_mut().spawn(cli_registration());
	AsyncRunner::settle_async_tasks(app.world_mut()).await;
	app
}

/// A source directory holding the mocked agent and `entry`.
async fn package(entry: &str) -> BlobStore {
	let package = BlobStore::temp();
	package
		.insert(
			&fwd_path!("agent.bsx"),
			unbooted(AGENT).replace(
				"RobotStreamer{effort:ReasoningEffort::None}",
				"RobotStreamer{effort:ReasoningEffort::None, mock:true}",
			),
		)
		.await
		.unwrap();
	package
		.insert(&fwd_path!("main.bsx"), unbooted(entry))
		.await
		.unwrap();
	package
}

/// The entry of `package` compiled and built onto a root of `app`.
async fn build(app: &mut App, package: BlobStore) {
	let root = app
		.world_mut()
		.spawn((PackageFiles::new(package.clone()), package.clone()))
		.id();
	app.world_mut()
		.run_async_local_then(async move |world| {
			LinkedPackage::compile_documents(&world, &package)
				.await?
				.build_entry(&world, root)
				.await
		})
		.await
		.unwrap();
	TemplatePending::settle_owned(app.world_mut()).await;
}

/// A stand-in for the `beet` binary the entries check against, declaring the cli
/// feature names they name.
fn cli_registration() -> CrateRegistration {
	["thread", "sockets", "extra", "av", "winit", "secure"]
		.into_iter()
		.fold(
			CrateRegistration::new(
				"beet",
				Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
			),
			CrateRegistration::with_feature,
		)
		.with_skip_prefix()
}

/// No `<RequireCfg>` failed, which reports by writing `AppExit::error()`.
fn assert_crate_check_passed(app: &mut App) {
	app.world_mut()
		.run_system_once(|mut exits: MessageReader<AppExit>| {
			exits.read().count()
		})
		.unwrap()
		.xpect_eq(0);
}

/// The ids of every declared synthesizer, sorted.
fn voices(app: &mut App) -> Vec<String> {
	let mut voices = app
		.world_mut()
		.query_once::<&SpeechSynth>()
		.into_iter()
		.map(|synth| synth.describe())
		.collect::<Vec<_>>();
	voices.sort();
	voices
}

/// The camera each `take-photo` names, sorted.
fn cameras(app: &mut App) -> Vec<Option<SmolStr>> {
	let mut cameras = app
		.world_mut()
		.query_once::<&TakePhoto>()
		.into_iter()
		.map(|take| take.camera.clone())
		.collect::<Vec<_>>();
	cameras.sort();
	cameras
}

const KOKORO: &str = "the speech api at http://127.0.0.1:9000/v1/audio/speech (kokoro, am_michael)";

/// v1: the agent and the in-process head each speak through Kokoro, and both take
/// the fixtures.
#[beet::test]
async fn v1_loads() {
	let mut app =
		load(include_str!("../examples/perceive_act/main-v1.bsx")).await;
	assert_crate_check_passed(&mut app);
	voices(&mut app).xpect_eq(vec![KOKORO.to_string(), KOKORO.to_string()]);
	cameras(&mut app).xpect_eq(vec![None, None]);
	app.world_mut()
		.query_once::<&MockPostStreamer>()
		.len()
		.xpect_eq(1);
}

/// v2: the same head beside the wgpu body.
#[beet::test]
async fn v2_loads() {
	let mut app =
		load(include_str!("../examples/perceive_act/main-v2.bsx")).await;
	assert_crate_check_passed(&mut app);
	voices(&mut app).xpect_eq(vec![KOKORO.to_string(), KOKORO.to_string()]);
	cameras(&mut app).xpect_eq(vec![None, None]);
}

/// v3: no in-process head, so the agent alone, its head served to a browser.
#[beet::test]
async fn v3_loads() {
	let mut app =
		load(include_str!("../examples/perceive_act/main-v3.bsx")).await;
	assert_crate_check_passed(&mut app);
	voices(&mut app).xpect_eq(vec![KOKORO.to_string()]);
	cameras(&mut app).xpect_eq(vec![None]);
}

/// v3 pulled: its package pushed to its branch, then pulled into a fresh
/// directory, which loads as the source did.
#[beet::test]
async fn v3_loads_pulled() {
	let mut app = app().await;
	let source =
		package(include_str!("../examples/perceive_act/main-v3.bsx")).await;
	let compiler = PackageCompiler::new(
		DocParsers::of(app.world()).clone(),
		PackageLoader::local_pds(&source),
	);
	compiler
		.compile(&source, &fwd_path!("main.bsx"))
		.await
		.unwrap();
	let (sync, space) = compiler
		.sync(&source, &fwd_path!("main.bsx"))
		.await
		.unwrap();
	let pulled = BlobStore::temp();
	let written =
		SourceSync::new(&pulled, &fwd_path!("main.bsx"), sync.branch().clone())
			.pull(&space)
			.await
			.unwrap()
			.written;
	written.len().xpect_eq(2);
	build(&mut app, pulled).await;
	assert_crate_check_passed(&mut app);
	voices(&mut app).xpect_eq(vec![KOKORO.to_string()]);
	cameras(&mut app).xpect_eq(vec![None]);
}
