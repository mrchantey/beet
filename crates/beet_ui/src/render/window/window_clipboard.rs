use super::*;
use crate::input::SurfaceModifiers;
use crate::input::message_ext;
use crate::input::paste_inputs;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::clipboard::Clipboard as DesktopClipboard;
use bevy::clipboard::ClipboardError;
use bevy::ecs::message::MessageCursor;
use bevy::input::ButtonState;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;
use bevy::window::Window;

/// System: a paste asked for in a window, or on a surface presented in one,
/// arrives as the paste a terminal writes, one key holding the desktop
/// clipboard's text, in its place among the keys around it.
///
/// `Ctrl+V`, a mac's `Cmd+V`, pastes into the page, and is still the page's
/// chord. While a focused [`View`] holds the lease it is the subject's own key,
/// so there `Ctrl+Shift+V` pastes, as in any terminal, or a keyboard's own paste
/// key. A clipboard holding no text pastes nothing.
pub(super) fn paste_into_windows(
	mut keys: ResMut<Messages<KeyboardInput>>,
	mut cursor: Local<MessageCursor<KeyboardInput>>,
	mut modifiers: Local<SurfaceModifiers>,
	mut clipboard: ResMut<DesktopClipboard>,
	desktop: Query<(), Or<(With<Window>, With<SurfacePresenter>)>>,
	views: Query<Entity, (With<LeaseHolderOf>, With<Focus>)>,
	surfaces: SurfaceQuery,
	entities: Query<Entity>,
) -> Result {
	modifiers.retain_open(&entities);
	let unread = message_ext::unread(&keys, &mut cursor);
	let mut stream = Vec::with_capacity(unread.len());
	for key in unread.iter().cloned() {
		modifiers.track(&key);
		let window = key.window;
		let held = modifiers.chord(window);
		let is_view_key = || {
			views.iter().any(|view| surfaces.matches(view, window))
				&& !held.contains(Modifiers::SHIFT)
		};
		let is_paste = key.state == ButtonState::Pressed
			&& desktop.contains(window)
			&& match key.key_code {
				KeyCode::Paste => key.text.is_none(),
				KeyCode::KeyV => {
					held.contains(Modifiers::CTRL)
						&& !held.contains(Modifiers::ALT)
						&& !is_view_key()
				}
				_ => false,
			};
		if !is_paste {
			stream.push(key);
			continue;
		}
		// the chord stays the page's, but one with shift is this paste alone
		if key.key_code == KeyCode::KeyV && !held.contains(Modifiers::SHIFT) {
			stream.push(key);
		}
		match clipboard.fetch_text().poll_result() {
			Some(Ok(text)) => {
				let text = text.replace("\r\n", "\n").replace('\r', "\n");
				stream.extend(paste_inputs(&text, window));
			}
			// it holds nothing, or a picture
			None
			| Some(Err(
				ClipboardError::ContentNotAvailable
				| ClipboardError::ConversionFailure,
			)) => {}
			Some(Err(err)) => return Err(err.into()),
		}
	}
	message_ext::replace(&mut keys, &mut cursor, &unread, stream);
	OK
}
