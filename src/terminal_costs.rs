//! What a terminal in a window costs a frame, stage by stage: a scripted
//! program scrolling, typing at a prompt or at rest in a real [`PtySession`],
//! its one view filling the window.
//!
//! `TERMINAL_COSTS="<columns>x<rows> <scale> <window|image|paint> <program>"`,
//! a process each, as winit makes one event loop.
use super::*;
use crate::net::prelude::*;
use crate::prelude::*;
use crate::scene::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::camera::RenderTarget;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::image::Image;
use bevy::math::UVec2;
use bevy::render::Render;
use bevy::render::RenderApp;
use bevy::render::RenderSystems;
use bevy::render::render_phase::ViewSortedRenderPhases;
use bevy::render::render_resource::TextureFormat;
use bevy::render::renderer::RenderAdapterInfo;
use bevy::ui_render::TransparentUi;
use bevy::window::Window;
use bevy::winit::WinitSettings;
use std::fmt::Write;
use std::sync::Arc;
use std::sync::Mutex;

/// What the program prints.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Program {
	/// A build's log, a screen of lines a frame.
	Log,
	/// The same, a line a frame.
	LogLine,
	/// Source as an editor colors it, every column used, a screen a frame.
	Source,
	/// Source, a line a frame.
	SourceLine,
	/// Two true colors to every cell, a line a frame.
	Picture,
	/// A letter echoed at a prompt every fourth frame.
	Typing,
	/// Nothing, after a prompt.
	Idle,
}

impl Program {
	fn parse(name: &str) -> Self {
		match name {
			"log" => Self::Log,
			"log-line" => Self::LogLine,
			"source" => Self::Source,
			"source-line" => Self::SourceLine,
			"picture" => Self::Picture,
			"typing" => Self::Typing,
			"idle" => Self::Idle,
			name => panic!("no program `{name}`"),
		}
	}

	/// The `index`th line it prints on a terminal `columns` wide.
	fn line(&self, index: usize, columns: usize) -> String {
		let mut line = String::new();
		match self {
			Self::Log | Self::LogLine => {
				let detail = "/work/target/release/deps ".repeat(6);
				let width = (20 + index * 37 % (columns - 20)).min(columns);
				let text = format!(
					"crate-{index} v0.{}.{} ({detail})",
					index % 9,
					index % 7
				);
				write!(
					line,
					"\x1b[1;32m   Compiling\x1b[0m {}",
					&text[..text.len().min(width - 13)]
				)
			}
			Self::Source | Self::SourceLine => {
				let mut column = 0;
				let mut word = index;
				while column < columns {
					let length = (2 + word * 7 % 9).min(columns - column);
					let letter = char::from(b'a' + (word % 26) as u8);
					write!(line, "\x1b[3{}m", 1 + word % 6).unwrap();
					line.extend(core::iter::repeat_n(letter, length - 1));
					line.push(' ');
					column += length;
					word += 1;
				}
				Ok(())
			}
			Self::Picture => (0..columns).try_for_each(|column| {
				let (red, green) = (column * 255 / columns, index * 5 % 256);
				write!(
					line,
					"\x1b[38;2;{red};{green};90;48;2;{green};40;{red}m#"
				)
			}),
			Self::Typing | Self::Idle => Ok(()),
		}
		.unwrap();
		line.push_str("\x1b[0m\r\n");
		line
	}
}

/// One run: what it prints and what each frame of it cost.
#[derive(Resource)]
struct Run {
	script: ScriptedPty,
	program: Program,
	size: UVec2,
	session: Entity,
	surface: Entity,
	/// Updates since the view took its size.
	updates: usize,
	printed: usize,
	frames: Vec<Frame>,
}

/// One frame's times.
#[derive(Debug, Default, Clone)]
struct Frame {
	costs: FrameCosts,
	/// The emulator reading what was printed and its grid written.
	parse: Duration,
	/// The cascade, the decorations and the layout.
	layout: Duration,
	/// The main world's update.
	main: Duration,
	/// The renderer's own work on the cpu until its passes are recorded.
	prepare: Duration,
	/// The whole update, the renderer's included.
	update: Duration,
	/// Since the update before began.
	gap: Duration,
	/// The draws of the pass painting the page.
	draws: usize,
}

/// When each stage of this update began, shared with the render world.
#[derive(Debug, Default, Clone, Resource)]
struct Clock(Arc<Mutex<Stamps>>);

#[derive(Debug, Default, Clone)]
struct Stamps {
	start: Option<Instant>,
	before: Option<Instant>,
	stage: Option<Instant>,
	frame: Frame,
}

impl Clock {
	fn with<Out>(&self, func: impl FnOnce(&mut Stamps) -> Out) -> Out {
		func(&mut self.0.lock().unwrap())
	}
}

impl Run {
	const WARMUP: usize = 60;
	const FRAMES: usize = 300;

	/// System: takes the last frame's costs, then prints the next one's.
	fn step(
		mut run: ResMut<Self>,
		clock: Res<Clock>,
		costs: Res<SurfaceCosts>,
		sizes: Query<&PtySize>,
		surfaces: Query<&PixelBuffer>,
		mut exit: MessageWriter<AppExit>,
	) {
		let mut frame = clock.with(|stamps| {
			let now = Instant::now();
			let gap = stamps.start.map(|start| now - start);
			let mut frame = core::mem::take(&mut stamps.frame);
			frame.gap = gap.unwrap_or_default();
			stamps.start = Some(now);
			frame
		});
		frame.costs = costs.take();
		let Run { program, size, .. } = *run;
		let pty = sizes.get(run.session).unwrap();
		if UVec2::new(pty.cols().into(), pty.rows().into()) != size {
			run.updates += 1;
			assert!(run.updates < 500, "the view offered {pty}, not {size}");
			return;
		}
		run.frames.push(frame);
		let columns = size.x as usize;
		let lines = match program {
			Program::Log | Program::Source => size.y as usize,
			Program::LogLine | Program::SourceLine | Program::Picture => 1,
			Program::Typing | Program::Idle => 0,
		};
		if run.printed == 0 {
			// a screen already full, a prompt beneath it
			let screen = (0..size.y as usize * 2)
				.map(|index| match program {
					Program::Typing | Program::Idle => Program::Log,
					program => program,
				}
				.line(index, columns))
				.collect::<String>();
			run.script.print(format!("{screen}$ "));
			run.printed = size.y as usize * 2;
		}
		if lines > 0 {
			let text = (run.printed..run.printed + lines)
				.map(|index| program.line(index, columns))
				.collect::<String>();
			run.printed += lines;
			run.script.print(text);
		}
		if program == Program::Typing && run.frames.len().is_multiple_of(4) {
			let echo = match run.frames.len() % 200 {
				0 => "\r$ \x1b[K",
				_ => "x",
			};
			run.script.print(echo);
		}
		if run.frames.len() == Self::WARMUP + Self::FRAMES {
			run.report(surfaces.get(run.surface).unwrap());
			exit.write(AppExit::Success);
		}
	}

	fn report(&self, buffer: &PixelBuffer) {
		let measured = &self.frames[Self::WARMUP..];
		let changed = measured
			.iter()
			.filter(|frame| frame.costs.regions > 0)
			.collect::<Vec<_>>();
		cross_log!(
			"{} changed of {} updates, surface {}",
			changed.len(),
			measured.len(),
			buffer.size()
		);
		let frames = match changed.is_empty() {
			true => measured.iter().collect(),
			false => changed,
		};
		let quantiles = |name: &str, value: &dyn Fn(&Frame) -> f64| {
			let mut values =
				frames.iter().map(|frame| value(frame)).collect::<Vec<_>>();
			values.sort_by(f64::total_cmp);
			let at = |part: f64| {
				values[((values.len() - 1) as f64 * part).round() as usize]
			};
			cross_log!("{name:<11}{:>12.3}{:>12.3}", at(0.5), at(0.95));
		};
		let millis = |time: Duration| time.as_secs_f64() * 1000.;
		cross_log!("{:<11}{:>12}{:>12}", "", "median", "p95");
		quantiles("parse", &|frame| millis(frame.parse));
		quantiles("layout", &|frame| millis(frame.layout));
		quantiles("list", &|frame| millis(frame.costs.list));
		quantiles("damage", &|frame| millis(frame.costs.damage));
		quantiles("raster", &|frame| millis(frame.costs.raster));
		quantiles("upload", &|frame| millis(frame.costs.upload));
		quantiles("main", &|frame| millis(frame.main));
		quantiles("prepare", &|frame| millis(frame.prepare));
		quantiles("update", &|frame| millis(frame.update));
		quantiles("gap", &|frame| millis(frame.gap));
		quantiles("primitives", &|frame| frame.costs.primitives as f64);
		quantiles("regions", &|frame| frame.costs.regions as f64);
		quantiles("draws", &|frame| frame.draws as f64);
		quantiles("KiB", &|frame| frame.costs.bytes as f64 / 1024.);
		let status = std::fs::read_to_string("/proc/self/status").unwrap();
		for line in status.lines().filter(|line| {
			line.starts_with("VmHWM") || line.starts_with("VmRSS")
		}) {
			cross_log!("{line}");
		}
		if let Ok(path) = std::env::var("TERMINAL_COSTS_PICTURE") {
			let UVec2 { x, y } = buffer.size();
			let mut picture = format!("P6 {x} {y} 255\n").into_bytes();
			picture.extend(
				buffer.to_rgba().chunks_exact(4).flat_map(|rgba| &rgba[..3]),
			);
			fs_ext::write(path, picture).unwrap();
		}
	}
}

/// Marks when a stage begins, or what it took once it has ended.
fn begin(clock: Res<Clock>) {
	clock.with(|stamps| stamps.stage = Some(Instant::now()));
}

fn end(write: fn(&mut Frame, Duration)) -> impl Fn(Res<Clock>) {
	move |clock| {
		clock.with(|stamps| {
			if let Some(stage) = stamps.stage.take() {
				write(&mut stamps.frame, stage.elapsed());
			}
		});
	}
}

fn since_start(write: fn(&mut Frame, Duration)) -> impl Fn(Res<Clock>) {
	move |clock| {
		clock.with(|stamps| {
			if let Some(start) = stamps.start {
				write(&mut stamps.frame, start.elapsed());
			}
		});
	}
}

/// Counts what the phase painting the page draws, each batch one draw.
fn count_draws(
	clock: Res<Clock>,
	phases: Res<ViewSortedRenderPhases<TransparentUi>>,
) {
	let draws = phases
		.values()
		.flat_map(|phase| phase.items.values())
		.filter(|item| !item.batch_range.is_empty())
		.count();
	clock.with(|stamps| stamps.frame.draws = draws);
}

/// Runs after everything else of the main world's update.
#[derive(Debug, Clone, PartialEq, Eq, Hash, ScheduleLabel)]
struct MainEnded;

#[test]
#[ignore = "a measurement, run by name with `TERMINAL_COSTS`"]
fn terminal_costs() {
	let asked = std::env::var("TERMINAL_COSTS").unwrap();
	let [cells, scale, shown, program] =
		asked.split(' ').collect::<Vec<_>>().try_into().unwrap();
	let (columns, rows) = cells.split_once('x').unwrap();
	let cells = UVec2::new(columns.parse().unwrap(), rows.parse().unwrap());
	let scale = scale.parse::<f32>().unwrap();
	let size = cells * UVec2::new(10, 20) * scale as u32;
	let program = Program::parse(program);

	// `window-gpu` and `image-gpu` paint by the gpu, whatever the adapter
	let (shown, painter) = match shown.strip_suffix("-gpu") {
		Some(shown) => (shown, SurfacePainter::Gpu),
		None => (shown, SurfacePainter::Cpu),
	};
	let on_image = shown == "image";

	let mut app = App::new();
	match shown {
		"window" => {
			app.add_plugins(
				page_window_runner()
					.disable::<WinitPacingPlugin>()
					.set(bevy::winit::WinitPlugin {
						run_on_any_thread: true,
					}),
			)
			.insert_resource(WinitSettings::continuous());
		}
		"image" => {
			app.add_plugins((MinimalPlugins, SurfaceRenderPlugins));
		}
		"paint" => {
			app.add_plugins((
				MinimalPlugins,
				bevy::input::InputPlugin,
				PixelSurfacePlugin,
			));
		}
		shown => panic!("shown on no `{shown}`"),
	}
	let clock = Clock::default();
	app.add_plugins((
		BsxDefaultsPlugin,
		material::MaterialStylePlugin::default(),
	))
	.install_types::<(AsyncPlugin, PtySessionPlugin, PtyViewPlugin)>()
	.insert_resource(clock.clone())
	.init_resource::<SurfaceCosts>()
	.add_systems(First, Run::step)
	.add_systems(Update, begin.before(FeedEmulatorsSet))
	.add_systems(
		PostParseTree,
		(end(|frame, took| frame.parse = took), begin)
			.chain()
			.before(SyncSurfaceSet),
	)
	.add_systems(
		PostParseTree,
		end(|frame, took| frame.layout = took)
			.after(SurfaceLayoutSet)
			.before(PixelRenderSet),
	)
	.add_systems(
		PostUpdate,
		since_start(|frame, took| frame.main = took),
	);
	app.init_schedule(MainEnded).add_systems(
		MainEnded,
		since_start(|frame, took| {
			frame.main = took;
			frame.update = took;
		}),
	);
	app.world_mut()
		.resource_mut::<bevy::app::MainScheduleOrder>()
		.insert_after(Last, MainEnded);
	if let Some(render) = app.get_sub_app_mut(RenderApp) {
		render.insert_resource(clock).add_systems(
			Render,
			(
				since_start(|frame, took| frame.prepare = took - frame.main)
					.after(RenderSystems::PrepareBindGroups)
					.before(RenderSystems::Render),
				count_draws
					.after(RenderSystems::PrepareBindGroups)
					.before(RenderSystems::Render),
				since_start(|frame, took| frame.update = took)
					.after(RenderSystems::Cleanup),
			),
		);
	}
	app.add_systems(Startup, move |world: &mut World| {
		if let Some(adapter) = world.get_resource::<RenderAdapterInfo>() {
			cross_log!("{} on {}", adapter.name, adapter.driver_info);
		}
		open(world, cells, size, scale, on_image, painter, program)
			.unwrap();
	})
	.run();
}

/// Opens the surface, the session and the page with its view.
fn open(
	world: &mut World,
	cells: UVec2,
	size: UVec2,
	scale: f32,
	on_image: bool,
	painter: SurfacePainter,
	program: Program,
) -> Result {
	world.global_mut().get_or_init::<RuleSet>().extend_rules([
		Rule::class("bench")
			.with_value(style::properties::Height, Length::ViewportHeight(100.))
			.with_value(style::properties::OverflowYProp, Overflow::Hidden),
		Rule::new()
			.with_selector(Selector::state(View::ANY))
			.with_value(style::properties::Height, Length::Percent(100.)),
	]);
	let surface = world
		.spawn((
			PixelBuffer::new(size, PixelFormat::Bgra8888),
			PixelBuffer::metrics(scale),
			SurfaceRef::self_referential(),
			SurfaceCaller(Caller::Package),
		))
		.id();
	if on_image {
		let mut image = Image::new_target_texture(
			size.x,
			size.y,
			TextureFormat::Bgra8UnormSrgb,
			None,
		);
		image.asset_usage = RenderAssetUsages::RENDER_WORLD;
		let image = world.resource_mut::<Assets<Image>>().add(image);
		world.entity_mut(surface).insert((
			SurfacePresenter::default(),
			painter,
			RenderTarget::Image(image.into()),
		));
	} else if world.contains_resource::<WinitSettings>() {
		let mut window = Window {
			decorations: false,
			..default()
		};
		window.resolution.set_scale_factor_override(Some(scale));
		window.resolution.set_physical_resolution(size.x, size.y);
		world
			.entity_mut(surface)
			.insert((window, painter, SurfacePresenter::default()));
	}
	let (process, script) = ScriptedPty::new();
	let (session, _) = PtySession::spawn(
		world,
		Caller::Package,
		"script",
		PtySize::new(cells.x as u16, cells.y as u16)?,
		PtyLog::DEFAULT_BOUND,
		process,
	);
	world.flush();
	let key = world.get::<Subject>(session).unwrap().key.clone();
	let body = BsxParser::body(
		world,
		&format!(
			r#"<div class="bench"><PtyView {{View{{subject:"{key}"}}}}>gone</PtyView></div>"#
		),
	)?;
	let page = world.spawn(ChildOf(surface)).id();
	world.entity_mut(page).insert_template(body)?;
	world.insert_resource(Run {
		script,
		program,
		size: cells,
		session,
		surface,
		updates: 0,
		printed: 0,
		frames: Vec::new(),
	});
	OK
}
