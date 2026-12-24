use beet_core::prelude::*;

/// Configuration options for PDF export.
#[derive(Debug, Clone)]
pub struct PdfOptions {
	/// Whether to include background graphics.
	pub background: bool,
	/// Page margins in cm.
	pub margin: PdfMargin,
	/// Page orientation.
	pub orientation: PdfOrientation,
	/// Page size in cm.
	pub page_size: PdfPageSize,
	/// Scale factor for content (0.1 to 2.0).
	pub scale: f64,
	/// Whether to shrink content to fit page.
	pub shrink_to_fit: bool,
	/// Specific page ranges to include (e.g., ["1-3", "5"]).
	pub page_ranges: Vec<String>,
}

impl Default for PdfOptions {
	fn default() -> Self {
		Self {
			background: true,
			margin: default(),
			orientation: PdfOrientation::Portrait,
			page_size: PdfPageSize::a4(),
			scale: 1.0,
			page_ranges: Vec::new(),
			shrink_to_fit: true,
		}
	}
}

/// Page margins for PDF export (in cm).
#[derive(Debug, Clone)]
pub struct PdfMargin {
	/// Top margin in cm.
	pub top: f64,
	/// Bottom margin in cm.
	pub bottom: f64,
	/// Left margin in cm.
	pub left: f64,
	/// Right margin in cm.
	pub right: f64,
}

impl Default for PdfMargin {
	fn default() -> Self {
		Self {
			top: 1.0,
			bottom: 1.0,
			left: 1.0,
			right: 1.0,
		}
	}
}

impl PdfMargin {
	/// No margins (0 cm).
	pub fn none() -> Self {
		Self {
			top: 0.0,
			bottom: 0.0,
			left: 0.0,
			right: 0.0,
		}
	}
}

/// Page orientation for PDF export.
#[derive(Debug, Clone)]
pub enum PdfOrientation {
	/// Portrait orientation (taller than wide).
	Portrait,
	/// Landscape orientation (wider than tall).
	Landscape,
}

/// Page size for PDF export (in cm).
#[derive(Debug, Clone)]
pub struct PdfPageSize {
	/// Page width in cm.
	pub width: f64,
	/// Page height in cm.
	pub height: f64,
}

impl PdfPageSize {
	/// A4 page size (21.0 x 29.7 cm).
	pub fn a4() -> Self {
		Self {
			width: 21.0,
			height: 29.7,
		}
	}

	/// Letter page size (21.59 x 27.94 cm).
	pub fn letter() -> Self {
		Self {
			width: 21.59,
			height: 27.94,
		}
	}

	/// Legal page size (21.59 x 35.56 cm).
	pub fn legal() -> Self {
		Self {
			width: 21.59,
			height: 35.56,
		}
	}

	/// Custom page size.
	pub fn custom(width: f64, height: f64) -> Self { Self { width, height } }
}
