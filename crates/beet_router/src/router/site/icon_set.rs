//! One source image, every size a browser or a PWA asks for, derived.
//!
//! `<IconSet src="assets/logo/logo.png"/>` at an entry's top level is the
//! whole declaration. Each output is a derived file whose provenance is the
//! source images' digests and the two resources it reads, the theme's
//! [`ThemeTones`] (the padding and the manifest's colors) and the
//! [`PackageConfig`] (the manifest's name), so a changed source or a rebrand
//! regenerates the set and an unchanged one costs a hash each. The tones are
//! the scope's alone, never a page's tone variables, so the icons wear the
//! published colors whatever a page shows.
//!
//! # The set
//!
//! Browser and PWA icons, plus full-size artwork exports for SVG sources.
//!
//! | file | what asks for it |
//! | --- | --- |
//! | `favicon.ico` | holding 16, 32 and 48, the tab's raster for a browser without svg favicons, and for one asking for `/favicon.ico` by convention |
//! | `favicon.svg` | the `favicon` override or the main SVG source |
//! | `favicon-dark.svg` | the `favicon_dark` override or the `dark` SVG source |
//! | `icon-180-background.png` | `apple-touch-icon`, opaque so iOS does not fill transparency with black |
//! | `icon-192.png`, `icon-512.png` | the web app manifest, the Android home screen and the splash |
//! | `icon-512-maskable.png` | the `maskable` purpose, below |
//! | `icon-{size}.png`, `icon-{size}-background.png` | transparent and light-background variants at 180, 192 and 512, plus 1024 for SVG sources |
//! | `icon-{size}-dark.png`, `icon-{size}-dark-background.png` | matching dark variants at each size when a dark SVG is declared |
//! | `site.webmanifest` | lists the three png sizes Android reads with their purposes, and carries the name the entry's `PackageConfig` declares and, since a manifest names one color, the light tint `<Head>` reads off the `ThemeTones` its scope resolves for its light `theme-color` and its `msapplication-TileColor` (the light scheme `Primary` tone, `ThemeTints`, where both read it) |
//!
//! # The links
//!
//! The head links the ico declared `32x32`, then the svg, then the apple touch
//! icon. Declared as one exact size, the ico is no better a match for a tab
//! than the svg, so a browser drawing svg favicons takes the svg: a raster
//! listed at the tab's own sizes (a 16 and a 32 png) wins it instead, and the
//! favicon stops following anything the svg does.
//!
//! # Tab artwork
//!
//! `favicon` and `favicon_dark` accept separate SVG drawings for the browser
//! tab. The light override also supplies the ICO frames. Neither changes the
//! PNG exports, web app manifest, or publication icon.
//!
//! # Dark
//!
//! A favicon sits in the browser's chrome, which follows the system's scheme,
//! not a scheme the page pins. An svg can follow it itself with a
//! `prefers-color-scheme` rule, but a browser rasterises its favicon once and
//! holds it, so `<IconSet dark="assets/logo/logo-dark.svg"/>` names the drawing
//! for a dark system too: written beside the set as `favicon-dark.svg` and
//! linked as the svg link's `data-dark-href`, which the color scheme script
//! (`ColorSchemeScript`) swaps in while the system is dark, a new url the
//! browser fetches and draws afresh.
//!
//! # Maskable
//!
//! A maskable icon is cropped to whatever shape the platform wants, a circle or
//! a squircle, so anything outside the inscribed circle can be cut. The safe
//! zone is a circle of 80% of the width, centered, which means the source art is
//! scaled to 80% and padded to 512 on a background color. The padding color is
//! the theme's `Background` tone, so the icon reads as part of the brand rather
//! than floating on transparency that a platform renders black.
//!
//! The ordinary `icon-512.png` is NOT padded. Two files rather than one
//! compromise, because a padded icon in an unmasked slot looks small and a
//! full-bleed icon in a masked slot loses its corners.
//!
//! # The resize
//!
//! `image`, the one the workspace already carries, with `imageops::FilterType::Lanczos3`:
//! a 512 to 16 reduction is where a cheap filter turns a logo into mush, and the
//! derivation runs on a source change rather than per request, so the cost is
//! paid once.
//!
//! A source narrower than 512 in either dimension is an error naming the
//! smallest size it could serve, since an upscaled icon is worse than none and
//! a publication's icon must be at least 256 square.
//!
//! # The publication icon
//!
//! The 512, unpadded, which the standard.site publication record carries as a
//! blob (at least 256 square, under 1MB). The social card is a separate
//! declaration and stays one: it is wide, not square, and a crawler reads it as
//! meta rather than as a link.
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// `<IconSet src="assets/logo/logo.png"/>`: the module docs' set, derived
/// from the one source image and written beside it, in the store this entity
/// resolves by ancestry.
///
/// The declaration is its own producing action. Its [`Derivation`] is
/// `icon-set.json` beside the source, listing every file written
/// ([`DerivationOutputs`]), so `<Derive/>` regenerates a stale or incomplete
/// set and `beet check` reports a missing one. [`RouteHead`] links the set
/// from the declaration, each file at the url its store path serves at (`/`
/// joined to the path, as `<AssetsDir src="assets"/>` serves `assets/`).
///
/// Each source is a file of the package, often itself derived (a logo a
/// `ScriptDerivation` draws), which compiles before its first derive since
/// it is in an output dir. Declared in its package's entry, the set declares
/// the directory beside its source as its own output dir in turn
/// ([`DerivedDir`]), its document the manifest.
///
/// Deriving needs the `site_images` feature; a binary without it, ie a served
/// site, still links the set it declares.
#[action(no_default)]
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, DerivedOutput)]
#[component(on_add = hook_ext::component_hook(IconSet::declare_derivation))]
pub async fn IconSet(
	/// The source image, a raster at least 512 square or an svg.
	#[field]
	src: DocPath,
	/// The SVG source for dark regular icons.
	#[field]
	#[reflect(default)]
	dark: Option<DocPath>,
	/// Overrides the tab artwork and ICO with this SVG.
	#[field]
	#[reflect(default)]
	favicon: Option<DocPath>,
	/// Overrides the tab artwork for a dark system with this SVG.
	#[field]
	#[reflect(default)]
	favicon_dark: Option<DocPath>,
	cx: ActionContext<BlobStore>,
) -> Result<EntityBody> {
	let icon_set = IconSet {
		src,
		dark,
		favicon,
		favicon_dark,
	};
	let entity = cx.id();
	let (tones, package) = cx
		.world()
		.with(move |world: &mut World| -> Result<_> {
			(
				ThemeTones::of(world, entity)?.clone(),
				world
					.get_resource::<PackageConfig>()
					.cloned()
					.unwrap_or_default(),
			)
				.xok()
		})
		.await?;
	cfg_if! {
		if #[cfg(feature = "site_images")] {
			icon_set.derive(&cx.input, &tones, &package).await
		} else {
			let _ = (tones, package);
			bevybail!(
				"deriving the icon set from `{}` needs the `site_images` feature",
				icon_set.src
			)
		}
	}
}

/// One `<link rel="icon">` a document head carries for an [`IconSet`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconLink {
	/// `icon` or `apple-touch-icon`.
	pub rel: &'static str,
	/// The file's media type.
	pub mime: &'static str,
	/// The sizes the file holds, `any` for a vector.
	pub sizes: SmolStr,
	/// The url the file serves at.
	pub href: SmolStr,
	/// The url of its twin for a dark system, the `dark` favicon.
	pub dark_href: Option<SmolStr>,
}

impl IconSet {
	/// The derived document beside the source, listing the set.
	const DOCUMENT: FwdPath = fwd_path!("icon-set.json");
	/// The multi-size favicon.
	const FAVICON_ICO: FwdPath = fwd_path!("favicon.ico");
	/// The vector favicon, an svg source copied verbatim.
	const FAVICON_SVG: FwdPath = fwd_path!("favicon.svg");
	/// The vector favicon for a dark system, the `dark` svg copied verbatim.
	const FAVICON_DARK_SVG: FwdPath = fwd_path!("favicon-dark.svg");
	/// The size the head declares the ico at, see the module docs.
	const ICO_LINKED: u32 = 32;
	/// The web app manifest.
	const MANIFEST: FwdPath = fwd_path!("site.webmanifest");
	/// The largest browser icon and smallest accepted raster source.
	const LARGEST: u32 = 512;
	/// The full-size exports available from a scalable source.
	const SVG_EXPORT_SIZE: u32 = 1024;
	/// The `apple-touch-icon` size.
	const APPLE_TOUCH: u32 = 180;
	const PNG_SIZES: [u32; 3] = [Self::APPLE_TOUCH, 192, Self::LARGEST];

	fn png_sizes(&self) -> impl Iterator<Item = u32> {
		Self::PNG_SIZES
			.into_iter()
			.chain(self.is_svg().then_some(Self::SVG_EXPORT_SIZE))
	}

	/// The set derived from `src`.
	pub fn new(src: impl Into<DocPath>) -> Self {
		Self {
			src: src.into(),
			dark: None,
			favicon: None,
			favicon_dark: None,
		}
	}

	/// Sets the SVG source for dark regular icons and the default dark favicon.
	pub fn with_dark(self, dark: impl Into<DocPath>) -> Self {
		Self {
			dark: Some(dark.into()),
			..self
		}
	}

	/// The [`Derivation`] this set declares: its document beside the source,
	/// reading the sources and the module docs' resources.
	///
	/// ## Errors
	/// Errors as [`file`](Self::file) does.
	pub fn derivation(&self) -> Result<Derivation> {
		let derivation = Derivation::new(self.path(&Self::DOCUMENT)?)
			.with_input(Self::file(&self.src)?)
			.with_resource_type::<ThemeTones>()
			.with_resource_type::<PackageConfig>()
			.with_value(ProvenanceValue::new(
				"pngSizes",
				&self
					.png_sizes()
					.flat_map(u32::to_le_bytes)
					.collect::<Vec<_>>(),
			));
		self.additional_sources()
			.try_fold(derivation, |derivation, path| {
				derivation.with_input(Self::file(path)?).xok()
			})
	}

	fn additional_sources(&self) -> impl Iterator<Item = &DocPath> {
		[&self.dark, &self.favicon, &self.favicon_dark]
			.into_iter()
			.flatten()
	}

	fn favicon_source(&self) -> Option<&DocPath> {
		self.favicon
			.as_ref()
			.or_else(|| self.is_svg().then_some(&self.src))
	}

	fn dark_favicon_source(&self) -> Option<&DocPath> {
		self.favicon_dark.as_ref().or(self.dark.as_ref())
	}

	/// The store path of the 512, unpadded, which a standard.site publication
	/// carries as its icon.
	///
	/// ## Errors
	/// Errors as [`file`](Self::file) does.
	pub fn publication_icon(&self) -> Result<FwdPath> {
		self.png(Self::LARGEST)
	}

	/// Whether the main artwork is SVG.
	pub fn is_svg(&self) -> bool { Self::is_svg_path(&self.src) }

	/// Whether `path` names an svg.
	fn is_svg_path(path: &DocPath) -> bool {
		SmolPath::new(path.to_string())
			.extension()
			.is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
	}

	/// The path of the source `path` in the store the set derives in, the
	/// package's own, which a compile wrote package absolute.
	///
	/// ## Errors
	/// Errors on a reference still relative to its document, which only a
	/// set built outside a compiled document holds.
	pub(crate) fn file(path: &DocPath) -> Result<FwdPath> {
		match path.is_relative() {
			true => bevybail!(
				"icon source `{path}` is relative to a document, so it names \
				 no file of the store the set derives in"
			),
			false => path.fwd_path(),
		}
	}

	/// The icon links a document head carries for the set, in the order the
	/// module docs give.
	///
	/// ## Errors
	/// Errors as [`file`](Self::file) does.
	pub fn links(&self) -> Result<Vec<IconLink>> {
		let link = |rel, mime, sizes: String, path: FwdPath| IconLink {
			rel,
			mime,
			sizes: sizes.into(),
			href: Self::href(&path),
			dark_href: None,
		};
		let mut links = vec![link(
			"icon",
			"image/x-icon",
			format!("{0}x{0}", Self::ICO_LINKED),
			self.path(&Self::FAVICON_ICO)?,
		)];
		if self.favicon_source().is_some() {
			links.push(IconLink {
				dark_href: match self.dark_favicon_source() {
					Some(_) => {
						Some(Self::href(&self.path(&Self::FAVICON_DARK_SVG)?))
					}
					None => None,
				},
				..link(
					"icon",
					"image/svg+xml",
					"any".into(),
					self.path(&Self::FAVICON_SVG)?,
				)
			});
		}
		links.push(link(
			"apple-touch-icon",
			"image/png",
			format!("{0}x{0}", Self::APPLE_TOUCH),
			self.path(
				&path_segment!("icon-{}-background.png", Self::APPLE_TOUCH)
					.into(),
			)?,
		));
		links.xok()
	}

	/// The url the web app manifest serves at.
	///
	/// ## Errors
	/// Errors as [`file`](Self::file) does.
	pub fn manifest_href(&self) -> Result<SmolStr> {
		Self::href(&self.path(&Self::MANIFEST)?).xok()
	}

	/// The url a file at `path` in the store serves at.
	pub(crate) fn href(path: &FwdPath) -> SmolStr { format!("/{path}").into() }

	/// The directory beside the source, which the set writes into.
	fn dir(&self) -> Result<FwdPath> {
		Self::file(&self.src)?.parent().unwrap_or_default().xok()
	}

	/// The file `name` beside the source.
	fn path(&self, name: &FwdPath) -> Result<FwdPath> {
		self.dir()?.join(name).xok()
	}

	/// The unpadded png of `size`.
	fn png(&self, size: u32) -> Result<FwdPath> {
		self.path(&path_segment!("icon-{}.png", size).into())
	}

	/// The hook landing this set's [`Derivation`] on its entity.
	fn declare_derivation(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		let derivation = self.derivation();
		move |entity: &mut EntityCommands| match derivation {
			Ok(derivation) => {
				entity.insert(derivation);
			}
			Err(error) => entity.commands().queue(move |world: &mut World| {
				world.handle_command_error::<Self>(error)
			}),
		}
	}
}

impl DerivedOutput for IconSet {
	fn derived_dir(&self) -> Result<DerivedDir> {
		DerivedDir::new(self.dir()?, self.path(&Self::DOCUMENT)?)
	}
}

#[cfg(feature = "site_images")]
impl IconSet {
	/// The sizes `favicon.ico` holds.
	const ICO_SIZES: [u32; 3] = [16, 32, 48];
	/// The padded 512 for the `maskable` purpose.
	const MASKABLE: FwdPath = fwd_path!("icon-512-maskable.png");
	/// The maskable safe zone, as a fraction of the width.
	const SAFE_ZONE: f32 = 0.8;

	/// Writes the set and returns its input provenance and outputs.
	async fn derive(
		&self,
		store: &BlobStore,
		tones: &ThemeTones,
		package: &PackageConfig,
	) -> Result<EntityBody> {
		let mut inputs: HashMap<&DocPath, (FwdPath, Vec<u8>)> =
			HashMap::default();
		for path in core::iter::once(&self.src).chain(self.additional_sources())
		{
			if path != &self.src && !Self::is_svg_path(path) {
				bevybail!("icon artwork override `{path}` must be SVG");
			}
			let file = Self::file(path)?;
			let bytes = store.get(&file).await?.to_vec();
			inputs.insert(path, (file, bytes));
		}
		if self.dark.is_some() && !self.is_svg() {
			bevybail!(
				"icon set `{}`: a `dark` source requires an SVG main source",
				self.src
			);
		}
		if self.favicon_dark.is_some() && self.favicon_source().is_none() {
			bevybail!(
				"icon set `{}`: a `favicon_dark` override requires a light SVG favicon",
				self.src
			);
		}
		let background = |scheme| {
			tones
				.resolve(scheme, material::colors::Background)
				.map(|color| color.to_srgba())
		};
		let light = background(ColorScheme::Light)?;
		let dark_source = self
			.dark
			.as_ref()
			.map(|path| -> Result<_> {
				Ok((
					inputs[path].1.clone(),
					background(ColorScheme::Dark)?.to_u8_array(),
				))
			})
			.transpose()?;
		let favicon = self.favicon.as_ref().map(|path| inputs[path].1.clone());
		let tints = ThemeTints::new(tones)?;
		let (icon_set, source) = (self.clone(), inputs[&self.src].1.clone());
		let rasters = async_ext::unblock(move || {
			icon_set.rasters(&source, light.to_u8_array(), dark_source, favicon)
		})
		.await?;
		let mut outputs = DerivationOutputs::default();
		for (path, raster) in rasters {
			outputs.write(store, path, raster).await?;
		}
		for (name, path) in [
			(&Self::FAVICON_SVG, self.favicon_source()),
			(&Self::FAVICON_DARK_SVG, self.dark_favicon_source()),
		] {
			if let Some(path) = path {
				outputs
					.write(store, self.path(name)?, inputs[path].1.clone())
					.await?;
			}
		}
		let sources = core::iter::once(&self.src)
			.chain(self.additional_sources())
			.map(|path| {
				let (file, bytes) = &inputs[path];
				ProvenanceSource::file(file.clone(), bytes)
			});
		outputs
			.write(
				store,
				self.path(&Self::MANIFEST)?,
				self.manifest(package, &tints, &light.to_hex())?,
			)
			.await?;
		EntityBody::default()
			.with_typed(&Provenance::new(sources))?
			.with_typed(&outputs)
	}

	/// Draws PNG variants, the padded maskable icon and the ICO off the world's thread.
	fn rasters(
		&self,
		bytes: &[u8],
		background: [u8; 4],
		dark: Option<(Vec<u8>, [u8; 4])>,
		favicon: Option<Vec<u8>>,
	) -> Result<Vec<(FwdPath, Vec<u8>)>> {
		let source = IconSource::decode(self, bytes)?;
		let mut rasters = self.png_variants(&source, "", background)?;
		if let Some((dark, background)) = dark {
			let source = IconSource::decode(self, &dark)?;
			rasters.extend(self.png_variants(&source, "-dark", background)?);
		}
		rasters.push((
			self.path(&Self::MASKABLE)?,
			source.padded(Self::LARGEST, background)?,
		));
		let favicon =
			favicon.as_deref().map(IconSource::decode_svg).transpose()?;
		rasters.push((
			self.path(&Self::FAVICON_ICO)?,
			favicon.as_ref().unwrap_or(&source).ico()?,
		));

		rasters.xok()
	}

	/// Render once so the transparent and opaque exports have identical framing.
	fn png_variants(
		&self,
		source: &IconSource,
		suffix: &str,
		background: [u8; 4],
	) -> Result<Vec<(FwdPath, Vec<u8>)>> {
		let mut variants = Vec::new();
		for size in self.png_sizes() {
			let art = source.render(size)?;
			let mut canvas = image::RgbaImage::from_pixel(
				size,
				size,
				image::Rgba(background),
			);
			image::imageops::overlay(&mut canvas, &art, 0, 0);
			variants.push((
				self.path(&FwdPath::new(format!("icon-{size}{suffix}.png"))?)?,
				IconSource::encode_png(&art)?,
			));
			variants.push((
				self.path(&FwdPath::new(format!(
					"icon-{size}{suffix}-background.png"
				))?)?,
				IconSource::encode_png(&canvas)?,
			));
		}
		Ok(variants)
	}

	/// The web app manifest, its icons relative to it since it sits beside
	/// them.
	fn manifest(
		&self,
		package: &PackageConfig,
		tints: &ThemeTints,
		background: &str,
	) -> Result<Vec<u8>> {
		let icon = |name: String, size: u32, purpose: &str| {
			value!({
				"src": name,
				"sizes": format!("{size}x{size}"),
				"type": "image/png",
				"purpose": purpose,
			})
		};
		let mut icons = [192, 512]
			.into_iter()
			.map(|size| icon(format!("icon-{size}.png"), size, "any"))
			.collect::<Vec<_>>();
		icons.push(icon(Self::MASKABLE.to_string(), Self::LARGEST, "maskable"));
		value!({
			"name": &package.title,
			"short_name": &package.title,
			"description": &package.description,
			"start_url": "/",
			"display": "standalone",
			"theme_color": tints.light.as_str(),
			"background_color": background,
			"icons": icons,
		})
		.to_json_pretty()
		.into_bytes()
		.xok()
	}
}

/// A decoded icon source, rendered at each size of the set, and at the size
/// a social card places the logo.
#[cfg(feature = "site_images")]
pub(crate) enum IconSource {
	/// A raster, resized down.
	Raster(image::RgbaImage),
	/// A vector, rasterised at each size.
	Svg(resvg::usvg::Tree),
}

#[cfg(feature = "site_images")]
impl IconSource {
	/// Decode `bytes` as `icon_set`'s source, refusing a raster too small for
	/// the set.
	pub(crate) fn decode(icon_set: &IconSet, bytes: &[u8]) -> Result<Self> {
		if icon_set.is_svg() {
			return Self::decode_svg(bytes);
		}
		let image = image::load_from_memory(bytes)?.into_rgba8();
		let (width, height) = image.dimensions();
		if width.min(height) < IconSet::LARGEST {
			let serves = IconSet::PNG_SIZES
				.iter()
				.rev()
				.find(|size| **size <= width.min(height))
				.map(|size| format!("icon-{size}.png at most"))
				.unwrap_or_else(|| "no size of the set".into());
			let (src, largest) = (&icon_set.src, IconSet::LARGEST);
			bevybail!(
				"icon source `{src}` is {width}x{height}, under the \
				 {largest}x{largest} the set needs: it could serve {serves}"
			);
		}
		Self::Raster(image).xok()
	}

	fn decode_svg(bytes: &[u8]) -> Result<Self> {
		let options = resvg::usvg::Options::default();
		Self::Svg(resvg::usvg::Tree::from_data(bytes, &options)?).xok()
	}

	/// The source fit centered in a `size` square, transparent around a source
	/// that is not square.
	pub(crate) fn render(&self, size: u32) -> Result<image::RgbaImage> {
		match self {
			Self::Raster(image) => {
				let (width, height) = image.dimensions();
				let scale = size as f32 / width.max(height) as f32;
				let fit =
					|side: u32| ((side as f32 * scale).round() as u32).max(1);
				let resized = image::imageops::resize(
					image,
					fit(width),
					fit(height),
					image::imageops::FilterType::Lanczos3,
				);
				let mut canvas = image::RgbaImage::new(size, size);
				image::imageops::overlay(
					&mut canvas,
					&resized,
					((size - resized.width()) / 2).into(),
					((size - resized.height()) / 2).into(),
				);
				canvas.xok()
			}
			Self::Svg(tree) => {
				use resvg::tiny_skia;
				let tree_size = tree.size();
				let scale =
					size as f32 / tree_size.width().max(tree_size.height());
				let mut pixmap = tiny_skia::Pixmap::new(size, size)
					.ok_or_else(|| bevyhow!("no {size}x{size} pixmap"))?;
				resvg::render(
					tree,
					tiny_skia::Transform::from_scale(scale, scale)
						.post_translate(
							(size as f32 - tree_size.width() * scale) / 2.,
							(size as f32 - tree_size.height() * scale) / 2.,
						),
					&mut pixmap.as_mut(),
				);
				// tiny-skia holds premultiplied alpha, an image straight alpha
				let pixels = pixmap
					.pixels()
					.iter()
					.flat_map(|pixel| {
						let color = pixel.demultiply();
						[
							color.red(),
							color.green(),
							color.blue(),
							color.alpha(),
						]
					})
					.collect();
				image::RgbaImage::from_raw(size, size, pixels)
					.ok_or_else(|| bevyhow!("a {size}x{size} raster"))
			}
		}
	}


	/// A `size` square with the source scaled into the safe zone, padded on
	/// `background`, as png: an icon a platform crops to its own shape.
	fn padded(&self, size: u32, background: [u8; 4]) -> Result<Vec<u8>> {
		let art =
			self.render((size as f32 * IconSet::SAFE_ZONE).round() as u32)?;
		let mut canvas =
			image::RgbaImage::from_pixel(size, size, image::Rgba(background));
		let offset = ((size - art.width()) / 2).into();
		image::imageops::overlay(&mut canvas, &art, offset, offset);
		Self::encode_png(&canvas)
	}

	/// `favicon.ico`, each of [`IconSet::ICO_SIZES`] a png frame.
	fn ico(&self) -> Result<Vec<u8>> {
		let frames = IconSet::ICO_SIZES
			.iter()
			.map(|size| -> Result<_> {
				image::codecs::ico::IcoFrame::as_png(
					self.render(*size)?.as_raw(),
					*size,
					*size,
					image::ExtendedColorType::Rgba8,
				)?
				.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		let mut bytes = Vec::new();
		image::codecs::ico::IcoEncoder::new(&mut bytes)
			.encode_images(&frames)?;
		bytes.xok()
	}

	/// `image` as png.
	pub(crate) fn encode_png(image: &image::RgbaImage) -> Result<Vec<u8>> {
		let mut bytes = std::io::Cursor::new(Vec::new());
		image.write_to(&mut bytes, image::ImageFormat::Png)?;
		bytes.into_inner().xok()
	}
}

#[cfg(all(test, feature = "site_images"))]
mod test {
	use super::IconSource;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	const SRC: FwdPath = fwd_path!("branding/logo.png");

	/// A `width` by `height` png, a diagonal gradient so a resize has detail
	/// to lose, its tint `seed`.
	fn png(width: u32, height: u32, seed: u8) -> Vec<u8> {
		let image = image::RgbaImage::from_fn(width, height, |x, y| {
			image::Rgba([(x % 256) as u8, (y % 256) as u8, seed, 255])
		});
		IconSource::encode_png(&image).unwrap()
	}

	/// A world holding the resources a set reads, the theme's tones and the
	/// package.
	fn icon_world() -> World {
		let mut world =
			(AsyncPlugin, material::MaterialStylePlugin).into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<PackageConfig>();
		world.init_resource::<PackageConfig>();
		world
	}

	/// A world declaring the set from [`SRC`] in a temp store holding `source`.
	fn setup(source: Vec<u8>) -> (World, Entity, BlobStore) {
		let mut world = icon_world();
		let store = BlobStore::temp();
		let entity = world.spawn(IconSet::new(SRC)).flush();
		let inserted = store.clone();
		async_ext::block_on(async move {
			inserted.insert(&FwdPath::new(SRC).unwrap(), source).await
		})
		.unwrap();
		(world, entity, store)
	}

	/// [`Derivation::ensure`] in `world`'s async context.
	async fn ensure(
		world: &mut World,
		entity: Entity,
		store: &BlobStore,
	) -> Freshness {
		let store = store.clone();
		world
			.run_async_then(async move |world| {
				Derivation::ensure(&world, entity, &store).await
			})
			.await
			.unwrap()
	}

	/// The outputs the set's document lists.
	async fn outputs(store: &BlobStore) -> DerivationOutputs {
		IconSet::new(SRC)
			.derivation()
			.unwrap()
			.read(store)
			.await
			.unwrap()
			.map(|body| DerivationOutputs::of(&body).unwrap())
			.unwrap()
	}

	/// The image at `path` in `store`.
	async fn image(store: &BlobStore, path: &str) -> image::RgbaImage {
		image::load_from_memory(
			&store.get(&FwdPath::new(path).unwrap()).await.unwrap(),
		)
		.unwrap()
		.into_rgba8()
	}

	// encodes the whole set twice, past the default budget under a loaded
	// debug build
	#[beet_core::test(timeout_ms = 30_000)]
	async fn derives_the_set_idempotently() {
		// wider than tall, so the square icons letterbox it
		let (mut world, entity, store) = setup(png(768, 512, 0));
		ensure(&mut world, entity, &store)
			.await
			.xpect_eq(Freshness::Missing);
		let first = outputs(&store).await;
		first
			.0
			.iter()
			.map(|output| output.path.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"branding/icon-180.png",
				"branding/icon-180-background.png",
				"branding/icon-192.png",
				"branding/icon-192-background.png",
				"branding/icon-512.png",
				"branding/icon-512-background.png",
				"branding/icon-512-maskable.png",
				"branding/favicon.ico",
				"branding/site.webmanifest",
			]);
		ensure(&mut world, entity, &store)
			.await
			.xpect_eq(Freshness::Fresh);
		// a regeneration from the same source writes the same bytes
		store
			.remove(&IconSet::new(SRC).derivation().unwrap().path)
			.await
			.unwrap();
		ensure(&mut world, entity, &store).await;
		outputs(&store).await.xpect_eq(first);
	}

	#[beet_core::test]
	async fn regenerates_a_changed_source() {
		let (mut world, entity, store) = setup(png(512, 512, 0));
		ensure(&mut world, entity, &store).await;
		let first = outputs(&store).await;
		store
			.insert(&FwdPath::new(SRC).unwrap(), png(512, 512, 200))
			.await
			.unwrap();
		ensure(&mut world, entity, &store)
			.await
			.to_string()
			.xpect_eq(format!("file `{SRC}` changed"));
		(outputs(&store).await != first).xpect_true();
	}

	/// A rebrand regenerates the set, whose padding and manifest wear the
	/// theme, though no source changed.
	#[beet_core::test]
	async fn regenerates_a_rebrand() {
		let (mut world, entity, store) = setup(png(512, 512, 0));
		ensure(&mut world, entity, &store).await;
		world.global_mut().insert(Theme {
			primary: Some(Color::srgb_u8(0xaa, 0x22, 0x00)),
			..default()
		});
		world.flush();
		ensure(&mut world, entity, &store)
			.await
			.xpect_eq(Freshness::Revalued(
				DefId::of::<ThemeTones>().as_str().into(),
			));
	}

	#[beet_core::test]
	async fn restores_a_deleted_icon() {
		let (mut world, entity, store) = setup(png(512, 512, 0));
		ensure(&mut world, entity, &store).await;
		let icon = fwd_path!("branding/icon-192.png");
		store.remove(&icon).await.unwrap();
		ensure(&mut world, entity, &store)
			.await
			.xpect_eq(Freshness::OutputMissing(icon.clone()));
		image(&store, "branding/icon-192.png")
			.await
			.dimensions()
			.xpect_eq((192, 192));
	}

	/// The maskable icon pads the art onto the theme background.
	#[beet_core::test]
	async fn pads_the_cropped_icons() {
		let (mut world, entity, store) = setup(png(512, 512, 0));
		ensure(&mut world, entity, &store).await;
		let background = ThemeTones::default()
			.resolve(ColorScheme::Light, material::colors::Background)
			.unwrap()
			.to_srgba()
			.to_u8_array();
		image(&store, "branding/icon-512-maskable.png")
			.await
			.get_pixel(0, 0)
			.0
			.xpect_eq(background);
		image(&store, "branding/icon-512.png")
			.await
			.get_pixel(0, 0)
			.0
			.xpect_eq([0, 0, 0, 255]);
		let manifest = store
			.get(&fwd_path!("branding/site.webmanifest"))
			.await
			.unwrap();
		str::from_utf8(&manifest)
			.unwrap()
			.xpect_contains("\"purpose\": \"maskable\"")
			.xpect_contains(&PackageConfig::default().title.to_string());
	}

	#[beet_core::test]
	async fn refuses_a_small_source() {
		let (mut world, entity, store) = setup(png(200, 300, 0));
		let store = store.clone();
		world
			.run_async_then(async move |world| {
				Derivation::ensure(&world, entity, &store).await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("200x300")
			.xpect_contains("icon-192.png at most");
	}

	/// Every file the head links is one the set wrote.
	#[beet_core::test]
	async fn head_links_match_the_set() {
		let (mut world, entity, store) = setup(png(512, 512, 0));
		ensure(&mut world, entity, &store).await;
		let outputs = outputs(&store).await;
		let icon_set = IconSet::new(SRC);
		for href in icon_set
			.links()
			.unwrap()
			.into_iter()
			.map(|link| link.href)
			.chain([icon_set.manifest_href().unwrap()])
		{
			outputs
				.get(&FwdPath::new(href.trim_start_matches('/')).unwrap())
				.is_some()
				.xpect_true();
		}
	}

	/// An svg source is rasterised at each size and served as itself too.
	#[beet_core::test]
	async fn derives_an_svg_source() {
		const SVG: FwdPath = fwd_path!("branding/logo.svg");
		let mut world = icon_world();
		let store = BlobStore::temp();
		store
			.insert(
				&FwdPath::new(SVG).unwrap(),
				r##"<svg width="150" height="100" xmlns="http://www.w3.org/2000/svg"><rect width="150" height="100" fill="#f00"/></svg>"##,
			)
			.await
			.unwrap();
		let entity = world.spawn(IconSet::new(SVG)).flush();
		ensure(&mut world, entity, &store).await;
		let icon = image(&store, "branding/icon-512.png").await;
		// letterboxed: transparent above the art, red within it
		icon.get_pixel(256, 10).0[3].xpect_eq(0);
		icon.get_pixel(256, 256).0.xpect_eq([255, 0, 0, 255]);
		IconSet::new(SVG).links().unwrap()[1]
			.href
			.xpect_eq("/branding/favicon.svg");
		store
			.exists(&fwd_path!("branding/favicon.svg"))
			.await
			.unwrap()
			.xpect_true();
	}

	#[beet_core::test]
	async fn uses_separate_tab_artwork() {
		const LIGHT: FwdPath = fwd_path!("branding/logo.svg");
		const TAB: FwdPath = fwd_path!("branding/tab-light.svg");
		const TAB_DARK: FwdPath = fwd_path!("branding/tab-dark.svg");
		let svg = |fill: &str| {
			format!(
				r#"<svg viewBox="0 0 16 16" xmlns="http://www.w3.org/2000/svg"><rect width="16" height="16" fill="{fill}"/></svg>"#
			)
		};
		let mut world = icon_world();
		let store = BlobStore::temp();
		for (path, fill) in [(LIGHT, "red"), (TAB, "blue"), (TAB_DARK, "green")]
		{
			store.insert(&path, svg(fill)).await.unwrap();
		}
		let entity = world
			.spawn(IconSet {
				favicon: Some(TAB.into()),
				favicon_dark: Some(TAB_DARK.into()),
				..IconSet::new(LIGHT)
			})
			.flush();
		ensure(&mut world, entity, &store).await;
		for (path, fill) in [
			(fwd_path!("branding/favicon.svg"), "blue"),
			(fwd_path!("branding/favicon-dark.svg"), "green"),
		] {
			store
				.get(&path)
				.await
				.unwrap()
				.xpect_eq(svg(fill).into_bytes());
		}
		image(&store, "branding/favicon.ico")
			.await
			.get_pixel(8, 8)
			.0
			.xpect_eq([0, 0, 255, 255]);
		image(&store, "branding/icon-512.png")
			.await
			.get_pixel(256, 256)
			.0
			.xpect_eq([255, 0, 0, 255]);
		store.insert(&TAB, svg("yellow")).await.unwrap();
		ensure(&mut world, entity, &store)
			.await
			.to_string()
			.xpect_eq(format!("file `{TAB}` changed"));
	}

	/// A `dark` svg is written beside the set and linked as the svg link's
	/// twin, the ico linked first at one exact size so the svg wins the tab.
	#[beet_core::test]
	async fn links_a_dark_favicon() {
		const SVG: FwdPath = fwd_path!("branding/logo.svg");
		const DARK: FwdPath = fwd_path!("branding/logo-dark.svg");
		let svg = |fill: &str| {
			format!(
				r#"<svg viewBox="-16 -20 32 32" xmlns="http://www.w3.org/2000/svg"><rect x="-10" y="-8" width="16" height="12" fill="{fill}"/></svg>"#
			)
		};
		let mut world = icon_world();
		let store = BlobStore::temp();
		store
			.insert(&FwdPath::new(SVG).unwrap(), svg("#fff"))
			.await
			.unwrap();
		store
			.insert(&FwdPath::new(DARK).unwrap(), svg("#000"))
			.await
			.unwrap();
		let icon_set = IconSet::new(SVG).with_dark(DARK);
		let entity = world.spawn(icon_set.clone()).flush();
		ensure(&mut world, entity, &store).await;
		store
			.get(&fwd_path!("branding/favicon-dark.svg"))
			.await
			.unwrap()
			.xpect_eq(svg("#000").into_bytes());
		for (suffix, scheme, fill) in [
			("", ColorScheme::Light, [255; 4]),
			("-dark", ColorScheme::Dark, [0, 0, 0, 255]),
		] {
			let background = ThemeTones::default()
				.resolve(scheme, material::colors::Background)
				.unwrap()
				.to_srgba()
				.to_u8_array();
			for size in [180, 192, 512, 1024] {
				let path = format!("branding/icon-{size}{suffix}");
				let transparent = image(&store, &format!("{path}.png")).await;
				let opaque =
					image(&store, &format!("{path}-background.png")).await;
				transparent.dimensions().xpect_eq((size, size));
				opaque.dimensions().xpect_eq((size, size));
				for (col, row, pixel) in
					opaque.enumerate_pixels().filter(|(col, row, _)| {
						*col == 0
							|| *row == 0 || *col == size - 1
							|| *row == size - 1
					}) {
					transparent.get_pixel(col, row).0.xpect_eq([0; 4]);
					pixel.0.xpect_eq(background);
				}
				transparent.get_pixel(size / 4, size / 2).0.xpect_eq(fill);
				opaque.get_pixel(size / 4, size / 2).0.xpect_eq(fill);
			}
		}
		let links = icon_set.links().unwrap();
		(links[0].mime, links[0].sizes.as_str())
			.xpect_eq(("image/x-icon", "32x32"));
		links[1]
			.dark_href
			.clone()
			.xpect_eq(Some("/branding/favicon-dark.svg".into()));
		// a changed dark drawing regenerates the set
		store
			.insert(&FwdPath::new(DARK).unwrap(), svg("#111"))
			.await
			.unwrap();
		ensure(&mut world, entity, &store)
			.await
			.to_string()
			.xpect_eq(format!("file `{DARK}` changed"));
	}
}
