//! The [`LiteralParser`] entries beet owns, seeded into the process table.
//!
//! Each entry is the one place a type's authored spelling lives: what shapes it
//! accepts, what it rejects, and what it declines to the structural path.
//!
//! An entry with a text form also formats ([`LiteralParser::with_format`]), so
//! a share link writes a `Duration` as `30s` and a `Color` as `#ff8800`: the
//! durations, colors, dates, versions, ip and store uris, urls, glob patterns,
//! server filters, field paths and the validated string primitives. A
//! formatter writes an authored string as itself and a stored form (what its
//! type's serde writes) as text only when that text parses back to the same
//! value, so a color hex cannot hold exactly writes its JSON form instead.
//! Numbers, bools, strings and paths need none, their stored form being their
//! text already.

use crate::prelude::*;
use alloc::sync::Arc;
use bevy::reflect::PartialReflect;
use bevy::reflect::TypePath;
use core::any::TypeId;
use core::fmt::Display;
use core::str::FromStr;
use core::time::Duration;
use smol_str::ToSmolStr;

/// The entries beet owns, built once for [`LiteralParser`]'s table.
///
/// Built directly rather than through [`LiteralParser::register`], which would
/// re-enter the table it is initializing.
pub(super) fn builtins() -> HashMap<TypeId, LiteralParser> {
	let mut table = Table::default();
	add_numbers(&mut table);
	add_strings(&mut table);
	add_domain(&mut table);
	add_atproto(&mut table);
	add_package_names(&mut table);
	table.0
}

/// The table under construction, so each entry reads as the type it is for and
/// the parser that spells it.
#[derive(Default)]
struct Table(HashMap<TypeId, LiteralParser>);

impl Table {
	/// `T` parses through `parse`.
	fn add<T: 'static + Send + Sync + PartialReflect>(
		&mut self,
		parse: impl 'static + Send + Sync + Fn(&Value) -> Result<Option<T>>,
	) -> &mut Self {
		self.0.insert(TypeId::of::<T>(), LiteralParser::new(parse));
		self
	}

	/// `T` parses through `parse`, and is WRITTEN as `hint` says, for a surface
	/// that names the value rather than showing it (see
	/// [`LiteralParser::with_hint`]).
	fn add_hinted<T: 'static + Send + Sync + PartialReflect>(
		&mut self,
		hint: &'static str,
		parse: impl 'static + Send + Sync + Fn(&Value) -> Result<Option<T>>,
	) -> &mut Self {
		self.0.insert(
			TypeId::of::<T>(),
			LiteralParser::new(parse).with_hint(hint),
		);
		self
	}

	/// `T` parses through `parse`, written as `hint` says, and formats through
	/// `format` (see [`LiteralParser::with_format`]).
	///
	/// An authored string formats as itself when `parse` reads it, and a
	/// stored form, what `T`'s serde writes, formats as `format`'s text only
	/// when that text parses back to the same `T`, so every text this
	/// writes reads back exactly.
	fn add_formatted<T>(
		&mut self,
		hint: &'static str,
		parse: impl 'static + Send + Sync + Fn(&Value) -> Result<Option<T>>,
		format: impl 'static + Send + Sync + Fn(&T) -> SmolStr,
	) -> &mut Self
	where
		T: Formattable,
	{
		let parse = Arc::new(parse);
		let read_back = parse.clone();
		let parser = LiteralParser::new(move |value: &Value| parse(value))
			.with_hint(hint)
			.with_format(move |value: &Value| match value {
				Value::Str(text) => matches!(read_back(value), Ok(Some(_)))
					.then(|| text.clone()),
				stored => {
					let typed = T::read_stored(stored)?;
					let text = format(&typed);
					(read_back(&Value::Str(text.clone())).ok().flatten()?
						== typed)
						.then_some(text)
				}
			});
		self.0.insert(TypeId::of::<T>(), parser);
		self
	}

	/// `T` parses from the string it is written as through `parse`, declining
	/// every other shape, and formats as its [`Display`].
	fn add_text<T>(
		&mut self,
		hint: &'static str,
		parse: impl 'static + Send + Sync + Fn(&str) -> Result<T>,
	) -> &mut Self
	where
		T: Formattable + Display,
	{
		self.add_formatted(
			hint,
			move |value: &Value| match value {
				Value::Str(string) => parse(string.as_str()).map(Some),
				_ => Ok(None),
			},
			display,
		)
	}

	/// `T` parses from the string it is written as, through its [`FromStr`],
	/// and is written as `hint` says: a validated string primitive, which
	/// refuses a malformed string at load rather than storing it.
	fn add_parsed<T>(&mut self, hint: &'static str) -> &mut Self
	where
		T: Formattable + Display + FromStr<Err = BevyError>,
	{
		self.add_text(hint, T::from_str)
	}

	/// `T` parses from its date string through its [`FromStr`], written as
	/// `hint` says. Any other value errors rather than silently landing on the
	/// epoch, since nothing structural builds an opaque date.
	fn add_date<T>(&mut self, hint: &'static str) -> &mut Self
	where
		T: Formattable + Display + FromStr<Err = BevyError>,
	{
		self.add_formatted(
			hint,
			move |value: &Value| match value {
				Value::Str(string) => T::from_str(string).map(Some),
				other => {
					bevybail!("`{other:?}` is not a date, expected {hint}")
				}
			},
			display,
		)
	}

	/// `T` parses from a path, one string or the segments a greedy route
	/// capture collects, so `docs/plan.docx` and `["docs", "plan.docx"]` are
	/// the same path; a list holding anything but strings declines, and a
	/// path `parse` refuses errors.
	fn add_path<T: 'static + Send + Sync + PartialReflect>(
		&mut self,
		parse: impl 'static + Send + Sync + Fn(&str) -> Result<T>,
	) -> &mut Self {
		self.add(move |value: &Value| match value {
			Value::Str(string) => parse(string.as_str()).map(Some),
			Value::List(segments) => segments
				.iter()
				.map(|segment| match segment {
					Value::Str(segment) => Some(segment.as_str()),
					_ => None,
				})
				.collect::<Option<Vec<_>>>()
				.map(|segments| parse(&segments.join("/")))
				.transpose(),
			_ => Ok(None),
		})
	}

	/// `T` parses from a string and declines every other shape, the common form
	/// of a type spelled as one word.
	fn add_str<T: 'static + Send + Sync + PartialReflect>(
		&mut self,
		parse: impl 'static + Send + Sync + Fn(&str) -> T,
	) -> &mut Self {
		self.add(move |value: &Value| match value {
			Value::Str(string) => Ok(Some(parse(string.as_str()))),
			_ => Ok(None),
		})
	}
}

/// A value as its [`Display`] text, the formatter of a type whose display is
/// the spelling its parser reads.
fn display(value: &impl Display) -> SmolStr { value.to_smolstr() }

/// A type a formatter writes: read from its stored form, the [`Value`] its
/// serde writes (as `reflect_value_ext::reflect_to_value` does), and
/// compared with the value its text reads back as. Without serde no stored
/// form exists, so only an authored string formats.
trait Formattable:
	'static + Sized + Send + Sync + PartialEq + PartialReflect
{
	/// `value` read as this type, `None` for a value that is not its stored
	/// form.
	fn read_stored(value: &Value) -> Option<Self>;
}

cfg_if! {
	if #[cfg(feature = "serde")] {
		impl<T> Formattable for T
		where
			T: 'static
				+ Send
				+ Sync
				+ PartialEq
				+ PartialReflect
				+ serde::de::DeserializeOwned,
		{
			fn read_stored(value: &Value) -> Option<Self> {
				value.clone().into_serde().ok()
			}
		}
	} else {
		impl<T: 'static + Send + Sync + PartialEq + PartialReflect> Formattable
			for T
		{
			fn read_stored(_value: &Value) -> Option<Self> { None }
		}
	}
}

/// One entry per numeric primitive: a `Value` number converts to it, a
/// numeric string parses into it (the quoted twin of the bare-number form, so
/// a markup `port="0"` authors a numeric field), and a non-numeric string
/// errors rather than falling through to a `String` whose `from_reflect` miss
/// would keep the target's default. An integer takes only what it holds,
/// never a wrapped or truncated cast: `-1` into a `u32` or `0.5` into an
/// `i64` errors.
macro_rules! add_numbers {
	($table:expr, $convert:ident, $($ty:ty),* $(,)?) => {$(
		$table.add(|value: &Value| match value {
			Value::Str(string) => string
				.as_str()
				.trim()
				.parse::<$ty>()
				.map(Some)
				.map_err(|_| bevyhow!(
					"invalid number {string:?}: expected a numeric string for a `{}` field",
					<$ty as TypePath>::type_path()
				)),
			Value::Uint(_) | Value::Int(_) | Value::Float(_) => $convert!(value, $ty)
				.map(Some)
				.ok_or_else(|| bevyhow!(
					"expected {}",
					ValueSchema::of::<$ty>().mismatch(value)
				)),
			_ => Ok(None),
		});
	)*};
}

/// A number into a float, any number it holds near enough.
macro_rules! to_float {
	($value:expr, $ty:ty) => {
		match $value {
			Value::Uint(uint) => Some(*uint as $ty),
			Value::Int(int) => Some(*int as $ty),
			Value::Float(float) => Some(*float as $ty),
			_ => None,
		}
	};
}

/// A number into an integer, `None` for one outside it or with a fraction.
macro_rules! to_integer {
	($value:expr, $ty:ty) => {
		match $value {
			Value::Uint(uint) => <$ty>::try_from(*uint).ok(),
			Value::Int(int) => <$ty>::try_from(*int).ok(),
			Value::Float(float) if math_ext::fract(*float) == 0. => {
				<$ty>::try_from(*float as i128).ok()
			}
			_ => None,
		}
	};
}

fn add_numbers(table: &mut Table) {
	add_numbers!(table, to_float, f32, f64);
	add_numbers!(
		table, to_integer, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64,
		u128, usize
	);
}

/// The string types a markup attribute's text lands in directly.
fn add_strings(table: &mut Table) {
	table
		.add_str(|string| string.to_string())
		.add_str(|string| SmolStr::new(string))
		// a tuple/struct literal carrying a string (eg `<LogLike::Message("hi")/>`,
		// whose variant field is a `Cow`) reflect-applies instead of panicking
		// on the `String`->`Cow` mismatch.
		.add_str(|string| {
			alloc::borrow::Cow::<'static, str>::Owned(string.to_string())
		})
		// a `Name`'s hashed inner field cannot be built field-by-field from a
		// plain string, so `<Name("Malenia")/>` builds via `Name::new`.
		.add_str(|string| Name::new(string.to_string()))
		// a logical path, so a markup `src="assets"` resolves to a `SmolPath`,
		// and a store key to a `FwdPath`, from a greedy route capture's
		// segments as readily as from one string
		.add_path(|string| SmolPath::new(string).xok())
		.add_path(|string| FwdPath::new(string))
		// a field path in its dotted spelling, so `{FieldScope{path:"user"}}`
		// and `bx:key="user.id"` author one
		.add_text("a dotted field path, eg \"user.id\"", |string| {
			FieldPath::parse(string).xok()
		});

	// a url is authored as the string it displays as, and the strict
	// `Url::parse` is what makes a control character in a frontmatter
	// `image_url` a loud error rather than a url nobody meant.
	table.add_text("a url, eg \"https://beetmania.beet.org/blog\"", |string| {
		Url::parse(string)
	});
	// a uri is held verbatim, so only a malformed one (no scheme, whitespace)
	// is refused
	table.add_text(
		"an absolute uri, eg \"https://beetmania.beet.org\"",
		Uri::parse,
	);
}

/// The protocol's primitives, each authored as the string it is written as,
/// so `<AtprotoAccount did="did:plc:.."/>` refuses a malformed did at load
/// rather than storing one no PDS answers for.
fn add_atproto(table: &mut Table) {
	table
		.add_parsed::<Did>("a did, eg \"did:plc:..\"")
		.add_parsed::<Nsid>("an nsid, eg \"app.bsky.feed.post\"")
		.add_parsed::<Rkey>("a record key")
		.add_text("a 13 character tid", Tid::parse)
		.add_parsed::<Cid>("a cid, eg \"bafkrei..\"")
		.add_parsed::<StageName>("a stage name, eg \"prod\"")
		.add_text(
			"an at uri, eg \"at://did:plc:../<collection>/<rkey>\"",
			AtUri::parse,
		);
	#[cfg(feature = "serde")]
	table.add_parsed::<RoleId>("a group's role, eg \"moderator\"");
}

/// The names a package and its documents are addressed by, each authored as
/// the string it is written as, so `beet compile site --branch=dev` and the
/// scene editor's `?document=..&entity=..` read them as request params.
fn add_package_names(table: &mut Table) {
	table
		.add_parsed::<DocPath>("a document path, eg \"./Card.bsx\"")
		.add_parsed::<EntityKey>("an entity key, eg \"0/ul.0/li.1\"");
	#[cfg(feature = "serde")]
	table
		.add_text(
			"a record, eg \"org.beet.beetmania.todo/self\"",
			RecordId::parse,
		)
		.add_parsed::<PackageName>("a package name, eg \"todos\"")
		.add_parsed::<BranchName>("a branch name, eg \"main\"")
		.add_parsed::<RuntimeName>("a runtime name, eg \"beet-ui\"")
		.add_parsed::<Platform>("a platform, eg \"browser\"")
		.add_parsed::<PackageAddress>(
			"a package address, eg \"@beetmania.beet.org/site\"",
		)
		.add_parsed::<Permission>(
			"an atproto permission, eg \"repo:app.bsky.actor.profile?action=update\"",
		);
}

/// The domain types whose authored spelling is a single word rather than their
/// structure.
fn add_domain(table: &mut Table) {
	table
		// a `Value` is any value, taken as authored: what a param of no fixed
		// shape reads, ie a row given as a JSON object in a request body
		.add(|value: &Value| Ok(Some(value.clone())))
		// a `"true"`/`"false"` string, so a markup `<RouteSidebar home="false"/>`
		// authors a flag. Any other string errors rather than silently applying
		// `false`.
		.add(|value: &Value| {
			let Value::Str(string) = value else {
				return Ok(None);
			};
			match string.as_str().trim() {
				"true" => Ok(Some(true)),
				"false" => Ok(Some(false)),
				other => bevybail!(
					"invalid bool {other:?}: expected \"true\" or \"false\""
				),
			}
		})
		// a store uri, so `<StoreUriBlock uri="s3://my-bucket"/>` authors a
		// store as a process is told to read it, in the one spelling `--package`
		// parses. A malformed uri errors with the supported kinds.
		.add_text("a store uri, eg \"s3://<bucket>\"", StoreUri::parse)
		// a semver version and a Cargo requirement, so `<Package version="0.1.0"/>`
		// authors one in the spelling a manifest uses
		.add_text("a semver version, eg \"0.1.0\"", Version::parse)
		.add_text("a version requirement, eg \"0.1\"", VersionReq::parse)
		// an ip address, so `--host=0.0.0.0` reads a launch's bind address
		.add_text("an IP address, eg \"0.0.0.0\"", |string| {
			string
				.parse::<IpAddress>()
				.map_err(|err| bevyhow!("`{string}` is no IP address, {err}"))
		})
		// a server selection, one comma separated list or a repeated flag of
		// them, so `--server=http,ssh` and `--server=http --server=ssh` agree,
		// written as the one list
		.add_formatted(
			"server names, comma separated, eg \"http,ssh\"",
			|value: &Value| match value {
				Value::Str(names) => {
					Ok(Some(ServerFilter::new(names.as_str())))
				}
				Value::List(items) => items
					.iter()
					.map(|item| match item {
						Value::Str(names) => Some(names.as_str()),
						_ => None,
					})
					.collect::<Option<Vec<_>>>()
					.map(|names| {
						names.into_iter().fold(
							ServerFilter::default(),
							|mut filter, names| {
								filter.extend(names);
								filter
							},
						)
					})
					.xok(),
				_ => Ok(None),
			},
			display,
		)
		// a unit-suffixed string, so `<EndInDuration duration="50ms"/>` authors
		// a delay. The unit is required, and a malformed value (a non-string,
		// or a missing/unknown unit) errors rather than silently falling
		// through to a value that cannot apply. Written in its shortest exact
		// unit, `30s` or `1500ms`.
		.add_formatted(
			"a unit-suffixed duration, eg \"30s\"",
			|value: &Value| {
				match value {
					Value::Str(string) => Duration::from_human_str(string.as_str()),
					_ => None,
				}
				.map(Some)
				.ok_or_else(|| bevyhow!(
					"invalid duration {value:?}: expected a unit-suffixed string like \"50ms\" or \"1s\""
				))
			},
			|duration| duration.to_human_str().into(),
		)
		// an authored date is its string at the precision it was written, so a
		// markup `{DocMeta{created:"2026-08"}}` authors a publication month.
		// A `Timestamp` has no entry: an authored instant is a `PrecisionDate`.
		.add_date::<PrecisionDate>(
			"a date, eg \"2026\", \"2026-08\" or \"2026-08-28\"",
		)
		// the units, each strict about its one spelling
		.add_date::<Date>("a `YYYY-MM-DD` date")
		.add_date::<YearMonth>("a `YYYY-MM` month")
		.add_date::<Year>("a `YYYY` year")
		// the markup form of a filter is the allowlist a human writes, one
		// pattern or a list of them: `read="guestbook.*"` and
		// `read=["guestbook.*"]` both author includes. The two named lists
		// (`{read:{include:[..],exclude:[..]}}`) are the denylist form, and an
		// order the two words cannot express is authored as the rules
		// themselves (`{GlobFilter{rules:[Exclude(".."),Include("..")]}}`),
		// which declines to the structural walk.
		.add_hinted("a glob pattern, repeatable", authored_glob_filter)
		// one validated pattern, the item form of the filter above.
		.add_text("a glob pattern", GlobPattern::parse)
		// an `Accept` list in the spelling `--accept` takes, so
		// `<CliServer accept="text/markdown, application/json">` authors a
		// server's negotiation; an unknown type is kept as written, as there.
		.add_hinted(
			"an Accept list, eg \"text/markdown, application/json\"",
			|value: &Value| match value {
				Value::Str(accepts) => Ok(Some(MediaType::from_accepts(accepts))),
				Value::List(items) => items
					.iter()
					.map(|item| match item {
						Value::Str(media_type) => {
							MediaType::from_content_type(media_type).xok()
						}
						other => bevybail!(
							"`{other:?}` is not a media type, expected a string like \"text/markdown\""
						),
					})
					.collect::<Result<Vec<_>>>()
					.map(Some),
				_ => Ok(None),
			},
		);

	// a bare word naming the shape a field accepts, so `<DynamicComponent
	// name=".." schema="u64"/>` declares what a runtime component means, or a
	// JSON Schema, as its text or as the object it is.
	// `ValueSchema` is reflect-opaque, so this is the only way markup can build
	// one short of a rust expression.
	table.add(|value: &Value| match value {
		Value::Str(source) => value_schema(source.as_str()).map(Some),
		// a JSON Schema written as the object it is, `schema={type:"string"}`
		Value::Map(_) => ValueSchema::from_value(value).map(Some),
		_ => Ok(None),
	});

	// a string targeting an `AbsPath` is read as `AbsPath::parse` reads it,
	// workspace-relative unless rooted or under `~`, as `AbsPath`'s serde
	// reads one, so `<FsStore path="assets"/>` takes a string attribute
	// directly and `--cwd=/tmp` names `/tmp`. Resolving needs the workspace
	// root, so a no_std (embedded) build authors a `WsPath` instead.
	table.add_path(|string| WsPath::new(string));
	#[cfg(feature = "std")]
	table.add_hinted(
		"a path, workspace-relative unless rooted or under `~`",
		|value: &Value| match value {
			Value::Str(string) => AbsPath::parse(string.as_str()).map(Some),
			_ => Ok(None),
		},
	);

	// a hex string, so markup `{Theme{primary: "#006c4f"}}` spells a color the
	// way every design tool does rather than as a four-float struct literal. A
	// malformed value errors rather than silently keeping the default. Written
	// as lowercase `#rrggbb`, or `#rrggbbaa` when not opaque, where the hex
	// holds it exactly: a hex reads back as `Color::Srgba`, so another color
	// space keeps its JSON form.
	#[cfg(feature = "bevy_color")]
	table.add_formatted(
		"a hex color, eg \"#006c4f\"",
		|value: &Value| {
			let Value::Str(string) = value else {
				return Ok(None);
			};
			match bevy::color::Srgba::hex(string.as_str()) {
				Ok(srgba) => Ok(Some(bevy::color::Color::Srgba(srgba))),
				Err(_) => bevybail!(
					"invalid color {string:?}: expected a hex string like \"#006c4f\""
				),
			}
		},
		|color| color.to_srgba().to_hex().to_lowercase().into(),
	);
}

/// A [`GlobFilter`] as markup authors one: a pattern or a list of them, the
/// includes, or the two named lists. Anything else declines to the structural
/// walk.
fn authored_glob_filter(value: &Value) -> Result<Option<GlobFilter>> {
	match value {
		Value::Str(pattern) => glob_filter([pattern.as_str()]).map(Some),
		Value::List(items) => glob_patterns(items)?.xmap(glob_filter).map(Some),
		Value::Map(map) => glob_filter_lists(map),
		_ => Ok(None),
	}
}

/// A [`GlobFilter`] over `patterns`, as includes.
fn glob_filter<'a>(
	patterns: impl IntoIterator<Item = &'a str>,
) -> Result<GlobFilter> {
	let mut filter = GlobFilter::default();
	for pattern in patterns {
		GlobPattern::parse(pattern)?;
		filter.include(pattern);
	}
	filter.xok()
}

/// A [`GlobFilter`] from the two named lists, `{include:[..],exclude:[..]}`,
/// either of which may be one pattern or a list of them.
///
/// The includes lead and the excludes ride last, which under the filter's
/// last-match-wins is what the two words mean to a human: an allowlist with
/// carve-outs. The authored KEY order is deliberately not what decides, since a
/// map serializes sorted and a rule order that survives one round trip and not
/// the next would be a trap; an order the two words cannot say is authored as
/// the rules themselves.
///
/// A map naming neither list declines, so `{rules:[..]}` and any other shape
/// builds structurally, where an unknown field is named as one.
fn glob_filter_lists(map: &Map) -> Result<Option<GlobFilter>> {
	let named = |key: &str| matches!(key, "include" | "exclude");
	if !map.0.keys().any(|key| named(key)) {
		return Ok(None);
	}
	if let Some(key) = map.0.keys().find(|key| !named(key)) {
		bevybail!(
			"`GlobFilter` has no field `{key}`: expected `include` or `exclude`"
		);
	}
	let list = |key: &str| match map.0.get(key) {
		None => Ok(Vec::new()),
		Some(Value::Str(pattern)) => vec![pattern.as_str()].xok(),
		Some(Value::List(items)) => glob_patterns(items),
		Some(other) => bevybail!(
			"invalid glob `{key}` {other:?}: expected a pattern or a list of them"
		),
	};
	let mut filter = glob_filter(list("include")?)?;
	for pattern in list("exclude")? {
		GlobPattern::parse(pattern)?;
		filter.exclude(pattern);
	}
	filter.xmap(Some).xok()
}

/// The patterns of an authored list, a non-string item being an error rather
/// than a silently dropped rule.
fn glob_patterns(items: &[Value]) -> Result<Vec<&str>> {
	items
		.iter()
		.map(|item| match item {
			Value::Str(pattern) => pattern.as_str().xok(),
			other => {
				bevybail!("invalid glob pattern {other:?}: expected a string")
			}
		})
		.collect()
}

/// A [`ValueSchema`] from the one word a human means, or from a JSON Schema.
///
/// A shape with more to say than a kind is written as a JSON Schema object,
/// which is the schema language a document author is likeliest to already know,
/// and anything richer than that is a rust expression.
fn value_schema(source: &str) -> Result<ValueSchema> {
	let source = source.trim();
	if source.starts_with('{') {
		return ValueSchema::from_json(source);
	}
	// unlike a JSON Schema descriptor, an unrecognized word here is an authoring
	// typo rather than a reference to a schema by name, so it is named as one.
	ValueSchema::primitive_by_name(source).ok_or_else(|| {
		bevyhow!(
			"unknown schema {source:?}: expected one of {}, or a JSON Schema object",
			ValueSchema::PRIMITIVE_NAMES
		)
	})
}


#[cfg(test)]
mod test {
	use super::*;
	use bevy::reflect::FromReflect;

	/// Parse `value` into `T` through `T`'s builtin entry.
	fn parse<T: FromReflect>(value: Value) -> Result<Option<T>> {
		Ok(LiteralParser::parse_type(TypeId::of::<T>(), &value)?
			.map(|parsed| T::from_reflect(parsed.as_ref()).unwrap()))
	}

	/// The message a malformed authored value reports.
	fn message<T: 'static>(value: Value) -> String {
		LiteralParser::parse_type(TypeId::of::<T>(), &value)
			.unwrap_err()
			.to_string()
	}

	/// A package's names and a document's entity key read as the strings
	/// they are written as, a malformed one refused.
	#[crate::test]
	fn parses_package_names() {
		parse::<EntityKey>(Value::str("0/ul.0/li.1"))
			.unwrap()
			.unwrap()
			.as_str()
			.xpect_eq("0/ul.0/li.1");
		#[cfg(feature = "serde")]
		{
			parse::<BranchName>(Value::str("dev"))
				.unwrap()
				.unwrap()
				.as_str()
				.xpect_eq("dev");
			parse::<BranchName>(Value::str("Not A Branch")).xpect_err();
		}
	}

	/// Every seeded entry parses its authored form.
	#[crate::test]
	fn parses_authored_forms() {
		parse::<u16>(Value::str("8080"))
			.unwrap()
			.xpect_eq(Some(8080));
		parse::<u16>(Value::Int(80)).unwrap().xpect_eq(Some(80));
		parse::<f32>(Value::str("1.5")).unwrap().xpect_eq(Some(1.5));
		parse::<bool>(Value::str("false"))
			.unwrap()
			.xpect_eq(Some(false));
		parse::<String>(Value::str("hi"))
			.unwrap()
			.xpect_eq(Some("hi".to_string()));
		parse::<SmolStr>(Value::str("hi"))
			.unwrap()
			.xpect_eq(Some(SmolStr::new("hi")));
		parse::<Name>(Value::str("Malenia"))
			.unwrap()
			.xpect_eq(Some(Name::new("Malenia")));
		parse::<SmolPath>(Value::str("assets/x"))
			.unwrap()
			.xpect_eq(Some(SmolPath::new("assets/x")));
		parse::<Vec<MediaType>>(Value::str("text/markdown, application/json"))
			.unwrap()
			.xpect_eq(Some(vec![MediaType::Markdown, MediaType::Json]));
		// a rooted or escaping path is refused rather than rewritten
		parse::<FwdPath>(Value::str("assets/x"))
			.unwrap()
			.xpect_eq(Some(fwd_path!("assets/x")));
		parse::<FwdPath>(Value::str("/assets/x")).unwrap_err();
		parse::<FwdPath>(Value::str("../assets/x")).unwrap_err();
		// a greedy route capture's segments are one path
		parse::<FwdPath>(Value::List(vec![
			Value::str("docs"),
			Value::str("plan.docx"),
		]))
		.unwrap()
		.xpect_eq(Some(fwd_path!("docs/plan.docx")));
		parse::<WsPath>(Value::str("assets/x"))
			.unwrap()
			.xpect_eq(Some(WsPath::from(fwd_path!("assets/x"))));
		parse::<WsPath>(Value::str("/assets/x")).unwrap_err();
		parse::<Duration>(Value::str("50ms"))
			.unwrap()
			.xpect_eq(Some(Duration::from_millis(50)));
		parse::<Date>(Value::str("2026-08-28"))
			.unwrap()
			.xpect_eq(Date::parse("2026-08-28").ok());
		parse::<PrecisionDate>(Value::str("2026-08"))
			.unwrap()
			.xpect_eq(PrecisionDate::parse("2026-08").ok());
		parse::<GlobFilter>(Value::str("guestbook.*"))
			.unwrap()
			.xpect_eq(Some(GlobFilter::default().with_include("guestbook.*")));
		parse::<GlobFilter>(Value::new_list(["a", "b"]))
			.unwrap()
			.xpect_eq(Some(
				GlobFilter::default().with_include("a").with_include("b"),
			));
		parse::<GlobPattern>(Value::str("*.md"))
			.unwrap()
			.xpect_eq(Some(GlobPattern::new("*.md")));
		parse::<ValueSchema>(Value::str("u64"))
			.unwrap()
			.xpect_eq(Some(ValueSchema::U64(default())));
	}

	/// Each entry DECLINES the shape it has nothing to say about, so the
	/// structural path takes over exactly as for a type with no entry.
	#[crate::test]
	fn declines_other_shapes() {
		parse::<u16>(Value::Bool(true)).unwrap().xpect_none();
		parse::<bool>(Value::Bool(true)).unwrap().xpect_none();
		parse::<String>(Value::Int(1)).unwrap().xpect_none();
		// a `Timestamp` has no entry, so every value declines to the newtype
		// cast over its inner i64, which refuses a string
		parse::<Timestamp>(Value::Int(5)).unwrap().xpect_none();
		parse::<Timestamp>(Value::str("2026-08-28"))
			.unwrap()
			.xpect_none();
		// a struct literal targeting a `GlobFilter` builds structurally
		parse::<GlobFilter>(Value::map()).unwrap().xpect_none();
		parse::<GlobPattern>(Value::Int(1)).unwrap().xpect_none();
		parse::<ValueSchema>(Value::Int(1)).unwrap().xpect_none();
	}

	/// A type with no entry parses to nothing rather than erroring, so the seam
	/// falls through to its structural rules.
	#[crate::test]
	fn an_unregistered_type_declines() {
		#[derive(Reflect)]
		struct NoParser;
		parse::<NoParser>(Value::str("x")).unwrap().xpect_none();
	}

	/// A malformed input is an ERROR, never a decline: it must not fall through
	/// to a value that cannot apply, leaving the target at its default.
	#[crate::test]
	fn malformed_input_errors() {
		message::<u16>(Value::str("nope")).xpect_contains("invalid number");
		// an integer takes only what it holds, never a wrapped cast
		message::<u32>(Value::Int(-1)).xpect_contains("a `u32`, not -1");
		message::<u8>(Value::Uint(300)).xpect_contains("a `u8`, not 300");
		message::<i64>(Value::Float(0.5)).xpect_contains("an `i64`, not 0.5");
		parse::<i64>(Value::Float(2.)).unwrap().xpect_eq(Some(2));
		message::<bool>(Value::str("yes")).xpect_contains("invalid bool");
		// the unit is required, and a bare number carries none
		message::<Duration>(Value::str("50"))
			.xpect_contains("invalid duration");
		message::<Duration>(Value::Uint(50)).xpect_contains("invalid duration");
		message::<Date>(Value::str("yesterday"))
			.xpect_contains("is not a date");
		message::<Date>(Value::Int(5)).xpect_contains("is not a date");
		message::<Date>(Value::str("2026-08"))
			.xpect_contains("expected YYYY-MM-DD");
		message::<PrecisionDate>(Value::Int(2026))
			.xpect_contains("is not a date");
		message::<GlobFilter>(Value::str("["))
			.xpect_contains("invalid glob pattern");
		message::<GlobFilter>(Value::new_list([Value::Int(1)]))
			.xpect_contains("invalid glob pattern");
		message::<GlobPattern>(Value::str("["))
			.xpect_contains("invalid glob pattern");
		message::<ValueSchema>(Value::str("uint64"))
			.xpect_contains("unknown schema")
			.xpect_contains("\"u64\"");
	}

	/// A registered parser wins over the builtin it replaces, the one way a
	/// runtime overrides a spelling. Keyed on a local type so the table stays
	/// as every other test expects it.
	#[crate::test]
	fn a_registered_parser_is_found() {
		#[derive(Debug, PartialEq, Reflect)]
		struct Shout(String);
		LiteralParser::register::<Shout>(LiteralParser::new(
			|value: &Value| match value {
				Value::Str(string) => {
					Ok(Some(Shout(string.to_uppercase().into())))
				}
				_ => Ok(None),
			},
		));
		parse::<Shout>(Value::str("hi"))
			.unwrap()
			.xpect_eq(Some(Shout("HI".into())));
	}

	#[cfg(feature = "bevy_color")]
	#[crate::test]
	fn parses_a_hex_color() {
		use bevy::color::Color;
		use bevy::color::Srgba;
		parse::<Color>(Value::str("#006c4f"))
			.unwrap()
			.xpect_eq(Some(Color::Srgba(Srgba::hex("#006c4f").unwrap())));
		parse::<Color>(Value::Int(1)).unwrap().xpect_none();
		parse::<Color>(Value::str("beetroot")).xpect_err();
	}

	/// A builtin's formatter round trip: `value`'s stored form, the [`Value`]
	/// its serde writes, formats as `text`, the authored `text` formats as
	/// itself, and `text` parses back to `value` exactly.
	#[cfg(feature = "serde")]
	fn formats<T>(value: T, text: &str)
	where
		T: core::fmt::Debug + PartialEq + FromReflect + serde::Serialize,
	{
		let parser = LiteralParser::get(TypeId::of::<T>()).unwrap();
		parser
			.format(&Value::from_serde(&value).unwrap())
			.unwrap()
			.xpect_eq(text);
		parser.format(&Value::str(text)).unwrap().xpect_eq(text);
		parse::<T>(Value::str(text)).unwrap().xpect_eq(Some(value));
	}

	/// The text `value`'s stored form formats as, `None` where none reads
	/// back exactly.
	#[cfg(feature = "serde")]
	fn format<T: 'static + serde::Serialize>(value: T) -> Option<SmolStr> {
		LiteralParser::get(TypeId::of::<T>())
			.unwrap()
			.format(&Value::from_serde(&value).unwrap())
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_duration() {
		formats(Duration::from_secs(30), "30s");
		formats(Duration::from_millis(50), "50ms");
		formats(Duration::from_millis(1500), "1500ms");
		formats(Duration::from_secs(7200), "2h");
		formats(Duration::ZERO, "0s");
		// an authored string the parser refuses has no text
		LiteralParser::get(TypeId::of::<Duration>())
			.unwrap()
			.format(&Value::str("30"))
			.xpect_none();
	}

	#[cfg(all(feature = "serde", feature = "bevy_color"))]
	#[crate::test]
	fn formats_a_color() {
		use bevy::color::Color;
		formats(Color::srgb_u8(255, 136, 0), "#ff8800");
		formats(Color::srgba_u8(255, 136, 0, 128), "#ff880080");
		// a hex cannot hold a channel between two bytes, nor say another
		// color space, so neither has text
		format(Color::srgb(0.5, 0., 0.)).xpect_none();
		format(Color::linear_rgb(1., 0., 0.)).xpect_none();
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_precision_date() {
		formats(PrecisionDate::parse("2026-08").unwrap(), "2026-08");
		formats(PrecisionDate::parse("2026").unwrap(), "2026");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_date() {
		formats(Date::parse("2026-08-28").unwrap(), "2026-08-28");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_year_month() {
		formats(YearMonth::parse("2026-08").unwrap(), "2026-08");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_year() { formats(Year::parse("2026").unwrap(), "2026"); }

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_version() {
		formats(Version::parse("0.1.0").unwrap(), "0.1.0");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_version_req() {
		formats(VersionReq::parse("0.1").unwrap(), "^0.1");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_an_ip_address() {
		formats("0.0.0.0".parse::<IpAddress>().unwrap(), "0.0.0.0");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_store_uri() {
		formats(StoreUri::parse("s3://bucket").unwrap(), "s3://bucket");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_glob_pattern() { formats(GlobPattern::new("*.md"), "*.md"); }

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_url() {
		formats(
			Url::parse("https://beetmania.beet.org/blog").unwrap(),
			"https://beetmania.beet.org/blog",
		);
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_uri() {
		formats(
			Uri::parse("https://beetmania.beet.org").unwrap(),
			"https://beetmania.beet.org",
		);
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_field_path() {
		formats(FieldPath::parse("user.id"), "user.id");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_server_filter() {
		formats(ServerFilter::new("http,ssh"), "http,ssh");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_tid() {
		formats(Tid::parse("3mw72aaeuj22n").unwrap(), "3mw72aaeuj22n");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_an_at_uri() {
		let text = "at://did:plc:z72i7hdynmk6r22z27h6tvur/app.bsky.feed.post/3mw72aaeuj22n";
		formats(AtUri::parse(text).unwrap(), text);
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_record_id() {
		let text = "org.beet.beetmania.todo/self";
		formats(RecordId::parse(text).unwrap(), text);
	}

	/// A validated string primitive formats as the string it is.
	#[cfg(feature = "serde")]
	fn formats_primitive<T>(text: &str)
	where
		T: core::fmt::Debug
			+ PartialEq
			+ FromReflect
			+ serde::Serialize
			+ FromStr<Err = BevyError>,
	{
		formats(T::from_str(text).unwrap(), text);
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_did() {
		formats_primitive::<Did>("did:plc:z72i7hdynmk6r22z27h6tvur");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_an_nsid() { formats_primitive::<Nsid>("app.bsky.feed.post"); }

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_an_rkey() { formats_primitive::<Rkey>("self"); }

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_cid() {
		formats_primitive::<Cid>(
			"bafkreihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku",
		);
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_stage_name() { formats_primitive::<StageName>("prod"); }

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_doc_path() { formats_primitive::<DocPath>("./Card.bsx"); }

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_an_entity_key() {
		formats_primitive::<EntityKey>("0/ul.0/li.1");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_package_name() { formats_primitive::<PackageName>("todos"); }

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_branch_name() { formats_primitive::<BranchName>("main"); }

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_runtime_name() { formats_primitive::<RuntimeName>("beet-ui"); }

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_platform() { formats_primitive::<Platform>("browser"); }

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_package_address() {
		formats_primitive::<PackageAddress>("@beetmania.beet.org/site");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn formats_a_permission() {
		formats_primitive::<Permission>(
			"repo:app.bsky.actor.profile?action=update",
		);
	}

	#[cfg(feature = "std")]
	#[crate::test]
	fn parses_a_workspace_relative_path() {
		parse::<AbsPath>(Value::str("assets"))
			.unwrap()
			.xpect_eq(Some(WsPath::from(fwd_path!("assets")).into_abs()));
	}

	#[cfg(feature = "std")]
	#[crate::test]
	fn parses_a_rooted_climbing_or_home_path() {
		parse::<AbsPath>(Value::str("/etc/hosts"))
			.unwrap()
			.xpect_eq(Some(AbsPath::new_unchecked("/etc/hosts")));
		parse::<AbsPath>(Value::str("../sibling"))
			.unwrap()
			.xpect_eq(Some(AbsPath::workspace_root().join("../sibling")));
		parse::<AbsPath>(Value::str("~/.config"))
			.unwrap()
			.xpect_eq(Some(
				AbsPath::new(fs_ext::home_dir().unwrap())
					.unwrap()
					.join(".config"),
			));
	}
}
