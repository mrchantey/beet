//! [`TimelineRenderer`], a picture in a world drawn at instants of its
//! timeline.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_ui::style::AsCssValue;
use beet_ui::style::material::colors;
use beet_ui::style::material::typography::TypefacePlain;
use core::time::Duration;

/// Draws one picture of a world, an outermost `<svg>` such as a
/// [`ShapeView`], at any instant of its timeline. A **timeline frame** is the
/// picture at one instant: the timeline's values then written into the scene
/// ([`TimelineSampler::apply`]), the tree synced, then the picture written as
/// a rasterizer reads it ([`SvgRasterMarkup`], its tones resolved from its
/// scope) and drawn by [`SvgRasterizer`]. A **timeline frame sheet** lays
/// frames at chosen instants on one sheet ([`TimelineFrameSheet`]). With no
/// timeline every frame is the picture as it is.
///
/// Text is set in the faces the picture's scope declares and no other
/// ([`ScopeFonts`]), so a frame is the same on every machine, and a picture
/// setting text with none in scope is refused rather than drawn blank. A
/// frame is transparent where the picture draws nothing.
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
/// let frame = TimelineRenderer::new(view)
/// 	.with_fit(RasterFit::Width(64))
/// 	.frame(&mut world, Duration::ZERO)
/// 	.unwrap();
/// (frame.width(), frame.height()).xpect_eq((64, 64));
/// // a circle declaring no fill is black, as in svg
/// frame.pixel(32, 32).xpect_eq([0, 0, 0, 255]);
/// ```
#[derive(Clone)]
pub struct TimelineRenderer {
	/// The outermost `<svg>` drawn.
	view: Entity,
	/// The timeline, and the entity the document its addresses are in was
	/// activated at.
	timeline: Option<(Arc<TimelineSampler<SceneAddress>>, Entity)>,
	/// How large a frame is drawn.
	fit: RasterFit,
	/// The scheme it is drawn in, the tree's own where `None`.
	scheme: Option<ColorScheme>,
}

impl TimelineRenderer {
	/// The width a frame is drawn at by default.
	pub const WIDTH: u32 = 1280;

	/// Frames of the `<svg>` `view`, as it is, [`Self::WIDTH`] wide.
	pub fn new(view: Entity) -> Self {
		Self {
			view,
			timeline: None,
			fit: RasterFit::Width(Self::WIDTH),
			scheme: None,
		}
	}

	/// These frames drawn at instants of `timeline`, its addresses in the
	/// document activated at `site`.
	///
	/// # Errors
	/// Errors where the timeline cannot be sampled
	/// ([`TimelineSampler::new`]).
	pub fn with_timeline(
		mut self,
		world: &World,
		timeline: &Timeline,
		site: Entity,
	) -> Result<Self> {
		let sampler = TimelineSampler::new(
			timeline,
			&world.resource::<AppTypeRegistry>().read(),
			world.resource::<DefIds>(),
		)?;
		self.timeline = Some((Arc::new(sampler), site));
		self.xok()
	}

	/// These frames drawn as large as `fit` asks.
	pub fn with_fit(mut self, fit: RasterFit) -> Self {
		self.fit = fit;
		self
	}

	/// These frames drawn in `scheme`.
	pub fn with_scheme(mut self, scheme: ColorScheme) -> Self {
		self.scheme = Some(scheme);
		self
	}

	/// The `<svg>` drawn.
	pub fn view(&self) -> Entity { self.view }

	/// The picture at `time`, the timeline's values then written into
	/// `world` and left there.
	///
	/// # Errors
	/// Errors where the timeline cannot be written at `time`, the view is no
	/// `<svg>`, or the raster refuses the picture.
	pub fn frame(&self, world: &mut World, time: Duration) -> Result<Raster> {
		if let Some((sampler, site)) = &self.timeline {
			sampler.apply(world, *site, time)?;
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
				bevyhow!("{view} is no `<svg>`, so it has no frame")
			})?;
		self.rasterizer(world)?.parse(&markup)?.render(self.fit)
	}

	/// The frame at each of `sheet`'s times, laid out on one sheet in rows,
	/// each labeled with its time beneath it in the picture's plain typeface
	/// (`TypefacePlain`). The sheet wears the scheme's `Background` and its
	/// labels the `OnSurfaceVariant` tone, from the tones in the picture's
	/// scope.
	///
	/// # Errors
	/// Errors where the sheet shows no time, its scope declares no face to
	/// set its labels in, or as [`Self::frame`] does.
	pub fn sheet(
		&self,
		world: &mut World,
		sheet: &TimelineFrameSheet,
	) -> Result<Raster> {
		if sheet.times().is_empty() {
			bevybail!("a timeline frame sheet shows at least one time");
		}
		let frames = sheet
			.times()
			.iter()
			.map(|time| self.frame(world, *time))
			.collect::<Result<Vec<_>>>()?;
		let cell = frames.iter().fold(UVec2::ZERO, |cell, frame| {
			cell.max(UVec2::new(frame.width(), frame.height()))
		});
		let layout = sheet.layout(cell, frames.len() as u32);
		let (background, ink) = self.colors(world);

		let mut raster = Raster::new(layout.size)?;
		raster.fill(background);
		for (index, frame) in frames.iter().enumerate() {
			raster.draw(frame, layout.corner(index as u32).as_ivec2());
		}
		let labels = sheet.labels(&layout, &self.typeface(world), ink);
		let labels = self.rasterizer(world)?.parse(&labels)?;
		raster.draw(&labels.render(RasterFit::Scale(1.))?, IVec2::ZERO);
		raster.xok()
	}

	/// A rasterizer holding the faces in the picture's scope.
	fn rasterizer(&self, world: &mut World) -> Result<SvgRasterizer> {
		let view = self.view;
		world.with_state::<ScopeFonts, _>(|fonts| fonts.rasterizer(view))
	}

	/// The picture's plain typeface as an svg `font-family`, empty where its
	/// scope declares none, so the label is set in the first face given.
	fn typeface(&self, world: &mut World) -> String {
		let view = self.view;
		world
			.with_state::<RuleSetQuery, _>(|query| {
				query.resolve(view, TypefacePlain, &mut default())
			})
			.and_then(|typeface| typeface.as_css_value().ok())
			.map(|value| value.to_string())
			.unwrap_or_default()
	}

	/// The sheet's background and its labels' ink, from the tones in the
	/// picture's scope in its scheme, else black on white.
	fn colors(&self, world: &mut World) -> (Color, Color) {
		let scheme = self.scheme.unwrap_or(ColorScheme::Light);
		let view = self.view;
		world
			.with_state::<AncestorQuery<&ThemeTones>, _>(|tones| {
				let tones = tones.get(view).ok()?;
				(
					tones.resolve(scheme, colors::Background).ok()?,
					tones.resolve(scheme, colors::OnSurfaceVariant).ok()?,
				)
					.xsome()
			})
			.unwrap_or((Color::WHITE, Color::BLACK))
	}
}
