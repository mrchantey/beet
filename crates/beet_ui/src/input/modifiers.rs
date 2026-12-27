//! [`Modifiers`], the keys held to change what another means.
bitflags::bitflags! {
	/// The modifier keys held with another key.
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
	/// command of it, but where a platform types with them: a mac's option, and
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
