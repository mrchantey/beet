//! [`SurfaceDriver`], what a test does at a surface from beside the runtime's
//! own loop.
use crate::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseButton;
use bevy::render::view::screenshot::Screenshot;
use bevy::window::WindowEvent;

/// Whoever is at `surface`, working it by the messages a window writes and
/// reading what comes of each.
pub struct SurfaceDriver {
	pub world: AsyncWorld,
	pub surface: Entity,
}

impl SurfaceDriver {
	/// Runs `app` until `drive` is done, answering what it did.
	///
	/// The app is without `beet_runtime_plugin`, whose `AppExitPlugin` would end
	/// the process before anything is asserted.
	pub fn run<Out, Fut>(
		mut app: App,
		drive: impl 'static + Send + Sync + FnOnce(AsyncWorld) -> Fut,
	) -> Out
	where
		Out: 'static + Send + Sync + Clone,
		Fut: 'static + Send + Future<Output = Result<Out>>,
	{
		let outcome = Store::<Option<Result<Out, String>>>::default();
		let mut drive = Some(drive);
		app.add_systems(Startup, move |world: &mut World| {
			let drive = drive.take().unwrap();
			world.run_async(async move |world: AsyncWorld| {
				let out = drive(world.clone()).await;
				outcome.set(Some(out.map_err(|err| err.to_string())));
				world.write_message(AppExit::Success).await;
			});
		})
		.run();
		outcome.get().unwrap().unwrap()
	}

	/// At the surface `find` answers, once it does.
	pub async fn new(
		world: AsyncWorld,
		find: impl 'static + Send + Clone + Fn(&mut World) -> Option<Entity>,
	) -> Result<Self> {
		let surface = Self::read(&world, "showed a page", find).await?;
		Self { world, surface }.xok()
	}

	/// Reads the world until `func` answers.
	pub async fn until<Out: 'static + Send + Sync>(
		&self,
		waiting: &str,
		func: impl 'static + Send + Clone + Fn(&mut World) -> Option<Out>,
	) -> Result<Out> {
		Self::read(&self.world, waiting, func).await
	}

	async fn read<Out: 'static + Send + Sync>(
		world: &AsyncWorld,
		waiting: &str,
		func: impl 'static + Send + Clone + Fn(&mut World) -> Option<Out>,
	) -> Result<Out> {
		async_ext::timeout(Duration::from_secs(20), async {
			loop {
				if let Some(out) = world.with(func.clone()).await {
					return out;
				}
				time_ext::sleep_millis(10).await;
			}
		})
		.await
		.map_err(|_| bevyhow!("the page never {waiting}"))
	}

	/// Writes what a window's own events would, waking its loop as they do.
	pub async fn input(
		&self,
		func: impl 'static + Send + FnOnce(&mut World, Entity),
	) {
		let surface = self.surface;
		self.world
			.with(move |world: &mut World| {
				func(world, surface);
				world.resource::<FrameWaker>().wake();
			})
			.await;
	}

	/// Moves the pointer to `position`, in the surface's logical pixels.
	pub async fn point(&self, position: Vec2) {
		self.input(move |world, surface| {
			world.with_state::<PointerWriter, _>(|mut writer| {
				writer.moved(surface, position);
			});
		})
		.await;
	}

	/// Clicks where the pointer is, until what is there has the focus.
	pub async fn click_to_focus(&self) -> Result {
		self.input(|world, surface| {
			world.with_state::<PointerWriter, _>(|mut writer| {
				for state in [ButtonState::Pressed, ButtonState::Released] {
					writer.button(surface, MouseButton::Left, state);
				}
			});
		})
		.await;
		self.until("focused its field", |world| {
			world.query_filtered::<(), With<Focus>>().iter(world).next()
		})
		.await
	}

	/// Types `letter`, answering the focused field once it holds it.
	pub async fn type_letter(
		&self,
		key_code: KeyCode,
		letter: &'static str,
	) -> Result<String> {
		self.input(move |world, surface| {
			for state in [ButtonState::Pressed, ButtonState::Released] {
				Self::write_key(
					world,
					surface,
					key_code,
					Key::Character(letter.into()),
					state,
				);
			}
		})
		.await;
		self.field_with("took a key", letter).await
	}

	/// Copies `text` from the page on `source` and pastes it by its chord,
	/// let go of a frame after it is pressed, answering the focused field once
	/// it holds the text.
	pub async fn copy_and_paste(
		&self,
		source: Entity,
		text: &'static str,
	) -> Result<String> {
		let chord = |state: ButtonState| {
			move |world: &mut World, surface: Entity| {
				for (key_code, key) in [
					(KeyCode::ControlLeft, Key::Control),
					(KeyCode::KeyV, Key::Character("v".into())),
				] {
					Self::write_key(world, surface, key_code, key, state);
				}
			}
		};
		self.input(move |world, surface| {
			Clipboard::copy_if_any(&mut world.commands(), source, text);
			world.flush();
			chord(ButtonState::Pressed)(world, surface);
		})
		.await;
		self.input(chord(ButtonState::Released)).await;
		self.field_with("pasted", text).await
	}

	/// The focused field, once it holds `text`.
	async fn field_with(
		&self,
		waiting: &str,
		text: &'static str,
	) -> Result<String> {
		self.until(waiting, move |world| {
			world
				.query_filtered::<&Value, With<Focus>>()
				.iter(world)
				.map(|value| value.to_string())
				.find(|value| value.contains(text))
		})
		.await
	}

	/// Writes an edge of a key as an event loop does, in both of the streams it
	/// comes in, a character typing itself.
	fn write_key(
		world: &mut World,
		window: Entity,
		key_code: KeyCode,
		logical_key: Key,
		state: ButtonState,
	) {
		let text = match (&logical_key, state) {
			(Key::Character(text), ButtonState::Pressed) => Some(text.clone()),
			_ => None,
		};
		let key = KeyboardInput {
			key_code,
			logical_key,
			state,
			text,
			repeat: false,
			window,
		};
		world.write_message(WindowEvent::from(key.clone()));
		world.write_message(key);
	}

	/// The pixels of `screenshot`, in rgba.
	pub async fn capture(&self, screenshot: Screenshot) -> Result<Vec<u8>> {
		let captured = Store::<Option<Store<Option<Vec<u8>>>>>::default();
		self.input(move |world, _| {
			captured.set(Some(ImageScreen::capture(
				&mut world.commands(),
				screenshot,
			)));
			world.flush();
		})
		.await;
		self.until("took a screenshot", move |_| captured.get()?.get())
			.await
	}
}
