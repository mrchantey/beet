//! [`VectorPlugin`], registering what this crate animates.
use crate::prelude::*;

/// Registers this crate's types, the typed shapes keeping their elements in
/// sync (`ui`), and what a timeline samples: [`TimelinePlugin`]'s math types,
/// and [`Color`] and every color space bevy interpolates alone, and
/// `beet_ui`'s `Paint` (`ui`), each alone and as an option
/// ([`ReflectInterpolate::register`]), with an attribute eased by the table
/// of [`SvgValue`]. The others, ie `Hsla`, interpolate only as a [`Color`].
/// A [`Color`] is also seen as its [`Oklcha`] parts ([`FieldView`]), so a
/// tween of its `hue` passes the wheel at an even lightness.
/// With `raster` it answers `image/png` with a picture's frames
/// ([`PngRenderer`]), with `animated_svg` `image/svg+xml` with its animated
/// svg ([`AnimatedSvgRenderer`]), and with `action` plays every [`Tween`] on its clock
/// ([`TimelinePlayer`]) beside the structure actions, [`InsertInstance`] and
/// [`RemoveEntity`]. With `audio` it plays each [`PlayAudio`] on its clock
/// ([`LiveMixer`]) beside the [`Cues`] they carry, and with `ui` answers
/// `audio/wav` and `text/vtt` with a timeline's mix down and cues
/// ([`WavRenderer`], [`WebVttRenderer`]), with `opus` `audio/ogg` too
/// ([`OggOpusRenderer`]). With `player` it shows each running action's cues
/// as [`Subtitles`] and plays a [`StaticPlayer`] and an [`InstancePlayer`]
/// live on a runtime's surface ([`BakedPlayer`]). With `graph` it draws each
/// [`NetworkView`], [`StockFlowView`], [`CausalLoopView`] and [`InfluenceView`].
#[derive(Default)]
pub struct VectorPlugin;

impl Plugin for VectorPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<TimelinePlugin>()
			.insert_resource(SvgValue::INTERPOLATION);
		ReflectInterpolate::register::<Color>(app);
		ReflectInterpolate::register::<Srgba>(app);
		ReflectInterpolate::register::<LinearRgba>(app);
		ReflectInterpolate::register::<Laba>(app);
		ReflectInterpolate::register::<Oklaba>(app);
		ReflectInterpolate::register::<Okhsla>(app);
		ReflectInterpolate::register::<Xyza>(app);
		// a color eased by its perceptual parts, ie `Tint.color:hue`
		app.register_type::<Oklcha>()
			.register_type_data::<Color, ReflectFieldView>();
		Self::register_text("path data, ie `M0 0L1 1Z`", PathData::parse);
		app.register_type::<Fraction>().register_type::<PathData>();
		#[cfg(feature = "ui")]
		{
			app.install_types::<StylePlugin>();
			ReflectInterpolate::register::<Paint>(app);
		}
		#[cfg(feature = "ui")]
		app.install_types::<(
			ShapeView,
			GroupShape,
			RectShape,
			CircleShape,
			EllipseShape,
			LineShape,
			PolylineShape,
			PolygonShape,
			PathShape,
			TextShape,
		)>();
		// figures of a document's own entities
		#[cfg(feature = "graph")]
		app.install_types::<(
			NetworkView,
			StockFlowView,
			CausalLoopView,
			InfluenceView,
		)>();
		// a series of numbers drawn as shapes, and as cells in a terminal
		#[cfg(feature = "chart")]
		app.install(CargoFeature::<ChartPlugin>::new("charts"));
		// tweens, played live on their clock
		#[cfg(feature = "action")]
		{
			Self::register_text(
				"a tween field, ie `Transform.scale`, `Transform.rotation:z` \
				 or `@fill`",
				TweenField::parse,
			);
			app.install_types::<beet_action::prelude::ActionPlugin>()
				.register_type::<TweenField>()
				.register_type::<EaseFunction>()
				.register_type::<Option<Value>>()
				.add_plugins((
					Tween::register,
					InsertInstance::register,
					RemoveEntity::register,
				))
				.add_systems(
					Update,
					TimelinePlayer::play
						.after(beet_action::prelude::RunClockSet),
				);
		}
		// sound and cues, played live on their clock
		#[cfg(feature = "audio")]
		{
			app.register_type::<beet_av::prelude::SpeechVoice>()
				.add_plugins((PlayAudio::register, Cues::register))
				.add_systems(
					Update,
					LiveMixer::mix.after(TimelinePlayer::play),
				);
			#[cfg(feature = "std")]
			app.register_type::<beet_av::prelude::Speaker>();
		}
		// the players, played from their baked timelines on a runtime's
		// surface, and cues shown as text in the picture
		#[cfg(feature = "static_player")]
		app.install(CargoFeature::<StaticPlayerPlugin>::new("static_player"));
		#[cfg(feature = "player")]
		app.add_plugins((Subtitles::register, BakedPlayer::register));
		// a timeline's sound and words, answered as `audio/wav` and `text/vtt`
		#[cfg(all(feature = "audio", feature = "ui"))]
		app.install(WavRenderer).install(WebVttRenderer);
		// and its sound as `audio/ogg`, Opus in an Ogg stream
		#[cfg(all(
			feature = "opus",
			feature = "ui",
			not(target_arch = "wasm32")
		))]
		app.install(OggOpusRenderer);
		// a picture answered as `image/png`
		#[cfg(feature = "raster")]
		app.install(PngRenderer);
		// a picture answered as `image/svg+xml`
		#[cfg(feature = "animated_svg")]
		app.install(AnimatedSvgRenderer);
	}
}

/// The `<StaticPlayer/>` and `<InstancePlayer/>` declarations.
#[cfg(feature = "static_player")]
#[derive(Default)]
struct StaticPlayerPlugin;

#[cfg(feature = "static_player")]
impl Plugin for StaticPlayerPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(StaticPlayer, InstancePlayer)>()
			.register_type::<PlayerInstance>()
			.register_type::<PlayerPoster>()
			.register_type::<PlayerSpeaker>()
			.register_type_data::<StaticPlayer, ReflectLazyReferences>();
	}
}

impl VectorPlugin {
	/// Teaches every authoring seam that `T` is written as text, read by
	/// `parse`, ie a path authored `data="M0 0L1 1Z"`.
	pub(crate) fn register_text<T: 'static + Send + Sync + PartialReflect>(
		hint: &'static str,
		parse: fn(&str) -> Result<T>,
	) {
		LiteralParser::register::<T>(
			LiteralParser::new(move |value: &Value| match value {
				Value::Str(text) => parse(text).map(Some),
				_ => Ok(None),
			})
			.with_hint(hint),
		);
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::reflect_value_ext;
	use beet_scene::prelude::*;

	/// Every type this crate's plugins register is named by a def id of its
	/// own.
	#[beet_core::test]
	fn names_every_stored_type_apart() {
		test_ext::def_ids_apart((MinimalPlugins, VectorPlugin)).unwrap();
	}

	/// A component of the colors the plugin eases.
	#[derive(Default, Component, Reflect)]
	#[reflect(Default, Component)]
	struct Glow {
		color: Color,
		linear: LinearRgba,
		#[cfg(feature = "ui")]
		paint: Option<Paint>,
	}

	/// A world easing a [`Glow`] and its leaf's attributes.
	fn world() -> World {
		let world = (MinimalPlugins, VectorPlugin).into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Glow>();
		world
	}

	/// Halfway from `from` to `to` at `address`, through a sampler over a
	/// scene holding `leaf` alone.
	fn halfway(
		world: &World,
		address: &SceneAddress,
		from: Value,
		to: Value,
	) -> TimelineSample {
		let mut scene = SceneBody::default();
		scene
			.entities
			.insert(EntityKey::parse("leaf").unwrap(), default());
		let mut timeline = Timeline::default();
		timeline.push_ease(address.clone(), Segment::new(from, to));
		TimelineSampler::new(
			&timeline,
			&TimelineBodies::new(scene),
			&SampleTypes::of(world),
		)
		.unwrap()
		.sample(core::time::Duration::from_millis(500))
		.unwrap()
	}

	/// Halfway from `from` to `to` at `field` of the leaf's [`Glow`], each
	/// through the stored form a timeline holds.
	fn glow<T: Reflect + FromReflect>(field: &str, from: T, to: T) -> T {
		let world = world();
		let registry = world.resource::<AppTypeRegistry>().read();
		let address = world
			.resource::<DefIds>()
			.of(&registry, core::any::TypeId::of::<Glow>())
			.unwrap()
			.xmap(SceneAddress::of_component)
			.with_place([EntityKey::parse("leaf").unwrap()])
			.with_field(FieldPath::parse(field));
		let store = |value: &T| {
			reflect_value_ext::reflect_to_value(value, &registry).unwrap()
		};
		halfway(&world, &address, store(&from), store(&to))
			.read::<T>(&address, &SampleTypes::of(&world))
			.unwrap()
			.unwrap()
	}

	#[beet_core::test]
	fn eases_colors() {
		glow("linear", LinearRgba::BLACK, LinearRgba::WHITE)
			.red
			.xpect_close(0.5);
		glow(
			"color",
			Color::from(LinearRgba::BLACK),
			Color::from(LinearRgba::WHITE),
		)
		.to_linear()
		.green
		.xpect_close(0.5);
	}

	/// A paint eases as its colors do, its stored form a hex color.
	#[cfg(feature = "ui")]
	#[beet_core::test]
	fn eases_a_paint() {
		let paint = |color: Srgba| Some(Paint::Color(color));
		let Some(Paint::Color(halfway)) =
			glow("paint", paint(Srgba::BLACK), paint(Srgba::WHITE))
		else {
			panic!("a color");
		};
		halfway.red.xpect_close_within(0.5, 1. / 255.);
	}

	/// An attribute eases by the table of svg values.
	#[beet_core::test]
	fn eases_an_attribute_as_an_svg_value() {
		let width =
			SceneAddress::parse("leaf/@width", AddressRoot::Compiled).unwrap();
		halfway(&world(), &width, Value::str("10px"), Value::str("20px"))
			.value(&width)
			.xpect_eq(Some(Value::str("15px")));
	}
}
