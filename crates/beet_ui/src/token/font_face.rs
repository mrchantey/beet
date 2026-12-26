//! [`FontFace`], a face text is set in, declared for its scope.
use crate::prelude::*;
#[cfg(feature = "raster")]
use alloc::sync::Arc;
use beet_core::prelude::*;
#[cfg(feature = "raster")]
use beet_net::prelude::*;

/// A face text is set in, declared for its scope as css's `@font-face` is,
/// authored `<FontFace family="Inter" src=["assets/fonts/Inter.woff2",
/// "assets/fonts/Inter.ttf"] weight="100 900"/>`. It lands in its nearest
/// scope's [`RuleSet`], owned by its entity as a `<Token>`'s rule is,
/// and goes with it.
///
/// Each target reads it as it can:
/// - the web writes it into the page's sheet as `@font-face`, each `src` a
///   package path served at its own path, its format from its extension;
/// - a raster (`raster`) reads each TrueType or OpenType `src` from the
///   scope's `BlobStore`, parked on its template so a settle waits for
///   it, and sets text in the faces in scope and no other
///   (`ScopeFonts`), so a picture is the same on every machine;
/// - the terminal sets text in its own cells and reads none.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// FontFace::new("Inter", ["assets/fonts/InterVariable.woff2"])
/// 	.with_weight("100 900")
/// 	.css(false)
/// 	.xpect_contains(
/// 		"src: url(\"/assets/fonts/InterVariable.woff2\") format(\"woff2\");",
/// 	);
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect, SetWith)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[reflect(Component, Default)]
#[component(on_insert = FontFace::on_insert(), on_discard = FontFace::on_discard())]
pub struct FontFace {
	/// The family it is a face of, ie `Inter`.
	pub family: SmolStr,
	/// Its files, package paths each served at its own path, ie
	/// `assets/fonts/InterVariable.woff2`, preferred first. A raster reads
	/// the TrueType and OpenType ones, never a woff.
	pub src: Vec<SmolStr>,
	/// The weights it covers, css's `font-weight`, ie `400` or `100 900`;
	/// unset, `normal`.
	#[set_with(unwrap_option)]
	pub weight: Option<SmolStr>,
	/// Its style, css's `font-style`, ie `italic`; unset, `normal`.
	#[set_with(unwrap_option)]
	pub style: Option<SmolStr>,
}

impl FontFace {
	/// The font tests set text in, a Latin subset of Inter Bold.
	#[cfg(any(test, feature = "testing"))]
	pub const TEST_FONT: &'static [u8] =
		include_bytes!("fixtures/inter-bold-latin.ttf");

	/// A face of `family` in the files `src`.
	pub fn new<T: Into<SmolStr>>(
		family: impl Into<SmolStr>,
		src: impl IntoIterator<Item = T>,
	) -> Self {
		Self {
			family: family.into(),
			src: src.into_iter().map(Into::into).collect(),
			..default()
		}
	}

	/// The `src` a raster reads, its TrueType and OpenType files.
	pub fn raster_src(&self) -> impl Iterator<Item = &SmolStr> {
		self.src.iter().filter(|src| {
			matches!(Self::format(src), Some("truetype" | "opentype"))
		})
	}

	/// This face as a css `@font-face` rule, its text shown as soon as the
	/// page paints and swapped in once the face loads.
	pub fn css(&self, minify: bool) -> String {
		let src = self
			.src
			.iter()
			.map(|src| {
				let url = format!("url(\"/{}\")", src.trim_start_matches('/'));
				match Self::format(src) {
					Some(format) => format!("{url} format(\"{format}\")"),
					None => url,
				}
			})
			.collect::<Vec<_>>()
			.join(", ");
		let declarations = [
			("font-family", format!("\"{}\"", self.family)),
			(
				"font-style",
				self.style.as_deref().unwrap_or("normal").into(),
			),
			(
				"font-weight",
				self.weight.as_deref().unwrap_or("normal").into(),
			),
			("font-display", "swap".into()),
			("src", src),
		];
		match minify {
			true => declarations
				.iter()
				.map(|(key, value)| format!("{key}:{value}"))
				.collect::<Vec<_>>()
				.join(";")
				.xmap(|body| format!("@font-face{{{body}}}")),
			false => declarations
				.iter()
				.map(|(key, value)| format!("  {key}: {value};\n"))
				.collect::<String>()
				.xmap(|body| format!("@font-face {{\n{body}}}")),
		}
	}

	/// The css format of the file `src`, by its extension.
	fn format(src: &str) -> Option<&'static str> {
		match src.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
			"woff2" => Some("woff2"),
			"woff" => Some("woff"),
			"ttf" => Some("truetype"),
			"otf" => Some("opentype"),
			_ => None,
		}
	}

	/// Declares the face in its nearest scope's rule set, and with a raster
	/// loads the files it reads.
	fn on_insert() -> impl FnOnce(DeferredWorld, HookContext) {
		|mut world, cx| {
			let Some(face) = world.get::<Self>(cx.entity).cloned() else {
				return;
			};
			#[cfg(feature = "raster")]
			world.commands().queue(move |world: &mut World| {
				FontFaceBytes::load(world, cx.entity)
			});
			RuleSet::declare_face(&mut world, cx.entity, face);
		}
	}

	fn on_discard() -> impl FnOnce(DeferredWorld, HookContext) {
		|mut world, cx| RuleSet::discard_owned::<Self>(&mut world, cx.entity)
	}
}

/// The TrueType and OpenType files of a [`FontFace`] on its entity, as a
/// raster reads them, loaded from the scope's [`BlobStore`].
#[cfg(feature = "raster")]
#[derive(Debug, Default, Clone, Component)]
pub struct FontFaceBytes(pub Vec<Arc<Vec<u8>>>);

#[cfg(feature = "raster")]
impl FontFaceBytes {
	/// Load the files the face on `entity` reads, parked on its template so
	/// a settle waits for them. A world with no async runtime draws no
	/// rasters off a store, so loads nothing.
	fn load(world: &mut World, entity: Entity) {
		if !world.contains_resource::<AsyncWorld>() {
			return;
		}
		let Ok(mut entity) = world.get_entity_mut(entity) else {
			return;
		};
		let Some(face) = entity.get::<FontFace>().cloned() else {
			return;
		};
		if face.raster_src().next().is_none() {
			return;
		}
		let label = format!("<FontFace family=\"{}\">", face.family);
		if let Err(err) = TemplatePending::park_task(
			&mut entity,
			PendingKind::Passive,
			label,
			async move |entity, guard| {
				let loaded = Self::read(&entity, &face).await;
				let owner = entity.id();
				entity
					.world()
					.with(move |world: &mut World| {
						match loaded {
							Ok(bytes) => {
								if let Ok(mut owner) =
									world.get_entity_mut(owner)
								{
									owner.insert(bytes);
								}
							}
							Err(err) => {
								world.handle_command_error::<()>(err);
							}
						}
						guard.resolve(world);
					})
					.await;
			},
		) {
			world.handle_command_error::<()>(err);
		}
	}

	/// The raster files of `face` read from the store `entity` resolves.
	async fn read(entity: &AsyncEntity, face: &FontFace) -> Result<Self> {
		let store = entity
			.with_state::<AncestorQuery<&BlobStore>, _>(|entity, stores| {
				stores.get(entity).cloned()
			})
			.await?
			.map_err(|_| {
				bevyhow!(
					"`<FontFace family=\"{}\">` has no store to read its \
					 files from",
					face.family
				)
			})?;
		let mut files = Vec::new();
		for src in face.raster_src() {
			let path = FwdPath::new(src.trim_start_matches('/'))?;
			let bytes = store.get(&path).await.map_err(|err| {
				bevyhow!(
					"`<FontFace family=\"{}\">` cannot read `{src}`: {err}",
					face.family
				)
			})?;
			files.push(Arc::new(bytes.to_vec()));
		}
		Self(files).xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn writes_a_font_face_rule() {
		FontFace::new("Inter", [
			"assets/fonts/InterVariable.woff2",
			"assets/fonts/InterVariable.ttf",
		])
		.with_weight("100 900")
		.with_style("italic")
		.css(true)
		.xpect_eq(
			"@font-face{font-family:\"Inter\";font-style:italic;font-weight:100 900;font-display:swap;src:url(\"/assets/fonts/InterVariable.woff2\") format(\"woff2\"), url(\"/assets/fonts/InterVariable.ttf\") format(\"truetype\")}",
		);
	}

	#[beet_core::test]
	fn reads_only_truetype_and_opentype() {
		FontFace::new("Inter", ["a.woff2", "b.ttf", "c.OTF", "d.woff"])
			.raster_src()
			.map(|src| src.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["b.ttf", "c.OTF"]);
	}

	/// A face authored in BSX lands in the rule set its page's sheet bakes,
	/// first, its `style` the face's own rather than an inline style, and
	/// goes with its entity.
	#[cfg(all(feature = "style", feature = "scene"))]
	#[beet_core::test]
	fn writes_a_declared_face_into_the_page_sheet() {
		use crate::style::*;
		use beet_scene::prelude::*;
		let mut world = (material::MaterialStylePlugin::default(), StylePlugin)
			.into_world();
		let body = BsxParser::body(
			&world,
			r#"<FontFace family="Inter" src=["a.woff2"] style="italic"/>"#,
		)
		.unwrap();
		let face = world.spawn_template(body).unwrap().id();
		world.flush();
		let sheet = |world: &mut World| {
			let global = world.global().id();
			world
				.with_state::<StyleQuery, _>(|style| {
					style.build_css(global, &CssBuilder::page(true))
				})
				.unwrap()
		};
		sheet(&mut world).xpect_starts_with(
			"@font-face{font-family:\"Inter\";font-style:italic;",
		);
		world.entity_mut(face).despawn();
		world.flush();
		sheet(&mut world).xnot().xpect_contains("@font-face");
	}
}
