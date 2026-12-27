//! [`TwoSurfaces`]: the bench every kind of view is tested on.
use crate::prelude::*;
use crate::render::test_host::TestHost;
use crate::style::material::MaterialStylePlugin;
use beet_core::prelude::*;

/// One world with a terminal and a panel of pixels, each a surface of its own
/// with whoever runs the package at it.
pub(crate) struct TwoSurfaces {
	pub host: TestHost,
	/// The panel.
	pub panel: Entity,
}

impl TwoSurfaces {
	/// A terminal and a panel of these sizes, in cells and in pixels.
	pub fn new(terminal: UVec2, panel: UVec2) -> Self {
		let mut host = TestHost::sized(terminal);
		host.app
			.install_types::<(PixelPlugin, MaterialStylePlugin)>();
		let world = host.app.world_mut();
		world
			.entity_mut(host.host)
			.insert(SurfaceCaller(Caller::Package));
		let panel = world
			.spawn((
				PixelBuffer::new(panel, PixelFormat::Rgb888),
				crate::prelude::Pointer::default(),
				Keyboard,
				SurfaceRef::self_referential(),
				SurfaceCaller(Caller::Package),
			))
			.id();
		Self { host, panel }
	}

	/// The panel as a picture.
	pub fn picture(&mut self) -> Raster { self.picture_of(self.panel) }
}

impl SurfaceBench for TwoSurfaces {
	fn app(&mut self) -> &mut App { &mut self.host.app }
}
