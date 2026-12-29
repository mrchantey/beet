//! Two subjects for a test, one giving cells and one giving pixels.
use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "surface_input")]
use bevy::math::URect;
use bevy::math::UVec2;

/// A view of an [`EchoSubject`].
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(View)]
pub struct EchoView;

/// A view of a [`PatternSubject`].
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(View)]
pub struct PatternView;

impl ElementAttributes for EchoView {
	const ATTRIBUTES: &'static [&'static str] = View::ATTRIBUTES;
}
impl ElementAttributes for PatternView {
	const ATTRIBUTES: &'static [&'static str] = View::ATTRIBUTES;
}

/// A subject of cells, as large as it is offered, that types what it is sent
/// back as rows of its [`CellGrid`]: a key's text, `\t` and `\n` spelled, and
/// a paste whole.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(CellGrid = CellGrid::new(Self::SIZE))]
pub struct EchoSubject {
	/// What it was sent, in one line.
	pub typed: String,
}

impl EchoSubject {
	/// Its size before it is offered one.
	pub const SIZE: UVec2 = UVec2::new(12, 3);
}

/// A subject of pixels, always [`Self::SIZE`]: red across, green down, in a
/// blue frame, the pixel each press lands on turned white.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PixelFrame = Self::frame())]
pub struct PatternSubject;

impl PatternSubject {
	/// Its size in pixels.
	pub const SIZE: UVec2 = UVec2::new(40, 40);

	/// The pattern.
	pub fn frame() -> PixelFrame {
		let UVec2 {
			x: width,
			y: height,
		} = Self::SIZE;
		let pixels = (0..width * height)
			.flat_map(|index| {
				let (x, y) = (index % width, index / width);
				match x == 0 || y == 0 || x == width - 1 || y == height - 1 {
					true => [0, 0, 255, 255],
					false => [
						(x * 255 / width) as u8,
						(y * 255 / height) as u8,
						0,
						255,
					],
				}
			})
			.collect();
		PixelFrame::new(Self::SIZE, pixels).expect("four bytes a pixel")
	}
}

/// The two test subjects.
#[derive(Default)]
pub struct TestSubjectPlugin;

impl TestSubjectPlugin {
	/// Spawns an [`EchoSubject`] keyed `echo` and a [`PatternSubject`] keyed
	/// `pattern`, both owned by whoever runs the package.
	pub fn spawn(world: &mut World) -> [Entity; 2] {
		let subject = |key: &str| {
			(
				Subject::new(Rkey::parse(key).expect("a valid key")),
				SubjectOwner(Caller::Package),
			)
		};
		[
			world.spawn((EchoSubject::default(), subject("echo"))).id(),
			world.spawn((PatternSubject, subject("pattern"))).id(),
		]
	}
}

impl Plugin for TestSubjectPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<ViewPlugin>()
			.register_type::<EchoView>()
			.register_type::<PatternView>()
			.register_type::<EchoSubject>()
			.register_type::<PatternSubject>()
			.add_observer(end_test_subject)
			.add_systems(Update, draw_echo);
		#[cfg(feature = "keyboard")]
		app.add_observer(echo_input);
		#[cfg(feature = "surface_input")]
		app.add_observer(mark_press);
	}
}

/// Observer: a test subject ends as it is asked to.
fn end_test_subject(
	ev: On<EndSubject>,
	subjects: Query<(), Or<(With<EchoSubject>, With<PatternSubject>)>>,
	mut commands: Commands,
) {
	if subjects.contains(ev.subject) {
		commands.entity(ev.subject).try_despawn();
	}
}

/// Observer: an echo types what it is sent.
#[cfg(feature = "keyboard")]
fn echo_input(ev: On<SubjectInput>, mut echoes: Query<&mut EchoSubject>) {
	let Ok(mut echo) = echoes.get_mut(ev.subject) else {
		return;
	};
	match &ev.input {
		SubjectInputKind::Key(key) if key.state.is_pressed() => {
			let text = key.text.as_deref().unwrap_or_default();
			for ch in text.chars() {
				match ch {
					'\t' => echo.typed.push_str("\\t"),
					'\n' | '\r' => echo.typed.push_str("\\n"),
					ch => echo.typed.push(ch),
				}
			}
		}
		SubjectInputKind::Paste(text) => echo.typed.push_str(text),
		_ => {}
	}
}

/// Observer: a pattern marks where it is pressed.
#[cfg(feature = "surface_input")]
fn mark_press(
	ev: On<SubjectInput>,
	mut patterns: Query<&mut PixelFrame>,
) -> Result {
	let SubjectInputKind::Pointer(PointerInput {
		position,
		kind: PointerInputKind::Pressed(_),
		..
	}) = ev.input
	else {
		return OK;
	};
	let Ok(mut frame) = patterns.get_mut(ev.subject) else {
		return OK;
	};
	let position = position.as_uvec2();
	frame.copy_from(
		URect::from_corners(position, position + UVec2::ONE),
		&[255; 4],
	)
}

/// System: an echo wraps what it was sent into a grid of the size offered.
fn draw_echo(
	mut echoes: Query<
		(&EchoSubject, Option<&OfferedSize>, &mut CellGrid),
		Or<(Changed<EchoSubject>, Changed<OfferedSize>)>,
	>,
) {
	for (echo, offered, mut grid) in echoes.iter_mut() {
		let size = offered
			.map(|offered| offered.0)
			.unwrap_or(EchoSubject::SIZE);
		*grid = CellGrid::new(size);
		let mut cursor = UVec2::ZERO;
		for ch in echo.typed.chars() {
			if ch == '\n' || cursor.x == size.x {
				cursor = UVec2::new(0, cursor.y + 1);
			}
			if ch != '\n' {
				grid.buffer_mut().set(cursor, Cell {
					symbol: Some(SmolStr::from_iter([ch])),
					..Cell::BLANK
				});
				cursor.x += 1;
			}
		}
		grid.set_cursor(Some(cursor).filter(|cursor| cursor.cmplt(size).all()));
	}
}
