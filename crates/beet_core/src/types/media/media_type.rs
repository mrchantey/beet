//! Media type classification for HTTP content negotiation.
//!
//! [`MediaType`] represents common IANA media types used in HTTP
//! `Content-Type` and `Accept` headers. The term "media type" is the
//! current IANA standard, replacing the older "MIME type" terminology.
//! [MDN - Media Types](https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/MIME_types)

use crate::prelude::*;

/// Common media types used in HTTP exchange.
///
/// ## Choosing a name
///
/// `text/*` is for content a person reads as written (prose, source code),
/// `application/*` for content a program reads, which is nearly every
/// structured format, json and yaml included. A format with a registered name
/// takes it; an unregistered one sits in the vendor tree
/// (`application/vnd.postcard`, beet's own `application/vnd.beet.bsx`), never behind an `x-` prefix. A
/// superseded spelling, ie `application/x-yaml`, parses as [`MediaType::Other`].
#[derive(
	Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[reflect(Default)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub enum MediaType {
	/// `application/octet-stream` — raw bytes, the default.
	#[default]
	Bytes,
	/// `text/plain`
	Text,
	/// `text/html`
	Html,
	/// `application/xml` or `text/xml`
	Xml,
	/// `application/json`
	Json,
	/// `application/jsonl`, one JSON value per line (`jsonl_ext`)
	Jsonl,
	/// `application/manifest+json` — the web app manifest a `<link
	/// rel="manifest">` names.
	WebManifest,
	/// `application/vnd.postcard`
	Postcard,
	/// `application/vnd.ipld.dag-cbor`, the canonical CBOR an atproto repo
	/// stores and hashes a record as.
	DagCbor,
	/// `application/vnd.automerge`, an Automerge document: a structured value
	/// in CRDT form that two devices edit apart and merge (`automerge_ext`).
	Automerge,
	/// `application/vnd.dasl.star`, a STAR archive: DASL's streamable framing
	/// of a metadata map then ordered key/value pairs, the archive a space
	/// repo is served as. A format whose name fixes it, so no serde format.
	Star,
	/// `text/markdown`
	Markdown,
	/// `text/mdx`, markdown whose text holds BSX expressions.
	Mdx,
	/// `application/vnd.beet.bsx`, Beet Scripting XML, the `.bsx` template
	/// format.
	Bsx,
	/// `text/event-stream` — Server-Sent Events.
	EventStream,
	/// `text/css`
	Css,
	/// `text/vtt`, WebVTT captions and subtitles.
	Vtt,
	/// `text/x-diff`, a unified diff or git patch, ie `changes.patch`.
	Diff,
	/// `application/javascript`
	Javascript,
	/// `image/png`
	Png,
	/// `image/jpeg`
	Jpeg,
	/// `image/gif`
	Gif,
	/// `image/webp`
	Webp,
	/// `image/svg+xml`
	Svg,
	/// `image/vnd.microsoft.icon`
	Ico,
	/// `image/avif`
	Avif,
	/// `image/bmp`
	Bmp,
	/// `image/tiff`
	Tiff,
	/// `application/pdf`
	Pdf,
	/// A Word file,
	/// `application/vnd.openxmlformats-officedocument.wordprocessingml.document`
	Docx,
	/// A workbook,
	/// `application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`
	Xlsx,
	/// A slide deck,
	/// `application/vnd.openxmlformats-officedocument.presentationml.presentation`
	Pptx,
	/// `application/zip`
	Zip,
	/// `application/gzip`
	Gzip,
	/// `application/zstd`
	Zstd,
	/// `application/x-tar`
	Tar,
	/// `application/wasm`
	Wasm,
	/// `font/woff`
	Woff,
	/// `font/woff2`
	Woff2,
	/// `font/ttf`
	Ttf,
	/// `font/otf`
	Otf,
	/// `audio/mpeg`
	Mp3,
	/// `audio/ogg`
	Ogg,
	/// `audio/wav`
	Wav,
	/// `audio/flac`
	Flac,
	/// `audio/aac`
	Aac,
	/// `audio/webm`
	AudioWebm,
	/// `video/mp4`
	Mp4,
	/// `video/webm`
	VideoWebm,
	/// `video/ogg`
	VideoOgg,
	/// `application/yaml` (RFC 9512)
	Yaml,
	/// `text/csv`
	Csv,
	/// `text/uri-list`
	Url,
	/// `application/toml`
	Toml,
	/// `application/x-www-form-urlencoded`
	FormUrlEncoded,
	/// `multipart/form-data`
	FormData,
	/// `multipart/mixed` (RFC 2046), several bodies in one, each part its own
	/// `Content-Type`.
	MultipartMixed,
	/// `application/protobuf`
	Protobuf,
	/// `application/msgpack`
	MessagePack,
	/// `application/x-sh`
	Shell,
	/// `text/x-rust`
	Rust,
	/// `text/x-python`
	Python,
	/// `application/x-typescript`
	TypeScript,
	/// `text/x-c`
	C,
	/// `text/x-c++`
	Cpp,
	/// `text/x-java`
	Java,
	/// `application/sql`
	Sql,
	/// `application/graphql`
	GraphQl,
	// Custom types
	/// `text/ansi-term`, plaintext annotated with
	/// Ansi escape sequences for pretty terminal output
	AnsiTerm,
	/// `text/vnd.beet.charcell`, plain text laid out as a terminal paints
	/// it, each row a line, with no escape sequences: the deterministic,
	/// diffable render of a page
	Charcell,
	/// `image/vnd.beet.pixel+png`, a png of a page laid out and painted as
	/// a pixel panel paints it, its text in a bitmap face: the
	/// deterministic picture of a page on a screen
	PixelPng,
	/// An unrecognized media type, which must not be an exact
	/// match for the content type of any other variant
	Other(SmolStr),
}

impl MediaType {
	// ── Canonical strings ──────────────────────────────────────────
	const JSON: &'static str = "application/json";
	const JSONL: &'static str = "application/jsonl";
	const POSTCARD: &'static str = "application/vnd.postcard";
	const DAG_CBOR: &'static str = "application/vnd.ipld.dag-cbor";
	const AUTOMERGE: &'static str = "application/vnd.automerge";
	const STAR: &'static str = "application/vnd.dasl.star";
	const TEXT: &'static str = "text/plain";
	const HTML: &'static str = "text/html";
	const XML: &'static str = "application/xml";
	const MARKDOWN: &'static str = "text/markdown";
	const MDX: &'static str = "text/mdx";
	const BSX: &'static str = "application/vnd.beet.bsx";
	const BYTES: &'static str = "application/octet-stream";
	const EVENT_STREAM: &'static str = "text/event-stream";
	const CSS: &'static str = "text/css";
	const VTT: &'static str = "text/vtt";
	const DIFF: &'static str = "text/x-diff";
	const JAVASCRIPT: &'static str = "application/javascript";
	const PNG: &'static str = "image/png";
	const JPEG: &'static str = "image/jpeg";
	const GIF: &'static str = "image/gif";
	const WEBP: &'static str = "image/webp";
	const SVG: &'static str = "image/svg+xml";
	const ICO: &'static str = "image/vnd.microsoft.icon";
	const AVIF: &'static str = "image/avif";
	const BMP: &'static str = "image/bmp";
	const TIFF: &'static str = "image/tiff";
	const PDF: &'static str = "application/pdf";
	const DOCX: &'static str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
	const XLSX: &'static str =
		"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
	const PPTX: &'static str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
	const ZIP: &'static str = "application/zip";
	const GZIP: &'static str = "application/gzip";
	const ZSTD: &'static str = "application/zstd";
	const TAR: &'static str = "application/x-tar";
	const WASM: &'static str = "application/wasm";
	const WEB_MANIFEST: &'static str = "application/manifest+json";
	const WOFF: &'static str = "font/woff";
	const WOFF2: &'static str = "font/woff2";
	const TTF: &'static str = "font/ttf";
	const OTF: &'static str = "font/otf";
	const MP3: &'static str = "audio/mpeg";
	const OGG: &'static str = "audio/ogg";
	const WAV: &'static str = "audio/wav";
	const FLAC: &'static str = "audio/flac";
	const AAC: &'static str = "audio/aac";
	const AUDIO_WEBM: &'static str = "audio/webm";
	const MP4: &'static str = "video/mp4";
	const VIDEO_WEBM: &'static str = "video/webm";
	const VIDEO_OGG: &'static str = "video/ogg";
	const URL: &'static str = "text/uri-list";
	const TOML: &'static str = "application/toml";
	const FORM_URL_ENCODED: &'static str = "application/x-www-form-urlencoded";
	const FORM_DATA: &'static str = "multipart/form-data";
	const MULTIPART_MIXED: &'static str = "multipart/mixed";
	const PROTOBUF: &'static str = "application/protobuf";
	const MESSAGE_PACK: &'static str = "application/msgpack";
	const SHELL: &'static str = "application/x-sh";
	const RUST: &'static str = "text/x-rust";
	const PYTHON: &'static str = "text/x-python";
	const TYPESCRIPT: &'static str = "application/x-typescript";
	const C_LANG: &'static str = "text/x-c";
	const CPP_LANG: &'static str = "text/x-c++";
	const JAVA: &'static str = "text/x-java";
	const YAML: &'static str = "application/yaml";
	const CSV: &'static str = "text/csv";
	const SQL: &'static str = "application/sql";
	const GRAPHQL: &'static str = "application/graphql";
	const ANSI_TERM: &'static str = "text/ansi-term";
	const CHARCELL: &'static str = "text/vnd.beet.charcell";
	const PIXEL_PNG: &'static str = "image/vnd.beet.pixel+png";

	/// Parse a list of media types from an `Accept` header string, which may
	/// contain multiple comma-separated media types with optional parameters.
	pub fn from_accepts(accepts: &str) -> Vec<Self> {
		accepts
			.split(',')
			.map(|s| Self::from_content_type(s.trim()))
			.collect()
	}

	/// Parse a media type from a content-type string.
	///
	/// Strips parameters like `; charset=utf-8` before matching, in any case,
	/// as a browser does.
	pub fn from_content_type(content_type: &str) -> Self {
		let raw = content_type
			.split(';')
			.next()
			.unwrap_or(content_type)
			.trim()
			.to_ascii_lowercase();
		match raw.as_str() {
			// the Office types first, since their long names carry `xml`
			val if val.contains(Self::DOCX) => MediaType::Docx,
			val if val.contains(Self::XLSX) => MediaType::Xlsx,
			val if val.contains(Self::PPTX) => MediaType::Pptx,
			val if val.contains(Self::WEB_MANIFEST) => MediaType::WebManifest,
			// before json, whose name is a prefix of it
			val if val.contains(Self::JSONL) => MediaType::Jsonl,
			val if val.contains(Self::JSON) => MediaType::Json,
			val if val.contains(Self::POSTCARD) => MediaType::Postcard,
			val if val.contains(Self::DAG_CBOR) => MediaType::DagCbor,
			val if val.contains(Self::AUTOMERGE) => MediaType::Automerge,
			val if val.contains(Self::STAR) => MediaType::Star,
			val if val.contains(Self::HTML) => MediaType::Html,
			val if val.contains(Self::BSX) => MediaType::Bsx,
			val if val.contains(Self::MARKDOWN) => MediaType::Markdown,
			val if val.contains(Self::MDX) => MediaType::Mdx,
			val if val.contains(Self::EVENT_STREAM) => MediaType::EventStream,
			val if val.contains("text/xml") || val.contains(Self::XML) => {
				MediaType::Xml
			}
			val if val.contains(Self::SVG) => MediaType::Svg,
			val if val.contains(Self::TEXT) => MediaType::Text,
			val if val.contains(Self::BYTES) => MediaType::Bytes,
			val if val.contains(Self::CSS) => MediaType::Css,
			val if val.contains(Self::VTT) => MediaType::Vtt,
			val if val.contains(Self::DIFF) || val.contains("text/x-patch") => {
				MediaType::Diff
			}
			val if val.contains(Self::JAVASCRIPT) => MediaType::Javascript,
			val if val.contains(Self::PNG) => MediaType::Png,
			val if val.contains(Self::JPEG) => MediaType::Jpeg,
			val if val.contains(Self::GIF) => MediaType::Gif,
			val if val.contains(Self::WEBP) => MediaType::Webp,
			val if val.contains(Self::ICO) => MediaType::Ico,
			val if val.contains(Self::AVIF) => MediaType::Avif,
			val if val.contains(Self::BMP) => MediaType::Bmp,
			val if val.contains(Self::TIFF) => MediaType::Tiff,
			val if val.contains(Self::PDF) => MediaType::Pdf,
			val if val.contains(Self::ZIP) => MediaType::Zip,
			val if val.contains(Self::GZIP) => MediaType::Gzip,
			val if val.contains(Self::ZSTD) => MediaType::Zstd,
			val if val.contains(Self::TAR) => MediaType::Tar,
			val if val.contains(Self::WASM) => MediaType::Wasm,
			val if val.contains(Self::WOFF2) => MediaType::Woff2,
			val if val.contains(Self::WOFF) => MediaType::Woff,
			val if val.contains(Self::TTF) => MediaType::Ttf,
			val if val.contains(Self::OTF) => MediaType::Otf,
			val if val.contains(Self::MP3) => MediaType::Mp3,
			val if val.contains(Self::FLAC) => MediaType::Flac,
			val if val.contains(Self::AAC) => MediaType::Aac,
			val if val.contains(Self::AUDIO_WEBM) => MediaType::AudioWebm,
			val if val.contains(Self::OGG) => MediaType::Ogg,
			val if val.contains(Self::WAV) => MediaType::Wav,
			val if val.contains(Self::MP4) => MediaType::Mp4,
			val if val.contains(Self::VIDEO_WEBM) => MediaType::VideoWebm,
			val if val.contains(Self::VIDEO_OGG) => MediaType::VideoOgg,
			val if val.contains(Self::YAML) => MediaType::Yaml,
			val if val.contains(Self::CSV) => MediaType::Csv,
			val if val.contains(Self::URL) => MediaType::Url,
			val if val.contains(Self::TOML) => MediaType::Toml,
			val if val.contains(Self::FORM_URL_ENCODED) => {
				MediaType::FormUrlEncoded
			}
			val if val.contains(Self::FORM_DATA) => MediaType::FormData,
			val if val.contains(Self::MULTIPART_MIXED) => {
				MediaType::MultipartMixed
			}
			val if val.contains(Self::PROTOBUF) => MediaType::Protobuf,
			val if val.contains(Self::MESSAGE_PACK) => MediaType::MessagePack,
			val if val.contains(Self::SHELL) => MediaType::Shell,
			val if val.contains(Self::RUST) => MediaType::Rust,
			val if val.contains(Self::PYTHON) => MediaType::Python,
			val if val.contains(Self::TYPESCRIPT) => MediaType::TypeScript,
			val if val.contains(Self::CPP_LANG) => MediaType::Cpp,
			val if val.contains(Self::C_LANG) => MediaType::C,
			val if val.contains(Self::JAVA) => MediaType::Java,
			val if val.contains(Self::SQL) => MediaType::Sql,
			val if val.contains(Self::GRAPHQL) => MediaType::GraphQl,
			val if val.contains(Self::ANSI_TERM) => MediaType::AnsiTerm,
			val if val.contains(Self::CHARCELL) => MediaType::Charcell,
			val if val.contains(Self::PIXEL_PNG) => MediaType::PixelPng,
			other => MediaType::Other(other.into()),
		}
	}
	/// Create a custom media type from a string.
	pub fn other(other: impl Into<SmolStr>) -> Self {
		MediaType::Other(other.into())
	}

	/// Infer the media type from a file extension.
	///
	/// The extension should be provided without a leading dot, ie `"html"`
	/// not `".html"`. Returns [`MediaType::Bytes`] for unrecognized extensions.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// assert_eq!(MediaType::from_extension("html"), MediaType::Html);
	/// assert_eq!(MediaType::from_extension("json"), MediaType::Json);
	/// assert_eq!(MediaType::from_extension("wasm"), MediaType::Wasm);
	/// assert_eq!(MediaType::from_extension("xyz"), MediaType::Bytes);
	/// ```
	pub fn from_extension(ext: &str) -> Self {
		match ext.to_ascii_lowercase().as_str() {
			// text
			"txt" | "text" | "log" => MediaType::Text,
			"md" | "markdown" => MediaType::Markdown,
			"mdx" => MediaType::Mdx,
			"bsx" => MediaType::Bsx,
			"html" | "htm" => MediaType::Html,
			"css" => MediaType::Css,
			"vtt" => MediaType::Vtt,
			"patch" | "diff" => MediaType::Diff,
			"js" | "mjs" | "cjs" => MediaType::Javascript,
			"json" | "geojson" => MediaType::Json,
			"jsonl" => MediaType::Jsonl,
			"webmanifest" => MediaType::WebManifest,
			"xml" | "xsl" | "xsd" => MediaType::Xml,
			"url" => MediaType::Url,
			"yaml" | "yml" => MediaType::Yaml,
			"csv" => MediaType::Csv,
			"toml" => MediaType::Toml,
			"cbor" => MediaType::DagCbor,
			"automerge" => MediaType::Automerge,
			"star" => MediaType::Star,
			"sql" => MediaType::Sql,
			"graphql" | "gql" => MediaType::GraphQl,
			// images
			"png" => MediaType::Png,
			"jpg" | "jpeg" | "jfif" => MediaType::Jpeg,
			"gif" => MediaType::Gif,
			"webp" => MediaType::Webp,
			"svg" => MediaType::Svg,
			"ico" => MediaType::Ico,
			"avif" => MediaType::Avif,
			"bmp" => MediaType::Bmp,
			"tif" | "tiff" => MediaType::Tiff,
			// fonts
			"woff" => MediaType::Woff,
			"woff2" => MediaType::Woff2,
			"ttf" => MediaType::Ttf,
			"otf" => MediaType::Otf,
			// audio
			"mp3" => MediaType::Mp3,
			"ogg" | "oga" | "opus" => MediaType::Ogg,
			"wav" => MediaType::Wav,
			"flac" => MediaType::Flac,
			"aac" | "m4a" => MediaType::Aac,
			// video
			"mp4" | "m4v" => MediaType::Mp4,
			"webm" => MediaType::VideoWebm,
			"ogv" => MediaType::VideoOgg,
			// archives
			"zip" => MediaType::Zip,
			"gz" | "gzip" => MediaType::Gzip,
			"zst" | "zstd" => MediaType::Zstd,
			"tar" => MediaType::Tar,
			// documents
			"pdf" => MediaType::Pdf,
			"docx" => MediaType::Docx,
			"xlsx" => MediaType::Xlsx,
			"pptx" => MediaType::Pptx,
			// binary / app
			"wasm" => MediaType::Wasm,
			"postcard" => MediaType::Postcard,
			"protobuf" | "proto" => MediaType::Protobuf,
			"msgpack" => MediaType::MessagePack,
			// source
			"sh" | "bash" | "zsh" | "fish" => MediaType::Shell,
			"rs" => MediaType::Rust,
			"py" => MediaType::Python,
			"ts" | "tsx" | "mts" | "cts" => MediaType::TypeScript,
			"c" | "h" => MediaType::C,
			"cpp" | "cc" | "cxx" | "hpp" | "hxx" | "hh" => MediaType::Cpp,
			"java" => MediaType::Java,
			// jsx is still javascript
			"jsx" => MediaType::Javascript,
			"bin" | _ => MediaType::Bytes,
		}
	}
	/// Returns the file extension for this media type, if known.
	pub fn extension(&self) -> Option<&'static str> {
		match self {
			MediaType::Text | MediaType::Charcell => Some("txt"),
			MediaType::Html => Some("html"),
			MediaType::Css => Some("css"),
			MediaType::Vtt => Some("vtt"),
			MediaType::Diff => Some("patch"),
			MediaType::Javascript => Some("js"),
			MediaType::Json => Some("json"),
			MediaType::Jsonl => Some("jsonl"),
			MediaType::WebManifest => Some("webmanifest"),
			MediaType::Xml => Some("xml"),
			MediaType::Markdown => Some("md"),
			MediaType::Mdx => Some("mdx"),
			MediaType::Bsx => Some("bsx"),
			MediaType::Csv => Some("csv"),
			MediaType::Url => Some("url"),
			MediaType::Yaml => Some("yaml"),
			MediaType::Toml => Some("toml"),
			MediaType::Sql => Some("sql"),
			MediaType::GraphQl => Some("graphql"),
			MediaType::Png | MediaType::PixelPng => Some("png"),
			MediaType::Jpeg => Some("jpg"),
			MediaType::Gif => Some("gif"),
			MediaType::Webp => Some("webp"),
			MediaType::Svg => Some("svg"),
			MediaType::Ico => Some("ico"),
			MediaType::Avif => Some("avif"),
			MediaType::Bmp => Some("bmp"),
			MediaType::Tiff => Some("tiff"),
			MediaType::Woff => Some("woff"),
			MediaType::Woff2 => Some("woff2"),
			MediaType::Ttf => Some("ttf"),
			MediaType::Otf => Some("otf"),
			MediaType::Mp3 => Some("mp3"),
			MediaType::Ogg => Some("ogg"),
			MediaType::Wav => Some("wav"),
			MediaType::Flac => Some("flac"),
			MediaType::Aac => Some("aac"),
			MediaType::Mp4 => Some("mp4"),
			MediaType::VideoWebm => Some("webm"),
			MediaType::VideoOgg => Some("ogv"),
			MediaType::Zip => Some("zip"),
			MediaType::Gzip => Some("gz"),
			MediaType::Zstd => Some("zst"),
			MediaType::Tar => Some("tar"),
			MediaType::Pdf => Some("pdf"),
			MediaType::Docx => Some("docx"),
			MediaType::Xlsx => Some("xlsx"),
			MediaType::Pptx => Some("pptx"),
			MediaType::Wasm => Some("wasm"),
			MediaType::Postcard => Some("postcard"),
			MediaType::DagCbor => Some("cbor"),
			MediaType::Automerge => Some("automerge"),
			MediaType::Star => Some("star"),
			MediaType::Protobuf => Some("proto"),
			MediaType::MessagePack => Some("msgpack"),
			MediaType::Shell => Some("sh"),
			MediaType::Rust => Some("rs"),
			MediaType::Python => Some("py"),
			MediaType::TypeScript => Some("ts"),
			MediaType::C => Some("c"),
			MediaType::Cpp => Some("cpp"),
			MediaType::Java => Some("java"),
			_ => None,
		}
	}

	/// Infer the media type from a file path by extracting its extension.
	///
	/// Returns [`MediaType::Bytes`] if the path has no extension or
	/// the extension is unrecognized.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// assert_eq!(MediaType::from_path("index.html"), MediaType::Html);
	/// assert_eq!(MediaType::from_path("/assets/style.css"), MediaType::Css);
	/// assert_eq!(MediaType::from_path("no_extension"), MediaType::Bytes);
	/// ```
	#[cfg(feature = "std")]
	pub fn from_path(path: impl AsRef<std::path::Path>) -> Self {
		path.as_ref()
			.extension()
			.and_then(|ext| ext.to_str())
			.map(Self::from_extension)
			.unwrap_or(MediaType::Bytes)
	}

	/// The canonical media type string for this type.
	pub fn as_str(&self) -> &str {
		match self {
			MediaType::Bytes => Self::BYTES,
			MediaType::Text => Self::TEXT,
			MediaType::Html => Self::HTML,
			MediaType::Xml => Self::XML,
			MediaType::Json => Self::JSON,
			MediaType::Jsonl => Self::JSONL,
			MediaType::WebManifest => Self::WEB_MANIFEST,
			MediaType::Postcard => Self::POSTCARD,
			MediaType::DagCbor => Self::DAG_CBOR,
			MediaType::Automerge => Self::AUTOMERGE,
			MediaType::Star => Self::STAR,
			MediaType::Markdown => Self::MARKDOWN,
			MediaType::Mdx => Self::MDX,
			MediaType::Bsx => Self::BSX,
			MediaType::EventStream => Self::EVENT_STREAM,
			MediaType::Css => Self::CSS,
			MediaType::Vtt => Self::VTT,
			MediaType::Diff => Self::DIFF,
			MediaType::Javascript => Self::JAVASCRIPT,
			MediaType::Png => Self::PNG,
			MediaType::Jpeg => Self::JPEG,
			MediaType::Gif => Self::GIF,
			MediaType::Webp => Self::WEBP,
			MediaType::Svg => Self::SVG,
			MediaType::Ico => Self::ICO,
			MediaType::Avif => Self::AVIF,
			MediaType::Bmp => Self::BMP,
			MediaType::Tiff => Self::TIFF,
			MediaType::Pdf => Self::PDF,
			MediaType::Docx => Self::DOCX,
			MediaType::Xlsx => Self::XLSX,
			MediaType::Pptx => Self::PPTX,
			MediaType::Zip => Self::ZIP,
			MediaType::Gzip => Self::GZIP,
			MediaType::Zstd => Self::ZSTD,
			MediaType::Tar => Self::TAR,
			MediaType::Wasm => Self::WASM,
			MediaType::Woff => Self::WOFF,
			MediaType::Woff2 => Self::WOFF2,
			MediaType::Ttf => Self::TTF,
			MediaType::Otf => Self::OTF,
			MediaType::Mp3 => Self::MP3,
			MediaType::Ogg => Self::OGG,
			MediaType::Wav => Self::WAV,
			MediaType::Flac => Self::FLAC,
			MediaType::Aac => Self::AAC,
			MediaType::AudioWebm => Self::AUDIO_WEBM,
			MediaType::Mp4 => Self::MP4,
			MediaType::VideoWebm => Self::VIDEO_WEBM,
			MediaType::VideoOgg => Self::VIDEO_OGG,
			MediaType::Yaml => Self::YAML,
			MediaType::Csv => Self::CSV,
			MediaType::Url => Self::URL,
			MediaType::Toml => Self::TOML,
			MediaType::FormUrlEncoded => Self::FORM_URL_ENCODED,
			MediaType::FormData => Self::FORM_DATA,
			MediaType::MultipartMixed => Self::MULTIPART_MIXED,
			MediaType::Protobuf => Self::PROTOBUF,
			MediaType::MessagePack => Self::MESSAGE_PACK,
			MediaType::Shell => Self::SHELL,
			MediaType::Rust => Self::RUST,
			MediaType::Python => Self::PYTHON,
			MediaType::TypeScript => Self::TYPESCRIPT,
			MediaType::C => Self::C_LANG,
			MediaType::Cpp => Self::CPP_LANG,
			MediaType::Java => Self::JAVA,
			MediaType::Sql => Self::SQL,
			MediaType::GraphQl => Self::GRAPHQL,
			MediaType::AnsiTerm => Self::ANSI_TERM,
			MediaType::Charcell => Self::CHARCELL,
			MediaType::PixelPng => Self::PIXEL_PNG,
			MediaType::Other(val) => val.as_str(),
		}
	}

	/// Whether this is a structured serde format, ie json, jsonl, postcard,
	/// toml, DAG-CBOR or Automerge.
	pub fn is_serializable(&self) -> bool {
		matches!(
			self,
			MediaType::Json
				| MediaType::Jsonl
				| MediaType::Postcard
				| MediaType::Toml
				| MediaType::DagCbor
				| MediaType::Automerge
		)
	}

	/// Whether this is an HTTP wildcard media type (`*/*` or `text/*`).
	///
	/// Wildcards mean "any media type is acceptable" and should be treated
	/// as a match by all renderers.
	pub fn is_wildcard(&self) -> bool {
		matches!(self, MediaType::Other(s) if s == "*/*" || s == "text/*")
	}

	/// Whether any of the given media types is a wildcard.
	pub fn any_wildcard(types: &[MediaType]) -> bool {
		types.iter().any(|t| t.is_wildcard())
	}

	/// `self`, or for [`MediaType::Bytes`], ie a path with no known
	/// extension, [`MediaType::Text`] when `bytes` are utf-8 holding no NUL,
	/// so an extensionless note or row reads as the text it is.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// MediaType::Bytes.or_sniffed(b"{\"id\":1}").xpect_eq(MediaType::Text);
	/// MediaType::Bytes.or_sniffed(&[0, 159]).xpect_eq(MediaType::Bytes);
	/// MediaType::Png.or_sniffed(b"text").xpect_eq(MediaType::Png);
	/// ```
	pub fn or_sniffed(self, bytes: &[u8]) -> Self {
		match self {
			MediaType::Bytes
				if !bytes.contains(&0)
					&& core::str::from_utf8(bytes).is_ok() =>
			{
				MediaType::Text
			}
			other => other,
		}
	}

	/// Whether this is a text-based format that can be displayed as a string.
	pub fn is_text(&self) -> bool {
		matches!(
			self,
			MediaType::Text
				| MediaType::Html
				| MediaType::Xml
				| MediaType::Json
				| MediaType::Jsonl
				| MediaType::WebManifest
				| MediaType::Markdown
				| MediaType::Mdx
				| MediaType::Bsx
				| MediaType::EventStream
				| MediaType::Css
				| MediaType::Vtt
				| MediaType::Diff
				| MediaType::Javascript
				| MediaType::Svg
				| MediaType::Url
				| MediaType::Toml
				| MediaType::Sql
				| MediaType::GraphQl
				| MediaType::Csv
				| MediaType::Shell
				| MediaType::Rust
				| MediaType::Python
				| MediaType::TypeScript
				| MediaType::C
				| MediaType::Cpp
				| MediaType::Java
				| MediaType::AnsiTerm
				| MediaType::Charcell
		)
	}

	/// Whether a browser runs a file of this type as a script: javascript by
	/// any of its names in the
	/// [MIME sniffing standard](https://mimesniff.spec.whatwg.org/#javascript-mime-type).
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// MediaType::from_content_type("Text/ECMAScript; charset=utf-8")
	/// 	.is_script()
	/// 	.xpect_true();
	/// MediaType::Json.is_script().xpect_false();
	/// ```
	pub fn is_script(&self) -> bool {
		let name = match self {
			MediaType::Javascript => return true,
			MediaType::Other(name) => Self::essence(name),
			_ => return false,
		};
		let Some((kind, name)) = name.split_once('/') else {
			return false;
		};
		let name = name.strip_prefix("x-").unwrap_or(name);
		match kind {
			"application" => matches!(name, "javascript" | "ecmascript"),
			"text" => {
				name.starts_with("javascript")
					|| matches!(name, "ecmascript" | "jscript" | "livescript")
			}
			_ => false,
		}
	}

	/// Whether a browser opening a file of this type runs the scripts in it:
	/// html, an svg and any other xml.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// MediaType::from_content_type("application/xhtml+xml")
	/// 	.holds_scripts()
	/// 	.xpect_true();
	/// MediaType::Markdown.holds_scripts().xpect_false();
	/// ```
	pub fn holds_scripts(&self) -> bool {
		match self {
			MediaType::Html | MediaType::Svg | MediaType::Xml => true,
			MediaType::Other(name) => {
				let name = Self::essence(name);
				name.ends_with("+xml") || name.ends_with("/xml")
			}
			_ => false,
		}
	}

	/// The type `name` names less its parameters, in lowercase.
	fn essence(name: &str) -> String {
		name.split(';')
			.next()
			.unwrap_or_default()
			.trim()
			.to_ascii_lowercase()
	}

	/// Whether this is a raster image format suitable for vision model input.
	pub fn is_image(&self) -> bool {
		matches!(
			self,
			MediaType::Png
				| MediaType::PixelPng
				| MediaType::Jpeg
				| MediaType::Gif
				| MediaType::Webp
				| MediaType::Avif
				| MediaType::Bmp
				| MediaType::Tiff
		)
	}

	/// Whether this is a video format.
	pub fn is_video(&self) -> bool {
		matches!(
			self,
			MediaType::Mp4 | MediaType::VideoWebm | MediaType::VideoOgg
		)
	}

	/// Whether this is an audio format.
	pub fn is_audio(&self) -> bool {
		matches!(
			self,
			MediaType::Mp3
				| MediaType::Ogg
				| MediaType::Wav
				| MediaType::Flac
				| MediaType::Aac
		)
	}

	/// Whether this is heavyweight media (image, video or audio), the kinds
	/// worth pruning first from a bounded context window.
	pub fn is_media(&self) -> bool {
		self.is_image() || self.is_video() || self.is_audio()
	}
}

impl core::str::FromStr for MediaType {
	type Err = core::convert::Infallible;
	fn from_str(s: &str) -> Result<Self, Self::Err> {
		Ok(MediaType::from_content_type(s))
	}
}

impl From<&str> for MediaType {
	fn from(value: &str) -> Self { MediaType::from_content_type(value) }
}

impl From<String> for MediaType {
	fn from(value: String) -> Self { MediaType::from_content_type(&value) }
}

impl Into<Vec<MediaType>> for MediaType {
	fn into(self) -> Vec<MediaType> { vec![self] }
}

impl core::fmt::Display for MediaType {
	fn fmt(
		&self,
		formatter: &mut core::fmt::Formatter<'_>,
	) -> core::fmt::Result {
		write!(formatter, "{}", self.as_str())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[crate::test]
	fn from_content_type_json() {
		MediaType::from_content_type("application/json")
			.xpect_eq(MediaType::Json);
		// json's name is a prefix of jsonl's
		MediaType::from_content_type("application/jsonl")
			.xpect_eq(MediaType::Jsonl);
	}

	#[crate::test]
	fn from_content_type_json_with_charset() {
		MediaType::from_content_type("application/json; charset=utf-8")
			.xpect_eq(MediaType::Json);
	}

	#[crate::test]
	fn from_content_type_html() {
		MediaType::from_content_type("text/html").xpect_eq(MediaType::Html);
	}

	/// A type is read in any case, as a browser reads it.
	#[crate::test]
	fn reads_any_case() {
		MediaType::from_content_type("Application/JavaScript")
			.xpect_eq(MediaType::Javascript);
		MediaType::from_content_type("TEXT/HTML; Charset=UTF-8")
			.xpect_eq(MediaType::Html);
		MediaType::other("Text/ECMAScript").is_script().xpect_true();
		MediaType::other("Application/XHTML+XML")
			.holds_scripts()
			.xpect_true();
	}

	#[crate::test]
	fn from_content_type_text() {
		MediaType::from_content_type("text/plain").xpect_eq(MediaType::Text);
	}

	#[crate::test]
	fn from_content_type_xml() {
		MediaType::from_content_type("application/xml")
			.xpect_eq(MediaType::Xml);
		MediaType::from_content_type("text/xml").xpect_eq(MediaType::Xml);
	}

	#[crate::test]
	fn from_content_type_markdown() {
		MediaType::from_content_type("text/markdown")
			.xpect_eq(MediaType::Markdown);
	}

	#[crate::test]
	fn from_content_type_bytes() {
		MediaType::from_content_type("application/octet-stream")
			.xpect_eq(MediaType::Bytes);
	}

	#[crate::test]
	fn from_content_type_event_stream() {
		MediaType::from_content_type("text/event-stream")
			.xpect_eq(MediaType::EventStream);
	}

	#[crate::test]
	fn from_content_type_unknown() {
		MediaType::from_content_type("application/x-custom")
			.xpect_eq(MediaType::Other("application/x-custom".into()));
	}

	#[crate::test]
	fn from_content_type_image_types() {
		MediaType::from_content_type("image/jpeg").xpect_eq(MediaType::Jpeg);
		MediaType::from_content_type("image/gif").xpect_eq(MediaType::Gif);
		MediaType::from_content_type("image/webp").xpect_eq(MediaType::Webp);
		MediaType::from_content_type("image/svg+xml").xpect_eq(MediaType::Svg);
		MediaType::from_content_type("image/vnd.microsoft.icon")
			.xpect_eq(MediaType::Ico);
		MediaType::from_content_type("image/avif").xpect_eq(MediaType::Avif);
	}

	#[crate::test]
	fn from_content_type_font_types() {
		MediaType::from_content_type("font/woff2").xpect_eq(MediaType::Woff2);
		MediaType::from_content_type("font/woff").xpect_eq(MediaType::Woff);
		MediaType::from_content_type("font/ttf").xpect_eq(MediaType::Ttf);
	}

	#[crate::test]
	fn from_content_type_audio_video() {
		MediaType::from_content_type("audio/mpeg").xpect_eq(MediaType::Mp3);
		MediaType::from_content_type("video/mp4").xpect_eq(MediaType::Mp4);
		MediaType::from_content_type("video/webm")
			.xpect_eq(MediaType::VideoWebm);
	}

	#[crate::test]
	fn from_extension_common() {
		MediaType::from_extension("html").xpect_eq(MediaType::Html);
		MediaType::from_extension("htm").xpect_eq(MediaType::Html);
		MediaType::from_extension("css").xpect_eq(MediaType::Css);
		MediaType::from_extension("js").xpect_eq(MediaType::Javascript);
		MediaType::from_extension("json").xpect_eq(MediaType::Json);
		MediaType::from_extension("jsonl").xpect_eq(MediaType::Jsonl);
		// the manifest type must not be swallowed by the `json` substring match
		MediaType::from_extension("webmanifest")
			.xpect_eq(MediaType::WebManifest);
		MediaType::from_content_type("application/manifest+json")
			.xpect_eq(MediaType::WebManifest);
		MediaType::from_extension("png").xpect_eq(MediaType::Png);
		MediaType::from_extension("jpg").xpect_eq(MediaType::Jpeg);
		MediaType::from_extension("jpeg").xpect_eq(MediaType::Jpeg);
		MediaType::from_extension("gif").xpect_eq(MediaType::Gif);
		MediaType::from_extension("svg").xpect_eq(MediaType::Svg);
		MediaType::from_extension("pdf").xpect_eq(MediaType::Pdf);
		MediaType::from_extension("docx").xpect_eq(MediaType::Docx);
		MediaType::from_extension("pptx").xpect_eq(MediaType::Pptx);
		MediaType::from_extension("wasm").xpect_eq(MediaType::Wasm);
		MediaType::from_extension("txt").xpect_eq(MediaType::Text);
		MediaType::from_extension("md").xpect_eq(MediaType::Markdown);
	}

	#[crate::test]
	fn from_extension_case_insensitive() {
		MediaType::from_extension("HTML").xpect_eq(MediaType::Html);
		MediaType::from_extension("Json").xpect_eq(MediaType::Json);
		MediaType::from_extension("PNG").xpect_eq(MediaType::Png);
	}

	#[crate::test]
	fn from_extension_fonts() {
		MediaType::from_extension("woff").xpect_eq(MediaType::Woff);
		MediaType::from_extension("woff2").xpect_eq(MediaType::Woff2);
		MediaType::from_extension("ttf").xpect_eq(MediaType::Ttf);
		MediaType::from_extension("otf").xpect_eq(MediaType::Otf);
	}

	#[crate::test]
	fn from_extension_audio_video() {
		MediaType::from_extension("mp3").xpect_eq(MediaType::Mp3);
		MediaType::from_extension("ogg").xpect_eq(MediaType::Ogg);
		MediaType::from_extension("wav").xpect_eq(MediaType::Wav);
		MediaType::from_extension("mp4").xpect_eq(MediaType::Mp4);
		MediaType::from_extension("webm").xpect_eq(MediaType::VideoWebm);
	}

	#[crate::test]
	fn from_extension_archives() {
		MediaType::from_extension("zip").xpect_eq(MediaType::Zip);
		MediaType::from_extension("gz").xpect_eq(MediaType::Gzip);
		MediaType::from_extension("zst").xpect_eq(MediaType::Zstd);
		MediaType::from_extension("tar").xpect_eq(MediaType::Tar);
	}

	#[crate::test]
	fn from_extension_source() {
		MediaType::from_extension("rs").xpect_eq(MediaType::Rust);
		MediaType::from_extension("py").xpect_eq(MediaType::Python);
		MediaType::from_extension("ts").xpect_eq(MediaType::TypeScript);
		MediaType::from_extension("c").xpect_eq(MediaType::C);
		MediaType::from_extension("cpp").xpect_eq(MediaType::Cpp);
		MediaType::from_extension("java").xpect_eq(MediaType::Java);
		MediaType::from_extension("sh").xpect_eq(MediaType::Shell);
	}

	#[crate::test]
	fn from_extension_data() {
		MediaType::from_extension("yaml").xpect_eq(MediaType::Yaml);
		MediaType::from_extension("yml").xpect_eq(MediaType::Yaml);
		MediaType::from_extension("csv").xpect_eq(MediaType::Csv);
		MediaType::from_extension("toml").xpect_eq(MediaType::Toml);
		MediaType::from_extension("cbor").xpect_eq(MediaType::DagCbor);
		MediaType::from_extension("sql").xpect_eq(MediaType::Sql);
	}

	#[crate::test]
	fn from_extension_unknown() {
		MediaType::from_extension("xyz").xpect_eq(MediaType::Bytes);
		MediaType::from_extension("").xpect_eq(MediaType::Bytes);
	}

	#[crate::test]
	fn from_path_works() {
		MediaType::from_path("index.html").xpect_eq(MediaType::Html);
		MediaType::from_path("/assets/style.css").xpect_eq(MediaType::Css);
		MediaType::from_path("app.wasm").xpect_eq(MediaType::Wasm);
		MediaType::from_path("no_extension").xpect_eq(MediaType::Bytes);
		MediaType::from_path("archive.tar").xpect_eq(MediaType::Tar);
	}

	#[crate::test]
	fn as_str_roundtrip() {
		let types = vec![
			MediaType::Bytes,
			MediaType::Text,
			MediaType::Html,
			MediaType::Xml,
			MediaType::Json,
			MediaType::WebManifest,
			MediaType::Postcard,
			MediaType::Markdown,
			MediaType::Bsx,
			MediaType::EventStream,
			MediaType::Css,
			MediaType::Vtt,
			MediaType::Diff,
			MediaType::Javascript,
			MediaType::Png,
			MediaType::Jpeg,
			MediaType::Gif,
			MediaType::Webp,
			MediaType::Svg,
			MediaType::Ico,
			MediaType::Pdf,
			MediaType::Docx,
			MediaType::Xlsx,
			MediaType::Pptx,
			MediaType::Wasm,
			MediaType::Woff2,
			MediaType::Mp3,
			MediaType::Mp4,
			MediaType::Yaml,
			MediaType::Csv,
			MediaType::Toml,
			MediaType::DagCbor,
			MediaType::Automerge,
			MediaType::Star,
			MediaType::Protobuf,
			MediaType::MultipartMixed,
			MediaType::AnsiTerm,
			MediaType::Charcell,
			MediaType::PixelPng,
		];
		for media_type in types {
			MediaType::from_content_type(media_type.as_str())
				.xpect_eq(media_type);
		}
	}

	#[crate::test]
	fn default_is_bytes() { MediaType::default().xpect_eq(MediaType::Bytes); }

	#[crate::test]
	fn display() {
		format!("{}", MediaType::Json).xpect_eq("application/json");
		format!("{}", MediaType::EventStream).xpect_eq("text/event-stream");
		format!("{}", MediaType::Wasm).xpect_eq("application/wasm");
	}

	#[crate::test]
	fn is_serializable() {
		MediaType::Json.is_serializable().xpect_true();
		MediaType::Postcard.is_serializable().xpect_true();
		MediaType::Html.is_serializable().xpect_false();
		MediaType::Text.is_serializable().xpect_false();
		MediaType::EventStream.is_serializable().xpect_false();
	}

	#[crate::test]
	fn is_text_types() {
		MediaType::Html.is_text().xpect_true();
		MediaType::Json.is_text().xpect_true();
		MediaType::Css.is_text().xpect_true();
		MediaType::Rust.is_text().xpect_true();
		MediaType::Png.is_text().xpect_false();
		MediaType::Bytes.is_text().xpect_false();
		MediaType::Wasm.is_text().xpect_false();
	}

	#[crate::test]
	fn is_image_types() {
		MediaType::Png.is_image().xpect_true();
		MediaType::Jpeg.is_image().xpect_true();
		MediaType::Gif.is_image().xpect_true();
		MediaType::Webp.is_image().xpect_true();
		MediaType::Avif.is_image().xpect_true();
		MediaType::Bmp.is_image().xpect_true();
		MediaType::Tiff.is_image().xpect_true();
		MediaType::Svg.is_image().xpect_false();
		MediaType::Ico.is_image().xpect_false();
		MediaType::Text.is_image().xpect_false();
		MediaType::Mp4.is_image().xpect_false();
	}

	#[crate::test]
	fn is_video_types() {
		MediaType::Mp4.is_video().xpect_true();
		MediaType::VideoWebm.is_video().xpect_true();
		MediaType::VideoOgg.is_video().xpect_true();
		MediaType::Png.is_video().xpect_false();
		MediaType::Ogg.is_video().xpect_false();
		MediaType::Text.is_video().xpect_false();
	}
}
