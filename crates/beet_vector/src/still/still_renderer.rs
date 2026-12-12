//! [`StillRenderer`], a picture in a world drawn at an instant of its
//! timeline.
use crate::prelude::*;
use alloc::sync::Arc;
use core::time::Duration;

/// Draws one picture of a world, an outermost `<svg>` such as a
/// [`ShapeView`], as a still at any instant of its timeline: the timeline's
/// values at that instant written into the scene ([`TimelineSampler::apply`]),
/// the tree synced, then the picture written as a rasterizer reads it
/// ([`SvgRasterMarkup`], its tones resolved from the scope) and drawn by
/// [`SvgRasterizer`]. With no timeline every still is the picture as it is.
///
/// A still is set in the fonts its rasterizer holds, none by default, so
/// one drawing text is given the package's fonts
/// ([`SvgRasterizer::with_font`]) and is the same on every machine.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// # use beet_ui::style::material::MaterialStylePlugin;
/// # use core::time::Duration;
/// let mut world = (MinimalPlugins, MaterialStylePlugin::default(), VectorPlugin).into_world();
/// let view = world
/// 	.spawn((ShapeView { size: Vec2::splat(2.), min: None }, children![CircleShape { radius: 1. }]))
/// 	.id();
/// let still = StillRenderer::new(view)
/// 	.with_frame(RasterFrame::Width(64))
/// 	.still(&mut world, Duration::ZERO)
/// 	.unwrap();
/// (still.width(), still.height()).xpect_eq((64, 64));
/// // a circle declaring no fill is black, as in svg
/// still.pixel(32, 32).xpect_eq([0, 0, 0, 255]);
/// ```
#[derive(Clone)]
pub struct StillRenderer {
	/// The outermost `<svg>` drawn.
	view: Entity,
	/// The timeline and the keys of the document its addresses are in.
	timeline: Option<(Arc<TimelineSampler>, TemplateEntityMap)>,
	/// What the picture is drawn with.
	rasterizer: SvgRasterizer,
	/// How large it is drawn.
	frame: RasterFrame,
	/// The scheme it is drawn in, the tree's own where `None`.
	scheme: Option<ColorScheme>,
}

impl StillRenderer {
	/// The width a still is drawn at by default.
	pub const WIDTH: u32 = 1280;

	/// Stills of the `<svg>` `view`, as it is, [`Self::WIDTH`] wide, set in
	/// no font.
	pub fn new(view: Entity) -> Self {
		Self {
			view,
			timeline: None,
			rasterizer: default(),
			frame: RasterFrame::Width(Self::WIDTH),
			scheme: None,
		}
	}

	/// These stills taken at instants of `timeline`, its addresses keys of
	/// `keys`, the document it was baked from.
	///
	/// # Errors
	/// Errors where the timeline cannot be sampled
	/// ([`TimelineSampler::new`]).
	pub fn with_timeline(
		mut self,
		world: &World,
		timeline: &Timeline,
		keys: TemplateEntityMap,
	) -> Result<Self> {
		let sampler = TimelineSampler::new(
			timeline,
			&world.resource::<AppTypeRegistry>().read(),
			world.resource::<DefIds>(),
		)?;
		self.timeline = Some((Arc::new(sampler), keys));
		self.xok()
	}

	/// These stills drawn with `rasterizer`, ie one holding the package's
	/// fonts.
	pub fn with_rasterizer(mut self, rasterizer: SvgRasterizer) -> Self {
		self.rasterizer = rasterizer;
		self
	}

	/// These stills drawn as `frame` asks.
	pub fn with_frame(mut self, frame: RasterFrame) -> Self {
		self.frame = frame;
		self
	}

	/// These stills drawn in `scheme`.
	pub fn with_scheme(mut self, scheme: ColorScheme) -> Self {
		self.scheme = Some(scheme);
		self
	}

	/// The `<svg>` drawn.
	pub fn view(&self) -> Entity { self.view }

	/// The scheme stills are drawn in, `None` for the tree's own.
	pub fn scheme(&self) -> Option<ColorScheme> { self.scheme }

	/// The picture at `at`, the timeline's values then written into
	/// `world` and left there.
	///
	/// # Errors
	/// Errors where the timeline cannot be written at `at`, the view is no
	/// `<svg>`, or the raster refuses the picture.
	pub fn still(&self, world: &mut World, at: Duration) -> Result<Raster> {
		if let Some((sampler, keys)) = &self.timeline {
			sampler.apply(world, keys, at)?;
		}
		if let Some(scheme) = self.scheme
			&& world.get::<ColorScheme>(self.view) != Some(&scheme)
		{
			world.entity_mut(self.view).insert(scheme);
		}
		// the shapes, their looks and the cascade synced as a tree finishing
		// is
		world.run_schedule(PostParseTree);
		let view = self.view;
		let markup = world
			.with_state::<SvgRasterMarkup, _>(|markup| markup.write(view))
			.ok_or_else(|| {
				bevyhow!("{view} is no `<svg>`, so it has no still")
			})?;
		self.rasterizer.parse(&markup)?.render(self.frame)
	}
}
