//! [`SubjectInput`], what a view hands its subject of its user's input.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;
#[cfg(feature = "surface_input")]
use bevy::input::mouse::MouseButton;
#[cfg(feature = "surface_input")]
use bevy::input::mouse::MouseScrollUnit;
#[cfg(feature = "surface_input")]
use bevy::math::Vec2;

/// Input for a [`Subject`], triggered on it by the focused view holding its
/// lease, in the order it came. Its runtime observes this on the subject.
#[derive(Debug, Clone, PartialEq, EntityEvent)]
pub struct SubjectInput {
	/// The subject.
	#[event_target]
	pub subject: Entity,
	/// The view it came through.
	pub view: Entity,
	/// What was input.
	pub input: SubjectInputKind,
}

impl SubjectInput {
	/// The `input` of `view`, its subject deferred.
	pub fn new(
		view: Entity,
		input: SubjectInputKind,
	) -> impl FnOnce(Entity) -> Self {
		move |subject| Self {
			subject,
			view,
			input,
		}
	}
}

/// The pointer over a [`View`] taking none of it for its subject, ie one
/// watching, triggered on the view for what it does with no lease: scroll
/// through its subject or select what it shows.
///
/// A press, with every move and the release after it, wherever the drag
/// leads, is the page's too. A wheel the view has room for is the view's
/// alone ([`ViewScrollRoom`]), and any other the page's alone.
#[cfg(feature = "surface_input")]
#[derive(Debug, Clone, Copy, PartialEq, EntityEvent)]
pub struct ViewPointer {
	/// The view.
	#[event_target]
	pub view: Entity,
	/// What the pointer did, in the coordinates of what the view shows.
	pub input: PointerInput,
}

/// One input of a [`SubjectInput`].
#[derive(Debug, Clone, PartialEq)]
pub enum SubjectInputKind {
	/// A key pressed, repeated or released.
	Key(KeyInput),
	/// Text pasted, its lines ended by `\n`.
	Paste(String),
	/// The pointer, over the subject or on a drag that began on it.
	#[cfg(feature = "surface_input")]
	Pointer(PointerInput),
}

/// An edge of a key. Every press a subject is told of is followed by its
/// release, whatever takes the view's focus or its lease between.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyInput {
	/// The physical key.
	pub key_code: KeyCode,
	/// What the key means in the user's layout.
	pub logical_key: Key,
	/// The text it types, if any.
	pub text: Option<SmolStr>,
	/// Pressed or released.
	pub state: ButtonState,
	/// Whether this press repeats a key held down.
	pub repeat: bool,
	/// The modifiers held, a super key none of them.
	pub modifiers: Modifiers,
}

impl KeyInput {
	/// The edge `key` is, `modifiers` held.
	pub(super) fn new(key: &KeyboardInput, modifiers: Modifiers) -> Self {
		Self {
			key_code: key.key_code,
			logical_key: key.logical_key.clone(),
			text: key.text.clone().map(|text| text.as_str().into()),
			state: key.state,
			repeat: key.repeat,
			modifiers,
		}
	}
}

/// What the pointer did, in the subject's own coordinates.
#[cfg(feature = "surface_input")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerInput {
	/// The place from the subject's top left, in its cells or its pixels, off
	/// its edges where a drag left them.
	pub position: Vec2,
	/// The modifiers held.
	pub modifiers: Modifiers,
	/// What it did there.
	pub kind: PointerInputKind,
}

/// What a [`PointerInput`] did.
#[cfg(feature = "surface_input")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerInputKind {
	/// It moved there.
	Moved,
	/// It is on the subject no longer, or its view takes no more input, told
	/// once with where it last was.
	Left,
	/// A button was pressed.
	Pressed(MouseButton),
	/// A button was released.
	Released(MouseButton),
	/// The wheel turned by `delta`, positive toward the top and the right.
	Scrolled {
		/// What `delta` counts: a wheel's notches, or where it says its
		/// pixels, as a trackpad does, the subject's cells or pixels they
		/// cross.
		unit: MouseScrollUnit,
		/// How far, across and down.
		delta: Vec2,
	},
}
