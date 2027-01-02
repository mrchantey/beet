//! The format registry: each [`DocParser`] names the media types it reads and
//! turns their bytes into a [`ParsedDocument`], and [`DocParsers`] is the one place
//! a format's parser is chosen, the parsing counterpart of `beet_ui`'s
//! `DocRenderers`.
//!
//! What a parser reads is a scene document: a document compiled into a scene,
//! strictly upstream of it and never written back from a running world. The
//! distinction from a [`Record`], the value a widget binds to, is stated
//! once, in the `record` module docs.
//!
//! A parser touches no world: bytes in, scene body out, with where each entity
//! of it was written beside it ([`SourceMap`]), and everything after
//! the body is one pipeline that knows nothing of the format it came from.
//!
//! [`ScenePlugin`] registers the base formats, and `beet_ui` adds the office
//! formats and mermaid. A file whose media type has no parser is loaded as its
//! blob.

use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use core::any::Any;

/// Reads the bytes of the media types it names into a [`ParsedDocument`],
/// touching no world. Registered in [`DocParsers`] by installing it,
/// `app.install(ExampleParser)`; its [`Installer`] impl, a
/// supertrait so no parser skips it, forwards to [`DocParsers::register_on`].
///
/// The registry clones the registered instance for every parse, so its
/// configuration is set once at registration. A parser with an intermediate
/// of its own (a markup syntax tree) exposes it as its own method, so a tool
/// may stop there; the trait knows only bytes in, scene body out.
///
/// A format with positions fills the document's [`SourceMap`], and an error it
/// raises somewhere in particular is a [`SourceError`].
pub trait DocParser: 'static + Send + Sync + Clone + Installer {
	/// The media types this parser reads, preferred first.
	fn media_types(&self) -> Vec<MediaType>;

	/// What a markdown fence naming this format becomes when it does not say:
	/// a diagram is drawn, a sample of markup stays code.
	fn fence_render(&self) -> FenceRender { FenceRender::Code }

	/// Configure this parse with what a fence says beyond its format and
	/// `render`, ie `form=text` of ```` ```mermaid form=text ````, on the clone
	/// that parses it. A format taking no params refuses any.
	fn configure(&mut self, params: &FenceParams) -> Result {
		params.assert_empty()
	}

	/// How many bytes of memory a byte of this format takes to compile, at
	/// the most a compile holds at once: measured on a document dense with
	/// structure, one of plain prose costing about a quarter. A parser that
	/// states none is taken to build an entity every few bytes, as markdown
	/// does.
	const MEMORY_PER_BYTE: u64 = 144;

	/// How many bytes of memory compiling `bytes` takes at the most, asked
	/// before they are parsed so a document this process has no room for is
	/// refused rather than running it out: [`MEMORY_PER_BYTE`] of its length,
	/// a format that unpacks reading the size it unpacks to.
	///
	/// [`MEMORY_PER_BYTE`]: Self::MEMORY_PER_BYTE
	fn memory(&self, bytes: &MediaBytes) -> Result<u64, ParseError> {
		(bytes.len() as u64 * Self::MEMORY_PER_BYTE).xok()
	}

	/// Bytes of one of those media types to a scene body and where it was
	/// written, touching no world.
	/// `parsers` is the registry this was chosen from, what a format that
	/// names things lowers against: its [types](DocParsers::types) and the
	/// formats it embeds ([`get`](DocParsers::get)).
	fn parse(
		&mut self,
		bytes: &MediaBytes,
		parsers: &DocParsers,
	) -> Result<ParsedDocument, ParseError>;
}

/// Every [`DocParser`] this world reads.
///
/// A parser is installed by value, `app.install(ExampleParser)`. For an
/// overlapping media type the parser registered last wins, so a downstream
/// crate replaces a base format by registering its own, a
/// [base parser](Self::register_base) ranking behind every other whenever it
/// arrives. A text type with no parser of its own falls back to the
/// [`MediaType::Text`] parser, since any text reads as a single text entity.
///
/// It carries what every lowering reads with no world: the type registry names
/// resolve against, the [`DefIds`] each resolved type is written under, and
/// the component a document's unsectioned metadata declares. What a format
/// reads of another it embeds, ie markdown of BSX's directives, is that
/// format's registered parser ([`get`](Self::get)).
#[derive(Clone, Resource)]
pub struct DocParsers {
	parsers: Vec<Arc<dyn ErasedDocParser>>,
	types: AppTypeRegistry,
	def_ids: DefIds,
	metadata_type: ReflectName,
}

/// No parsers and no types, so nothing reads and every name is unregistered
/// until it reaches a world.
impl Default for DocParsers {
	fn default() -> Self {
		Self {
			parsers: default(),
			types: default(),
			def_ids: default(),
			metadata_type: ReflectName::new(DocMeta::short_type_path()),
		}
	}
}

impl DocParsers {
	/// Register `parser`, answering its media types ahead of any parser
	/// registered before it.
	pub fn register(&mut self, parser: impl DocParser) -> &mut Self {
		self.parsers.push(Arc::new(parser));
		self
	}

	/// Register `parser` behind every other, so one registered before it still
	/// answers for their shared media types.
	pub fn register_base(&mut self, parser: impl DocParser) -> &mut Self {
		self.parsers.insert(0, Arc::new(parser));
		self
	}

	/// [`register`](Self::register) `parser` in `app`'s registry, the body of
	/// every [`DocParser`]'s [`Installer`] impl.
	pub fn register_on(app: &mut App, parser: impl DocParser) {
		app.world_mut()
			.get_resource_or_init::<Self>()
			.register(parser);
	}

	/// The types a markup lowering resolves names against: a world's own where
	/// this came from one ([`of`](Self::of)), else none.
	pub fn types(&self) -> &AppTypeRegistry { &self.types }

	/// The def id of each of [`types`](Self::types), a scene body's keys: a
	/// world's own where this came from one ([`of`](Self::of)).
	pub fn def_ids(&self) -> &DefIds { &self.def_ids }

	/// The component a document's unsectioned metadata declares, ie a
	/// markdown page's frontmatter keys:
	/// [`DocMeta`] until a plugin names its own. Named
	/// as markup writes it, its short type path, so a lowering with no type
	/// registered holds it by that name and never by a type path.
	pub fn metadata_type(&self) -> &ReflectName { &self.metadata_type }

	/// Declare unsectioned metadata as the component `metadata_type` names.
	pub fn with_metadata_type(
		mut self,
		metadata_type: impl Into<ReflectName>,
	) -> Self {
		self.set_metadata_type(metadata_type);
		self
	}

	/// Declare unsectioned metadata as the component `metadata_type` names.
	pub fn set_metadata_type(
		&mut self,
		metadata_type: impl Into<ReflectName>,
	) -> &mut Self {
		self.metadata_type = metadata_type.into();
		self
	}

	/// These parsers reading `declared` as the one set of types declared by
	/// schema alone, ie a package's own ([`DefIds::with_declared`]).
	pub fn with_declared(
		mut self,
		declared: impl IntoIterator<Item = (DefId, ValueSchema)>,
	) -> Self {
		self.def_ids = self.def_ids.with_declared(declared);
		self
	}

	/// The parser of type `T` registered last, ie the BSX parser whose
	/// directives markdown's embedded markup reads.
	pub fn get<T: DocParser>(&self) -> Option<&T> {
		self.parsers
			.iter()
			.rev()
			.find_map(|parser| parser.as_any().downcast_ref::<T>())
	}

	/// Edit the parser of type `T` registered last, registering its default as
	/// a [base](Self::register_base) where there is none.
	pub fn edit<T: DocParser + Default>(
		&mut self,
		edit: impl FnOnce(&mut T),
	) -> &mut Self {
		let index = self
			.parsers
			.iter()
			.rposition(|parser| parser.as_any().is::<T>());
		let mut parser = index
			.and_then(|index| {
				self.parsers[index].as_any().downcast_ref::<T>().cloned()
			})
			.unwrap_or_default();
		edit(&mut parser);
		match index {
			Some(index) => self.parsers[index] = Arc::new(parser),
			None => self.parsers.insert(0, Arc::new(parser)),
		}
		self
	}

	/// Every media type a registered parser reads, in registration order.
	pub fn available(&self) -> Vec<MediaType> {
		let mut available = Vec::new();
		for media_type in
			self.parsers.iter().flat_map(|parser| parser.media_types())
		{
			if !available.contains(&media_type) {
				available.push(media_type);
			}
		}
		available
	}

	/// Whether a parser reads `media_type` itself, a text type's fallback to
	/// plain text aside.
	pub fn reads(&self, media_type: &MediaType) -> bool {
		self.parsers
			.iter()
			.any(|parser| parser.media_types().contains(media_type))
	}

	/// What a fence naming `media_type` becomes when it does not say, `None`
	/// when no parser reads the type ([`DocParser::fence_render`]).
	pub fn fence_render(&self, media_type: &MediaType) -> Option<FenceRender> {
		self.reads(media_type)
			.then(|| self.choose(media_type).ok())
			.flatten()
			.map(|parser| parser.fence_render())
	}

	/// `bytes` through the parser their media type selects, an error's place
	/// an offset in them: what a document embedding another reads it by.
	pub fn parse(
		&self,
		bytes: &MediaBytes,
	) -> Result<ParsedDocument, ParseError> {
		self.choose(bytes.media_type())?.parse(bytes, self, None)
	}

	/// [`parse`](Self::parse), refusing an [`UnsettledMerge`].
	fn parse_settled(
		&self,
		bytes: &MediaBytes,
	) -> Result<ParsedDocument, ParseError> {
		Self::settled(bytes, self.parse(bytes))
	}

	/// What `bytes` `parsed` as, unless they hold an [`UnsettledMerge`]: why
	/// they did not read, where they did not, and a mistake where they did, but
	/// for a format whose own grammar took the marks, ie in a string of it.
	fn settled(
		bytes: &MediaBytes,
		parsed: Result<ParsedDocument, ParseError>,
	) -> Result<ParsedDocument, ParseError> {
		let media_type = bytes.media_type();
		let reads_any_text = matches!(
			media_type,
			MediaType::Text
				| MediaType::Markdown
				| MediaType::Mdx
				| MediaType::Html
				| MediaType::Xml
				| MediaType::Bsx
		);
		let merge = match &parsed {
			Err(ParseError::UnsupportedType { .. }) => None,
			Ok(_) if !reads_any_text => None,
			_ => bytes
				.as_utf8()
				.ok()
				.and_then(|text| UnsettledMerge::find(text, media_type)),
		};
		match merge {
			Some(offset) => {
				Err(SourceError::located(UnsettledMerge.into(), offset).into())
			}
			None => parsed,
		}
	}

	/// `bytes` as a fence holds them, the parser their media type selects
	/// [configured](DocParser::configure) with `params`.
	pub fn parse_fence(
		&self,
		bytes: &MediaBytes,
		params: &FenceParams,
	) -> Result<ParsedDocument, ParseError> {
		self.choose(bytes.media_type())?
			.parse(bytes, self, Some(params))
	}

	/// The document `bytes` are, the file at `path` of its package where it
	/// has one, through the parser their media type selects.
	///
	/// ## Errors
	/// Errors naming `path:line:col` when the document does not read, as much
	/// of it as is known, and when it holds an [`UnsettledMerge`].
	pub fn read(
		&self,
		bytes: &MediaBytes,
		path: Option<&FwdPath>,
	) -> Result<DocumentSource, ParseError> {
		match self.parse_settled(bytes) {
			Ok(document) => {
				DocumentSource::new(path.cloned(), bytes.clone(), document)
					.xok()
			}
			Err(error) => Err(error.locate(bytes, path)),
		}
	}

	/// `bytes` as a scene body, through the parser their media type selects.
	pub fn body(&self, bytes: &MediaBytes) -> Result<SceneBody, ParseError> {
		match self.parse_settled(bytes) {
			Ok(document) => document.body.xok(),
			Err(error) => Err(error.locate(bytes, None)),
		}
	}

	/// The components `bytes`, the document at `path` of its package where it
	/// has one, declares at its root, ie a markdown
	/// page's frontmatter or a BSX page's root spreads
	/// ([`EntityBody::declarations`]).
	///
	/// Nothing is spawned, so a route scan knows a page's title, order and
	/// slug without building its content. A media type no parser reads
	/// declares nothing; a source that does not parse is an error, since the
	/// same bytes are about to be parsed for real.
	pub fn root_components(
		&self,
		bytes: &MediaBytes,
		path: Option<&FwdPath>,
	) -> Result<EntityBody> {
		match self.choose(bytes.media_type()) {
			Ok(parser) => {
				let body =
					Self::settled(bytes, parser.parse(bytes, self, None))
						.map_err(|error| error.locate(bytes, path))?
						.body;
				SceneMetaHoist::root(&body)
					.and_then(|root| body.entities.get(root))
					.map(EntityBody::declarations)
					.unwrap_or_default()
					.xok()
			}
			Err(_) => EntityBody::default().xok(),
		}
	}

	/// The [`DocParsers`] of `world`, cloned out for an async scan, lowering
	/// against its types.
	pub fn of(world: &World) -> Self {
		let mut parsers =
			world.get_resource::<Self>().cloned().unwrap_or_default();
		if let Some(types) = world.get_resource::<AppTypeRegistry>() {
			parsers.types = types.clone();
		}
		if let Some(def_ids) = world.get_resource::<DefIds>() {
			parsers.def_ids = def_ids.clone();
		}
		parsers
	}

	/// How much a parse takes before the platform is asked whether it fits: a
	/// page read on a request asks nothing.
	const ALWAYS_FITS: u64 = 32 * 1024 * 1024;

	/// Refuse `bytes` where compiling them takes `needed` bytes of memory and
	/// this process has fewer left, `free`. Where the platform does not say
	/// how many it has, nothing is refused.
	///
	/// ## Errors
	/// A [`DocumentTooLarge`] where it is refused.
	fn assert_fits(
		bytes: &MediaBytes,
		needed: u64,
		free: Option<u64>,
	) -> Result<(), DocumentTooLarge> {
		match free.filter(|free| *free < needed) {
			Some(free) => Err(DocumentTooLarge {
				size: bytes.len() as u64,
				needed,
				free,
			}),
			None => Ok(()),
		}
	}

	/// The parser reading `media_type`, the last registered winning, falling
	/// back to the plain text parser for any other text type.
	fn choose(
		&self,
		media_type: &MediaType,
	) -> Result<Arc<dyn ErasedDocParser>, ParseError> {
		let find = |media_type: &MediaType| {
			self.parsers
				.iter()
				.rev()
				.find(|parser| parser.media_types().contains(media_type))
				.cloned()
		};
		find(media_type)
			.or_else(|| {
				media_type
					.is_text()
					.then(|| find(&MediaType::Text))
					.flatten()
			})
			.ok_or_else(|| ParseError::UnsupportedType {
				unsupported: media_type.clone(),
				supported: self.available(),
			})
	}
}

/// The object-safe face of a [`DocParser`], which a registry can hold.
/// The refusal of a document this process has no memory to compile, raised
/// before it is parsed. It says nothing of the document but its size, which a
/// larger machine reads.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
	"a document of {:.1} MiB takes up to {:.0} MiB of memory to compile, and \
	 this process has {:.0} MiB left: split it into smaller ones, or compile \
	 it where there is more",
	DocumentTooLarge::mib(*.size), DocumentTooLarge::mib(*.needed),
	DocumentTooLarge::mib(*.free)
)]
pub struct DocumentTooLarge {
	/// How many bytes the document is.
	pub size: u64,
	/// How many bytes of memory compiling it takes at the most.
	pub needed: u64,
	/// How many this process had left.
	pub free: u64,
}

impl DocumentTooLarge {
	/// The refusal `err` is, the document's path put before it or not.
	pub fn of(err: &BevyError) -> Option<&Self> {
		err.downcast_ref::<Self>().or_else(|| {
			match err.downcast_ref::<ParseError>()? {
				ParseError::At { error, .. } | ParseError::Other(error) => {
					error.downcast_ref()
				}
				ParseError::UnsupportedType { .. } => None,
			}
		})
	}

	fn mib(bytes: u64) -> f64 { bytes as f64 / (1024. * 1024.) }
}

trait ErasedDocParser: 'static + Send + Sync {
	fn as_any(&self) -> &dyn Any;
	fn media_types(&self) -> Vec<MediaType>;
	fn fence_render(&self) -> FenceRender;
	/// Parse with a clone of this parser, configured by `params` where a
	/// fence gives some.
	fn parse(
		&self,
		bytes: &MediaBytes,
		parsers: &DocParsers,
		params: Option<&FenceParams>,
	) -> Result<ParsedDocument, ParseError>;
}

impl<T: DocParser> ErasedDocParser for T {
	fn as_any(&self) -> &dyn Any { self }

	fn media_types(&self) -> Vec<MediaType> { DocParser::media_types(self) }

	fn fence_render(&self) -> FenceRender { DocParser::fence_render(self) }

	fn parse(
		&self,
		bytes: &MediaBytes,
		parsers: &DocParsers,
		params: Option<&FenceParams>,
	) -> Result<ParsedDocument, ParseError> {
		let mut parser = self.clone();
		if let Some(params) = params {
			parser.configure(params)?;
		}
		let needed = DocParser::memory(&parser, bytes)?;
		if needed > DocParsers::ALWAYS_FITS {
			DocParsers::assert_fits(bytes, needed, memory_ext::free())
				.map_err(BevyError::from)?;
		}
		DocParser::parse(&mut parser, bytes, parsers)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// REGRESSION: a merge nobody settled was called a mistake in the writing,
	/// or shown to whoever read the page.
	#[beet_core::test]
	fn refuses_an_unsettled_merge() {
		let parsers = ScenePlugin::parsers();
		let marks = "<<<<<<< HEAD\none\n=======\ntwo\n>>>>>>> robin\n";
		let refused = |bytes: MediaBytes| {
			parsers
				.read(&bytes, Some(&fwd_path!("page")))
				.unwrap_err()
				.to_string()
		};
		for (bytes, place) in [
			(
				MediaBytes::new_markdown(format!("# Sow\n\n{marks}")),
				"page:3:1",
			),
			// where its format would refuse something else first
			(
				MediaBytes::new_markdown(format!(
					"+++\ntitle = \"Sow\"\n{marks}+++\n"
				)),
				"page:3:1",
			),
			(
				MediaBytes::new_bsx(format!("<p>a</p>\n{marks}")),
				"page:2:1",
			),
			(MediaBytes::new_text(marks), "page:1:1"),
			(
				MediaBytes::new_str(
					MediaType::Toml,
					&format!("a = 1\n{marks}"),
				),
				"page:2:1",
			),
		] {
			refused(bytes)
				.xpect_starts_with(place)
				.xpect_contains("a Git merge starts here");
		}
		// one shown as code is the document's own words
		parsers
			.read(
				&MediaBytes::new_markdown(format!("```\n{marks}```\n")),
				None,
			)
			.xpect_ok();
	}

	#[beet_core::test]
	fn refuses_what_does_not_fit() {
		const MIB: u64 = 1024 * 1024;
		let bytes = MediaBytes::new_text("a".repeat(2 * MIB as usize));
		let fits = |free| DocParsers::assert_fits(&bytes, 288 * MIB, free);
		fits(Some(288 * MIB)).xpect_ok();
		// a platform that does not say refuses nothing
		fits(None).xpect_ok();
		fits(Some(100 * MIB))
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"a document of 2.0 MiB takes up to 288 MiB of memory to compile, \
			 and this process has 100 MiB left",
			);
	}
}
