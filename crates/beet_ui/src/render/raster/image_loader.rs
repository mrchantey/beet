//! An `<img>` loaded into the form its surface draws: a terminal's
//! [`KittyImage`] or a pixel surface's [`PixelFrame`].
//!
//! Its `src` is fetched over HTTP, an absolute `http(s)://` directly and a
//! site-rooted `/assets/…` looped back to our own canonical server (which maps
//! it to its blob store), exactly as a browser resolves it against the
//! document origin, so there is no filesystem dependency on the render host.
//! The bytes go through [`attach_raster`], shared with the terminal's svgs
//! and diagrams, which decodes them and gives the element the `graphics`
//! state, whose user-agent rule makes it a block box. An `<img>` whose `src`
//! changes is visited again ([`revisit_changed_images`]), ie a picture redrawn
//! as a new `data:` url.
//!
//! On any failure (no canonical server, a refused/non-2xx fetch, a decode
//! error) the element shows both its `[image]: alt` marker and the styled
//! error message ([`render_image_errors`]). A surface drawing no pictures keeps
//! just the marker.
use super::*;
use crate::prelude::*;
use crate::render::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::math::UVec2;

/// Loads each `<img>` of the surfaces that draw pictures, installed by each
/// surface's plugin.
#[derive(Default)]
pub struct ImageElementPlugin;

impl Plugin for ImageElementPlugin {
	fn build(&self, app: &mut App) {
		// before the cascade so the `graphics` state (and the block box it
		// selects) resolves the same frame the raster attaches, with no
		// one-frame alt-text flash.
		app.install_types::<AsyncPlugin>().add_systems(
			PostParseTree,
			(revisit_changed_images, attach_images, render_image_errors)
				.chain()
				.before(crate::style::ResolveStylesSet),
		);
	}
}

/// Marks an `<img>` whose `src` could not back a raster (a failed or non-2xx
/// fetch, not a decodable image), so the attach system tries it exactly once and
/// the marker + error fallback presents it. Carries the failure message, rendered
/// alongside the `[image]: alt` marker by [`render_image_errors`].
#[derive(Debug, Clone, Component)]
pub struct ImageUnavailable {
	/// The failure message, rendered in the material [`Error`] box.
	pub error: SmolStr,
}

/// Marks an unavailable `<img>` whose alt + error fallback has been spawned, so
/// [`render_image_errors`] builds it exactly once.
#[derive(Debug, Clone, Copy, Component)]
pub struct ImageErrorShown;

/// Marks an `<img>` or an `<svg>` whose raster is on its way, so exactly one load is in
/// flight. The alt marker presents until it arrives.
#[derive(Debug, Clone, Copy, Component)]
pub struct ImageLoading;

/// The `src` an `<img>`'s raster was made from, so a changed `src` is visited
/// again ([`revisit_changed_images`]) and a raster still landing for the old
/// one is dropped ([`attach_raster`]).
#[derive(Debug, Clone, Component)]
pub(crate) struct ImageSource(String);

/// The form a surface draws a raster from.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RasterForm {
	/// The [`KittyImage`] of this id.
	#[cfg(feature = "tui")]
	Kitty { id: u32 },
	/// A [`PixelFrame`].
	Frame,
}

impl RasterForm {
	/// The raster of an image's `bytes` in this form.
	///
	/// # Errors
	/// Errors where the bytes are no decodable image, naming why.
	fn decode(self, bytes: Vec<u8>) -> Result<DecodedRaster> {
		match self {
			#[cfg(feature = "tui")]
			Self::Kitty { id } => decode_image(bytes, id).map(DecodedRaster::Kitty),
			Self::Frame => decode_frame(bytes).map(DecodedRaster::Frame),
		}
	}
}

/// A raster in its [`RasterForm`].
enum DecodedRaster {
	#[cfg(feature = "tui")]
	Kitty(KittyImage),
	Frame(PixelFrame),
}

/// The [`RasterForm`] each surface draws.
#[derive(SystemParam)]
pub(crate) struct RasterForms<'w, 's> {
	surfaces: SurfaceQuery<'w, 's>,
	texts: Query<'w, 's, &'static TextMeasure>,
	#[cfg(feature = "tui")]
	graphics: GraphicsQuery<'w, 's>,
	#[cfg(feature = "tui")]
	placements: Option<ResMut<'w, KittyPlacements>>,
}

impl RasterForms<'_, '_> {
	/// The form the surface showing `entity` draws, `None` for one that draws
	/// no pictures, ie a terminal without the graphics protocol.
	///
	/// Resolved across the page's portal transclusion, route content having
	/// no `ChildOf` path to the page root that carries the surface.
	fn of(&mut self, entity: Entity) -> Option<RasterForm> {
		let surface = self.surfaces.surface_of(entity)?;
		#[cfg(feature = "tui")]
		if self.graphics.supports(surface)
			&& let Some(placements) = &mut self.placements
		{
			return Some(RasterForm::Kitty {
				id: placements.alloc_id(),
			});
		}
		matches!(self.texts.get(surface), Ok(TextMeasure::Bitmap(_)))
			.then_some(RasterForm::Frame)
	}
}

/// ECS system: forget the raster of each `<img>` whose `src` changed since it
/// was visited, its error box included, so [`attach_images`] visits it again,
/// ie a picture redrawn as a new `data:` url.
fn revisit_changed_images(
	elements: ElementQuery,
	sources: Query<(Entity, &ImageSource, Has<ImageErrorShown>)>,
	mut commands: Commands,
) {
	for (entity, source, error_shown) in sources.iter() {
		let changed = elements
			.get(entity)
			.is_ok_and(|view| view.attribute_string("src") != source.0);
		if !changed {
			continue;
		}
		let mut entity = commands.entity(entity);
		entity.remove::<(
			ImageSource,
			KittyImage,
			PixelFrame,
			ImageLoading,
			ImageUnavailable,
			ImageErrorShown,
		)>();
		// the error box `render_image_errors` spawned is the only child
		if error_shown {
			entity.despawn_related::<Children>();
		}
	}
}

/// ECS system: back each new `<img>` with the raster its surface draws,
/// attaching on arrival. A `data:` `src` decodes from its own bytes; any other
/// fetches over HTTP (`net` feature). Without the `net` feature a fetched
/// `<img>` is marked unavailable.
pub(crate) fn attach_images(
	mut forms: RasterForms,
	elements: ElementQuery,
	unvisited: Query<
		(),
		(
			With<Element>,
			Without<ImageSource>,
			Without<KittyImage>,
			Without<PixelFrame>,
		),
	>,
	mut commands: Commands,
) {
	for view in elements.iter() {
		if view.tag() != "img" || !unvisited.contains(view.entity) {
			continue;
		}
		let src = view.attribute_string("src");
		if src.is_empty() {
			continue;
		}
		let Some(form) = forms.of(view.entity) else {
			continue;
		};
		let mut entity = commands.entity(view.entity);
		entity.insert(ImageSource(src.clone()));
		// a `data:` url carries its bytes, ie a picture read from an Office
		// file, so it decodes with no fetch and no transport
		if let Ok(bytes) = Url::coerce(&src).media_bytes() {
			let subject =
				SmolStr::from(format!("img src data:{}", bytes.media_type()));
			entity.insert(ImageLoading).queue_async(move |entity| {
				let bytes = Ok(bytes.bytes().to_vec());
				attach_raster(entity, bytes, form, Some(src), subject)
			});
			continue;
		}
		// fetch the `src` over HTTP in the background and attach on arrival
		#[cfg(feature = "net")]
		entity
			.insert(ImageLoading)
			.queue_async(move |entity| async move {
				let bytes = fetch_image_bytes(&src).await;
				let subject = format!("img src {src:?}").into();
				attach_raster(entity, bytes, form, Some(src), subject).await
			});
		// no transport compiled in: nothing can load the image.
		#[cfg(not(feature = "net"))]
		{
			let _ = form;
			entity.insert(ImageUnavailable {
				error: "the 'net' feature is required to load images".into(),
			});
		}
	}
}

/// The bytes for a raster have arrived (`bytes`), or the fetch for them failed:
/// decode them on the blocking pool, then attach the raster in its `form`, or
/// mark the element [`ImageUnavailable`] carrying the failure so
/// [`render_image_errors`] shows it. A raster loaded from the `src` an `<img>`
/// has since left ([`ImageSource`]) is dropped. `subject` names the raster in
/// the warning (`img src "x.png"`, `mermaid diagram sequenceDiagram`), so a
/// no-port error reads differently from a refused connection, a non-2xx, or a
/// decode error, instead of a silent blank.
///
/// Never decodes inline: beet runs bevy single-threaded, so every detached task
/// shares the one world thread, and an inline `image::load_from_memory`, a
/// `resvg::render` of up to 4096², or the one-time `fontdb::load_system_fonts()`
/// directory walk freezes every other connection for as long as it runs. On a
/// throttled 2-vCPU box that is a multi-second stall of the whole server per
/// raster. Wasm has no blocking pool and one thread, so there it decodes
/// inline.
pub(crate) async fn attach_raster(
	entity: AsyncEntity,
	bytes: Result<Vec<u8>>,
	form: RasterForm,
	src: Option<String>,
	subject: SmolStr,
) -> Result {
	let loaded = match bytes {
		Ok(bytes) => {
			let decode = move || form.decode(bytes);
			cfg_if! {
				if #[cfg(target_arch = "wasm32")] {
					decode()
				} else {
					blocking::unblock(decode).await
				}
			}
		}
		Err(err) => Err(err),
	};
	if let Err(err) = &loaded {
		warn!("{subject}: {err}");
	}
	entity
		.with(move |mut entity| {
			let current = entity.get::<ImageSource>().map(|source| &source.0);
			if src.is_some() && current != src.as_ref() {
				return;
			}
			entity.remove::<ImageLoading>();
			match loaded {
				#[cfg(feature = "tui")]
				Ok(DecodedRaster::Kitty(image)) => {
					attach_image(entity, image);
				}
				Ok(DecodedRaster::Frame(frame)) => attach_image(entity, frame),
				Err(err) => {
					entity.insert(ImageUnavailable {
						error: err.to_string().into(),
					});
				}
			}
		})
		.await
}

/// Insert the raster and the `graphics` element state driving its block box,
/// merging into any states the element already carries (eg hover).
pub(crate) fn attach_image(mut entity: EntityWorldMut, image: impl Component) {
	entity.insert(image);
	ElementStateMap::set(&mut entity, graphics_state(), true);
}

/// System: render an unavailable `<img>`'s error once, alongside its existing
/// `[image]: alt` marker. The failed `<img>` keeps its [`Marker`] (the
/// `[image]: alt` text, rendered as the gutter once it has children), and this
/// spawns the material [`Error`] box carrying the failure as a child, so a failed
/// image shows both what it was and why it could not load.
pub(crate) fn render_image_errors(
	unavailable: Query<(Entity, &ImageUnavailable), Without<ImageErrorShown>>,
	mut commands: Commands,
) {
	for (entity, image) in unavailable.iter() {
		let error = image.error.clone();
		commands
			.entity(entity)
			.insert(ImageErrorShown)
			.with_children(|parent| {
				parent.spawn(rsx! { <Error>{error}</Error> });
			});
	}
}

/// The frame of an image's `bytes`: an svg rasterised at its natural size in
/// the system's fonts, any other format the `image` decoder understands as it
/// is.
///
/// # Errors
/// Errors where the bytes are no decodable image, or an svg the raster
/// refuses, naming why.
fn decode_frame(bytes: Vec<u8>) -> Result<PixelFrame> {
	if is_svg(&bytes) {
		let raster = SvgRasterizer::system()
			.parse(core::str::from_utf8(&bytes)?)?
			.render(RasterFit::Scale(1.))?;
		let size = UVec2::new(raster.width(), raster.height());
		return PixelFrame::new(size, raster.to_rgba());
	}
	let image = image::load_from_memory(&bytes)?.into_rgba8();
	PixelFrame::new(UVec2::from(image.dimensions()), image.into_raw())
}

/// Whether `bytes` look like an SVG: valid-ish UTF-8 text whose first non-blank
/// byte opens a tag and which contains an `<svg` within the sniffed head. The
/// raster formats are binary (PNG `\x89PNG`, JPEG `\xff\xd8`, GIF `GIF8`, WebP
/// `RIFF`), so none of them misfire here.
pub(crate) fn is_svg(bytes: &[u8]) -> bool {
	let head = &bytes[..bytes.len().min(1024)];
	let text = String::from_utf8_lossy(head);
	let trimmed = text.trim_start_matches('\u{feff}').trim_start();
	trimmed.starts_with('<') && text.contains("<svg")
}

/// The raw response bytes for an image `src`, fetched over HTTP, or the precise
/// failure: a refused/failed send (incl the no-port error when no canonical
/// server is up), a non-2xx status, or a body-read error.
#[cfg(feature = "net")]
async fn fetch_image_bytes(src: &str) -> Result<Vec<u8>> {
	use beet_net::prelude::*;
	// no `Accept` constraint: the server returns the stored file (jpg/png/…),
	// which is then decoded; pinning `Accept: png` would reject a jpg asset. An
	// authority-less `/assets/…` loopback-rewrites in `send`.
	Request::get(src)
		.send()
		.await?
		.into_result()
		.await?
		.bytes_vec()
		.await
}

#[cfg(all(test, feature = "pixel", feature = "testing"))]
mod test {
	use super::*;
	use crate::style::properties::*;
	use crate::style::*;

	/// A pixel surface draws an `<img>` a pixel each, narrowed to its
	/// column and by its width, an svg as the raster formats, and one it
	/// cannot read as its alt text and why.
	#[beet_core::test]
	async fn a_pixel_surface_draws_images() {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			PixelPlugin,
			crate::formats::RealtimeParsePlugin,
			crate::style::material::MaterialStylePlugin::default(),
		));
		let data = |media_type, bytes| {
			Url::from_media_bytes(&MediaBytes::new(media_type, bytes))
				.to_string()
		};
		// a gradient wider than the surface
		let size = UVec2::new(300, 60);
		let pixels = (0..size.x * size.y)
			.flat_map(|index| {
				let (x, y) = (index % size.x, index / size.x);
				[(x * 255 / size.x) as u8, (y * 4) as u8, 120, 255]
			})
			.collect::<Vec<_>>();
		let png = Raster::from_rgba(size, &pixels).unwrap().to_png().unwrap();
		let png = data(MediaType::Png, png);
		let svg = data(
			MediaType::Svg,
			br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><circle cx="20" cy="10" r="9" fill="#006C4F"/></svg>"##.to_vec(),
		);
		let broken = data(MediaType::Png, vec![1, 2]);
		let root = app
			.world_mut()
			.spawn((
				PixelBuffer::new(UVec2::new(200, 200), PixelFormat::Rgb888),
				SurfaceRef::self_referential(),
			))
			.with_child(rsx! {
				<div>
					<img src=png alt="wide"/>
					<img src=svg alt="round"/>
					<img src=broken alt="broken"/>
				</div>
			})
			.id();
		app_ext::update_until(&mut app, |world| {
			let frames = world.query::<&PixelFrame>().iter(world).count();
			let errors = world.query::<&ImageErrorShown>().iter(world).count();
			(frames, errors) == (2, 1)
		})
		.await
		.xpect_true();
		app.update();
		let buffer = app.world().get::<PixelBuffer>(root).unwrap();
		Raster::from_rgba(buffer.size(), &buffer.to_rgba())
			.unwrap()
			.xpect_file_snapshot_as("images");
	}

	/// A picture taller than the box scrolling it is scrolled to its end, and
	/// a large one drawn small is its own mean color.
	#[beet_core::test]
	fn a_panel_scrolls_and_shrinks_pictures() {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			PixelPlugin,
			crate::formats::RealtimeParsePlugin,
			crate::style::material::MaterialStylePlugin::default(),
		));
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules([
				Rule::class("port")
					.with_value(Height, Length::Px(100.))
					.with_value(OverflowYProp, Overflow::Auto),
				Rule::class("small").with_value(Width, Length::Px(2.)),
			]);
		let root = app
			.world_mut()
			.spawn((
				PixelBuffer::new(UVec2::new(200, 200), PixelFormat::Rgb888),
				SurfaceRef::self_referential(),
			))
			.with_child(rsx! {
				<div>
					<div class="port"><img alt="tall"/></div>
					<img class="small" alt="large"/>
				</div>
			})
			.id();
		let images = app
			.world_mut()
			.query::<(Entity, &Element)>()
			.iter(app.world())
			.filter(|(_, element)| element.tag() == "img")
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>();
		let white = |size| PixelFrame::filled(size, [255; 4]);
		for (image, size) in
			images.iter().zip([UVec2::new(50, 400), UVec2::splat(600)])
		{
			attach_image(app.world_mut().entity_mut(*image), white(size));
		}
		app.update();
		app.update();
		let port = app.world().get::<ChildOf>(images[0]).unwrap().parent();
		app.world_mut()
			.with_state::<(LayoutNodeQuery, SurfaceContexts), _>(
				|(query, surfaces)| {
					let node = query.unresolved_node(port).unwrap();
					let surface = surfaces.get(root).unwrap();
					scroll_state(&node, &query, surface).content.y
				},
			)
			.xpect_eq(400);
		let buffer = app.world().get::<PixelBuffer>(root).unwrap();
		buffer.to_rgba()[4 * 200 * 100..][..4]
			.to_vec()
			.xpect_eq(vec![255; 4]);
	}
}
