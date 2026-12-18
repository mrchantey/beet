//! [`AnimatedSvg`], a picture carrying its timeline as its own animation.
use super::*;
use crate::prelude::*;
use core::time::Duration;

/// Writes one picture of a world, an outermost `<svg>` such as a
/// [`ShapeView`], with the timeline the document it is in was baked into as
/// its own SMIL animation, so a browser plays it with no runtime (the
/// glossary's Animated svg). Each change of the timeline is one animation
/// element agreeing with the sampler, an element inserted or removed part
/// way is shown for its time, and a still copy of the end is what shows
/// unless motion is welcome. With no timeline it is the picture as it is.
///
/// Its looks are written in as a rasterizer reads them, every paint plain
/// hex in its scheme, so it reads the same in a page, an `<img>` and a
/// rasterizer: an ease between two theme tones is refused, since SMIL
/// cannot follow a theme.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// # use beet_ui::style::material::MaterialStylePlugin;
/// let mut world = (MinimalPlugins, MaterialStylePlugin::default(), VectorPlugin).into_world();
/// let view = world
/// 	.spawn((ShapeView { size: Vec2::splat(2.), min: None }, children![CircleShape { radius: 1. }]))
/// 	.id();
/// AnimatedSvg::new(view)
/// 	.write(&mut world)
/// 	.unwrap()
/// 	.xpect_contains(r#"<circle r="1"/>"#);
/// ```
#[derive(Clone)]
pub struct AnimatedSvg {
	/// The picture and the timeline it plays.
	picture: TimelinePicture,
	/// The form it animates in.
	animation: SvgAnimation,
}

impl AnimatedSvg {
	/// The `<svg>` `view`, as it is.
	pub fn new(view: Entity) -> Self { Self::of(TimelinePicture::new(view)) }

	/// The animated svg of `picture`.
	pub(crate) fn of(picture: TimelinePicture) -> Self {
		Self {
			picture,
			animation: default(),
		}
	}

	/// This picture playing `baked`, the timeline the document built at
	/// `site` was baked into.
	///
	/// # Errors
	/// Errors where the timeline cannot be sampled
	/// ([`TimelineSampler::new`]).
	pub fn with_timeline(
		mut self,
		world: &World,
		baked: &BakedTimeline,
		site: Entity,
	) -> Result<Self> {
		self.picture = self.picture.with_timeline(world, baked, site)?;
		self.xok()
	}

	/// This picture with its looks in `scheme`.
	pub fn with_scheme(mut self, scheme: ColorScheme) -> Self {
		self.picture = self.picture.with_scheme(scheme);
		self
	}

	/// This picture animating itself in `animation`, SMIL unless set.
	pub fn with_animation(mut self, animation: SvgAnimation) -> Self {
		self.animation = animation;
		self
	}

	/// The `<svg>` written.
	pub fn view(&self) -> Entity { self.picture.view() }

	/// The animated svg's markup, `world` left showing the timeline's end.
	///
	/// # Errors
	/// Errors where the view is no `<svg>`, the timeline cannot be shown, or
	/// a change cannot be animated in its form, ie an ease between two theme
	/// tones in SMIL or of a `viewBox` in css.
	pub fn write(&self, world: &mut World) -> Result<String> {
		self.element(world)?.write().xok()
	}

	/// The animated svg as an element tree, `world` left showing the
	/// timeline's end.
	pub(crate) fn element(&self, world: &mut World) -> Result<SvgElement> {
		let view = self.view();
		let site = self.picture.baked().map(|baked| baked.site);
		let paints = self.animation.paints();
		// 1. the picture between each two structural edits
		let mut trees = Vec::new();
		for instant in self.instants() {
			self.picture.show(world, instant)?;
			trees
				.push((instant, PictureTree::read(world, view, site, paints)?));
		}
		let union = PictureUnion::new(trees)?;
		// 2. every change the timeline makes to it as written
		let changes = ChangeReader::read(&self.picture, world, self.animation)?;
		let changes = ChangeList(&changes);
		// 3. its end, the still copy or the plain styles
		self.picture.show(world, self.picture.duration())?;
		let end = PictureTree::read(world, view, site, paints)?;
		match self.animation {
			SvgAnimation::Smil => SmilWriter { changes }.write(&union, &end),
			SvgAnimation::Css => CssWriter { changes }.write(&union, &end),
		}
	}

	/// The instants the picture's structure may change at: its start, then
	/// each instant an entity is inserted, moved or removed.
	fn instants(&self) -> Vec<Duration> {
		let mut instants = vec![Duration::ZERO];
		if let Some(baked) = self.picture.baked() {
			instants.extend(
				baked
					.timeline
					.iter()
					.filter(|(_, edit)| edit.is_structural())
					.map(|(time, _)| time),
			);
		}
		instants.sort();
		instants.dedup();
		instants
	}
}
