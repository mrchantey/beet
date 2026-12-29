//! [`SurfaceCosts`], what a surface's last frame cost, stage by stage.
use beet_core::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;

/// What the frame now being made has cost, shared by the world that paints it
/// and the one that uploads it. Measured only where a runtime inserts it.
#[derive(Debug, Default, Clone, Resource)]
pub struct SurfaceCosts(Arc<Mutex<FrameCosts>>);

/// One frame's costs.
#[derive(Debug, Default, Clone)]
pub struct FrameCosts {
	/// Listing what the frame paints.
	pub list: Duration,
	/// Finding what of it changed.
	pub damage: Duration,
	/// Painting that into the frame's bytes.
	pub raster: Duration,
	/// Handing the renderer the bytes that changed.
	pub upload: Duration,
	/// How many primitives were listed.
	pub primitives: usize,
	/// How many rectangles changed.
	pub regions: usize,
	/// How many bytes were uploaded.
	pub bytes: usize,
}

impl SurfaceCosts {
	/// Adds to the frame's costs.
	pub fn add(&self, func: impl FnOnce(&mut FrameCosts)) {
		func(&mut self.0.lock().unwrap());
	}

	/// The frame's costs, the next beginning at none.
	pub fn take(&self) -> FrameCosts {
		core::mem::take(&mut self.0.lock().unwrap())
	}
}
