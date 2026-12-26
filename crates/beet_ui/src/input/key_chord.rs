//! [`KeyChord`]: a key pressed with a modifier held, ie ctrl+z, the one
//! event both surfaces raise for a shortcut.
use beet_core::prelude::*;

/// A key pressed with ctrl, alt or meta held, ie ctrl+z, triggered on the
/// entity input reaches: the focused element on a terminal, else the page
/// its surface shows, and the event's target in a browser. It bubbles up
/// `ChildOf`, so an ancestor acts on a chord pressed anywhere within it, and
/// a shortcut serving a whole tool, ie a scene editor's undo, observes it
/// globally and acts on a chord whose target shares its surface.
///
/// A browser's meta key, command on a mac, is its ctrl, so one binding
/// serves both. A terminal sends ctrl+shift+z as ctrl+z, so a binding with
/// shift keeps one without it beside it, ie ctrl+y beside ctrl+shift+z.
///
/// A browser runs its own action for a chord, ie a text input's undo, before
/// the world hears it, so an element claims the chords it serves with
/// [`KeyChord::CLAIMS`], whose native action is then prevented for a chord
/// pressed anywhere within it.
///
/// ```
/// # use beet_ui::prelude::*;
/// # use beet_core::prelude::*;
/// let chord = KeyChord::new("Z", Modifiers::CTRL | Modifiers::SHIFT)(Entity::PLACEHOLDER);
/// chord.is("ctrl+shift+z").xpect_true();
/// chord.is("ctrl+z").xpect_false();
/// chord.claimed_by("ctrl+z ctrl+shift+z").xpect_true();
/// ```
#[derive(Debug, Clone, EntityEvent)]
#[entity_event(propagate, auto_propagate)]
pub struct KeyChord {
	/// The entity this event is targeting.
	#[event_target]
	pub target: Entity,
	/// The key pressed, lowercase, ie `z`.
	pub key: SmolStr,
	/// The modifiers held.
	pub modifiers: Modifiers,
}

bitflags::bitflags! {
	/// The modifier keys a [`KeyChord`] holds.
	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
	pub struct Modifiers: u8 {
		/// Control, or meta, command on a mac.
		const CTRL = 1;
		/// Shift.
		const SHIFT = 1 << 1;
		/// Alt, option on a mac.
		const ALT = 1 << 2;
	}
}

impl Modifiers {
	/// Whether a character pressed with these held is text. Ctrl and alt make a
	/// chord of it, but where a platform types with them: a mac's option, and
	/// the ctrl and alt Windows reports for an AltGr.
	pub fn types_text(self) -> bool {
		match (self.contains(Self::CTRL), self.contains(Self::ALT)) {
			(false, false) => true,
			(true, false) => false,
			(false, true) => cfg!(target_os = "macos"),
			(true, true) => cfg!(target_os = "windows"),
		}
	}
}

impl KeyChord {
	/// The attribute an element claims chords by, each spelled as
	/// [`Self::is`] reads, separated by spaces, ie
	/// `data-key-chords="ctrl+z ctrl+y"`.
	pub const CLAIMS: &'static str = "data-key-chords";

	/// The chord of `key` with `modifiers` held, its target deferred.
	pub fn new(
		key: impl AsRef<str>,
		modifiers: Modifiers,
	) -> impl FnOnce(Entity) -> Self {
		let key = SmolStr::new(key.as_ref().to_lowercase());
		move |target| Self {
			target,
			key,
			modifiers,
		}
	}

	/// Whether this is the chord `chord` spells, its modifiers then its key
	/// joined by `+`, ie `ctrl+shift+z`, every modifier held named and no
	/// other.
	pub fn is(&self, chord: &str) -> bool {
		let mut parts = chord.split('+').collect::<Vec<_>>();
		let Some(key) = parts.pop() else {
			return false;
		};
		let modifiers =
			parts
				.into_iter()
				.fold(Some(Modifiers::empty()), |held, part| {
					let modifier = match part {
						"ctrl" => Modifiers::CTRL,
						"shift" => Modifiers::SHIFT,
						"alt" => Modifiers::ALT,
						_ => return None,
					};
					held.map(|held| held | modifier)
				});
		modifiers == Some(self.modifiers) && self.key.eq_ignore_ascii_case(key)
	}

	/// Whether `claims`, the value of a [`Self::CLAIMS`] attribute, names
	/// this chord.
	pub fn claimed_by(&self, claims: &str) -> bool {
		claims.split_whitespace().any(|chord| self.is(chord))
	}
}
