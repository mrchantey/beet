use beet_core::prelude::*;
use bevy::math::Rect;

/// Configuration options for screenshot capture. Always png, which
/// every browser writes.
#[derive(Debug, Default, Clone)]
pub struct ScreenshotOptions {
	/// The capture origin.
	pub origin: ScreenshotOrigin,
	/// An optional clip rectangle, in css px relative to [`Self::origin`].
	pub clip: Option<Rect>,
}

impl ScreenshotOptions {
	/// Capture the full document rather than the viewport.
	pub fn full_page() -> Self {
		Self {
			origin: ScreenshotOrigin::Document,
			..default()
		}
	}
}

/// The coordinate space and extent of a capture.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ScreenshotOrigin {
	/// Capture the visible viewport.
	#[default]
	Viewport,
	/// Capture the full document.
	Document,
}
