//! [`SurfaceKey`]: each key pressed on a surface, beside the modifiers held with
//! it.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;

/// A key pressed on a surface, a held key's repeats among them, beside the
/// [`Modifiers`] held there as it came, a modifier's own press beside itself.
///
/// The one way a page's keys are read where a modifier matters: a window's ctrl
/// is pressed frames before its `z` and a terminal's bridge brackets the key
/// with it in one frame. It is read in [`Update`], and what a [`View`] took for
/// its subject is never one.
///
/// ```
/// # use beet_ui::prelude::*;
/// # use beet_core::prelude::*;
/// fn print_chords(mut keys: MessageReader<SurfaceKey>) {
/// 	for SurfaceKey { key, modifiers } in keys.read() {
/// 		if modifiers.contains(Modifiers::CTRL) {
/// 			info!("ctrl and {:?} on {}", key.key_code, key.window);
/// 		}
/// 	}
/// }
/// ```
#[derive(Debug, Clone, Message)]
pub struct SurfaceKey {
	/// The key pressed, its `window` the surface.
	pub key: KeyboardInput,
	/// The modifiers held with it, a mac's command its ctrl.
	pub modifiers: Modifiers,
}

/// Writes each [`SurfaceKey`] from bevy's [`KeyboardInput`], installed by
/// whatever reads them.
#[derive(Default)]
pub struct SurfaceKeyPlugin;

/// [`PreUpdate`] set of each surface's driver, ie the terminal's bridge, a
/// window or a machine's own keyboard and pointer, writing what they did as
/// bevy's messages. Everything reading those runs after it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct DriverInputSet;

/// [`PreUpdate`] set keeping each surface's keys to the turn they act in,
/// before anything reads them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
struct TakeTurnsSet;

/// [`PreUpdate`] set writing each [`SurfaceKey`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
struct WriteKeysSet;

impl Plugin for SurfaceKeyPlugin {
	fn build(&self, app: &mut App) {
		app.add_message::<KeyboardInput>()
			.add_message::<SurfaceKey>()
			.init_resource::<SurfaceModifiers>()
			.add_message::<RequestFrame>()
			.add_systems(First, SurfaceModifiers::forget_closed)
			.configure_sets(
				PreUpdate,
				(
					DriverInputSet,
					TakeTurnsSet
						.after(ResolveClaimsSet)
						.before(bevy::input::InputSystems),
					WriteKeysSet,
				)
					.chain(),
			)
			.add_systems(
				PreUpdate,
				(
					super::keyboard::take_turns.in_set(TakeTurnsSet),
					SurfaceKey::write.in_set(WriteKeysSet),
				),
			);
		// once a view has taken what is its subject's
		#[cfg(feature = "views")]
		app.configure_sets(
			PreUpdate,
			crate::view::ViewInputSet
				.after(TakeTurnsSet)
				.before(WriteKeysSet),
		);
	}
}

impl SurfaceKey {
	/// System: pairs each press with what is held on its surface.
	fn write(
		mut inputs: MessageReader<KeyboardInput>,
		mut modifiers: ResMut<SurfaceModifiers>,
		mut keys: MessageWriter<Self>,
	) {
		for key in inputs.read() {
			modifiers.track(key);
			if key.state == ButtonState::Pressed {
				keys.write(Self {
					key: key.clone(),
					modifiers: modifiers.chord(key.window),
				});
			}
		}
	}
}

/// The modifiers held on each surface, kept across frames since a window's
/// ctrl is pressed frames before its `z`. Whatever takes a key out of its
/// surface's stream tracks it here, so what reads the next one still knows
/// what is held.
#[derive(Debug, Default, Resource)]
pub(crate) struct SurfaceModifiers(HashMap<Entity, HeldModifiers>);

/// What is held on one surface.
#[derive(Debug, Default, Clone, Copy)]
struct HeldModifiers {
	modifiers: Modifiers,
	/// A mac's command, which a chord reads as ctrl.
	command: bool,
}

impl SurfaceModifiers {
	/// Whether `key` is a modifier, a super key among them.
	pub fn is_modifier(key: &KeyboardInput) -> bool {
		matches!(key.key_code, KeyCode::SuperLeft | KeyCode::SuperRight)
			|| modifier_named(key.key_code).is_some()
	}

	/// Tracks `key` where it is a modifier, answering whether it is one.
	pub fn track(&mut self, key: &KeyboardInput) -> bool {
		let held = self.0.entry(key.window).or_default();
		// AltGr chooses a character, which the key pressed with it then types
		let pressed = key.state == ButtonState::Pressed
			&& key.logical_key != Key::AltGraph;
		match key.key_code {
			KeyCode::SuperLeft | KeyCode::SuperRight => held.command = pressed,
			code => match modifier_named(code) {
				Some(modifier) => held.modifiers.set(modifier, pressed),
				None => return false,
			},
		}
		true
	}

	/// The modifiers held on `surface`, a super key none of them.
	pub fn held(&self, surface: Entity) -> Modifiers {
		self.0
			.get(&surface)
			.map(|held| held.modifiers)
			.unwrap_or_default()
	}

	/// The modifiers a chord on `surface` is pressed with.
	pub fn chord(&self, surface: Entity) -> Modifiers {
		let command = self.0.get(&surface).is_some_and(|held| held.command);
		match command {
			true => self.held(surface) | Modifiers::CTRL,
			false => self.held(surface),
		}
	}

	/// System: forgets what was held on a surface that closed.
	fn forget_closed(mut modifiers: ResMut<Self>, entities: Query<Entity>) {
		modifiers.retain_open(&entities);
	}

	/// Forgets what was held on any surface not among `entities`.
	pub fn retain_open(&mut self, entities: &Query<Entity>) {
		self.0.retain(|surface, _| entities.contains(*surface));
	}
}

/// The modifier the key `code` holds while it is down, either side alike.
fn modifier_named(code: KeyCode) -> Option<Modifiers> {
	match code {
		KeyCode::ControlLeft | KeyCode::ControlRight => Some(Modifiers::CTRL),
		KeyCode::ShiftLeft | KeyCode::ShiftRight => Some(Modifiers::SHIFT),
		KeyCode::AltLeft | KeyCode::AltRight => Some(Modifiers::ALT),
		_ => None,
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// AltGr chooses the character of the key pressed with it, which types
	/// as itself, where Alt is a modifier of it.
	#[beet_core::test]
	fn altgr_is_no_alt() {
		for (logical_key, is_held) in [(Key::Alt, true), (Key::AltGraph, false)]
		{
			let mut modifiers = SurfaceModifiers::default();
			let window = Entity::PLACEHOLDER;
			modifiers
				.track(&KeyboardInput {
					key_code: KeyCode::AltRight,
					logical_key,
					state: ButtonState::Pressed,
					text: None,
					repeat: false,
					window,
				})
				.xpect_true();
			modifiers
				.held(window)
				.contains(Modifiers::ALT)
				.xpect_eq(is_held);
		}
	}
}
