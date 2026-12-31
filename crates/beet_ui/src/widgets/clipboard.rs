//! [`Clipboard`]: text copied to the clipboard of whoever a surface is shown
//! to.
#[cfg(any(feature = "tui", feature = "window", target_arch = "wasm32"))]
use crate::prelude::*;
use beet_core::prelude::*;

/// The clipboard of whoever a surface is shown to: a terminal's client, over
/// ssh too, by an OSC-52 escape ([`CopyToClipboard`](crate::prelude::CopyToClipboard)),
/// the desktop's for a window or a plane in a window's scene, and a browser
/// tab's own. A board's display has none. Each copy is confirmed by a toast on the
/// surface.
pub struct Clipboard;

impl Clipboard {
	/// The toast confirming a copy.
	pub const COPIED: &'static str = "Copied to clipboard";

	/// Copy `text` to the clipboard of whoever `surface` is shown to,
	/// refused by name where nothing shown there holds one.
	pub fn copy(
		commands: &mut Commands,
		surface: Entity,
		text: impl Into<SmolStr>,
	) {
		let text = text.into();
		commands.queue(move |world: &mut World| -> Result {
			#[cfg(feature = "tui")]
			if world.get::<Terminal>(surface).is_some() {
				world.write_message(CopyToClipboard {
					surface,
					content: text,
				});
				return OK;
			}
			#[cfg(feature = "window")]
			if Self::is_on_desktop(world, surface) {
				world
					.resource_mut::<bevy::clipboard::Clipboard>()
					.set_text(text.as_str())?;
				Toast::show(&mut world.commands(), surface, Self::COPIED);
				return OK;
			}
			Self::copy_in_browser(world, surface, text)
		});
	}

	/// [`copy`](Self::copy) where `surface` has a clipboard and nothing where
	/// it has none, for what a gesture copies unasked, ie a selection let go
	/// of.
	pub fn copy_if_any(
		commands: &mut Commands,
		surface: Entity,
		text: impl Into<SmolStr>,
	) {
		let text = text.into();
		commands.queue(move |world: &mut World| {
			if Self::is_any(world, surface) {
				Self::copy(&mut world.commands(), surface, text);
			}
		});
	}

	/// Whether `surface` has a clipboard.
	fn is_any(world: &World, surface: Entity) -> bool {
		#[cfg(feature = "tui")]
		if world.get::<Terminal>(surface).is_some() {
			return true;
		}
		#[cfg(feature = "window")]
		if Self::is_on_desktop(world, surface) {
			return true;
		}
		let _ = (world, surface);
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				WebClipboard::is_supported()
			} else {
				false
			}
		}
	}

	/// Whether `surface` is a window or a plane in a window's scene, whose
	/// clipboard is the desktop's.
	#[cfg(feature = "window")]
	fn is_on_desktop(world: &World, surface: Entity) -> bool {
		// one closed since is on none
		world.get_entity(surface).is_ok_and(|surface| {
			#[cfg(feature = "plane")]
			if surface.contains::<SurfacePlane>() {
				return true;
			}
			surface.contains::<bevy::window::Window>()
		})
	}

	/// Write `text` to the browser's clipboard, then confirm it on
	/// `surface`.
	#[cfg(target_arch = "wasm32")]
	fn copy_in_browser(
		world: &mut World,
		surface: Entity,
		text: SmolStr,
	) -> Result {
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			WebClipboard::write_text(&text).await?;
			world
				.with(move |world: &mut World| {
					Toast::show(&mut world.commands(), surface, Self::COPIED)
				})
				.await;
			OK
		});
		OK
	}

	/// No browser holds a clipboard here.
	#[cfg(not(target_arch = "wasm32"))]
	fn copy_in_browser(
		_world: &mut World,
		surface: Entity,
		_text: SmolStr,
	) -> Result {
		bevybail!("the surface {surface} has no clipboard to copy to")
	}
}
