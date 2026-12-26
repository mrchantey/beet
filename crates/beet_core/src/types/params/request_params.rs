//! [`RequestParams`]: a request's named inputs, in the order the caller wrote
//! them, and [`PathCaptures`], the inputs its route's path pattern captured.
//!
//! Every transport writes and reads the same four [`ParamInput`]s, so a request
//! means the same thing however it arrived:
//!
//! | input | CLI token | query pair |
//! |---|---|---|
//! | [`Bare`](ParamInput::Bare) | `--key` or `-k` | `key` |
//! | [`Text`](ParamInput::Text) | `--key=text` | `key=text` |
//! | [`Json`](ParamInput::Json) | `--key:=json` | `key:=json` |
//! | [`Remove`](ParamInput::Remove) | `--key:=` | `key:=` |
//!
//! Order is meaning: nothing sorts the occurrences, and equality and hashing
//! are order sensitive. What a consumer reads from them is its
//! [`ParamContract`]'s resolution; the lookups here are the raw view, for
//! forwarding, inspection and a consumer reading no contract.

use crate::prelude::*;

/// What followed the key in one occurrence.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParamInput {
	/// `--key`, `?key`: the key alone, `true` for a bool and a caller error
	/// for anything else.
	Bare,
	/// `--key=text`, `?key=text`, empty text included, decoded by the schema
	/// at its path.
	Text(SmolStr),
	/// `--key:=json`, `?key:=json`, the JSON kept as written.
	Json(SmolStr),
	/// `--key:=`, `?key:=`: the field made absent.
	Remove,
}

/// One named input as the caller wrote it: a key, dotted for a path into a
/// param (`stem.height`), and what followed it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParamEntry {
	/// The key exactly as written: no case folding, no kebab or snake rewrite.
	pub key: SmolStr,
	/// What followed the key.
	pub input: ParamInput,
}

impl ParamEntry {
	/// An occurrence of `key` carrying `input`.
	pub fn new(key: impl Into<SmolStr>, input: ParamInput) -> Self {
		Self {
			key: key.into(),
			input,
		}
	}

	/// This occurrence as a CLI token, ie `--stem.height=0.8`, a single character
	/// key with one dash.
	pub fn to_cli_token(&self) -> String {
		let dashes = match self.key.chars().count() {
			1 => "-",
			_ => "--",
		};
		let key = &self.key;
		match &self.input {
			ParamInput::Bare => format!("{dashes}{key}"),
			ParamInput::Text(text) => format!("{dashes}{key}={text}"),
			ParamInput::Json(json) => format!("{dashes}{key}:={json}"),
			ParamInput::Remove => format!("{dashes}{key}:="),
		}
	}

	/// This occurrence as one encoded query pair, ie `stem.height=0.8`.
	pub fn to_query_pair(&self) -> String {
		self.query_pair(
			percent_ext::PARAM_KEY_SAFE,
			percent_ext::PARAM_VALUE_SAFE,
		)
	}

	/// [`to_query_pair`](Self::to_query_pair) leaving only these unescaped.
	fn query_pair(&self, key_safe: &str, value_safe: &str) -> String {
		let key = percent_ext::encode(&self.key, key_safe);
		match &self.input {
			ParamInput::Bare => key,
			ParamInput::Text(text) => {
				format!("{key}={}", percent_ext::encode(text, value_safe))
			}
			ParamInput::Json(json) => {
				format!("{key}:={}", percent_ext::encode(json, value_safe))
			}
			ParamInput::Remove => format!("{key}:="),
		}
	}

	/// Read one decoded `key` and what followed it: `None` for a bare key, else
	/// the text after `=`, a trailing `:` on the key marking the JSON form.
	fn from_parts(key: &str, value: Option<&str>) -> Self {
		let input = match (key.strip_suffix(':'), value) {
			(_, None) => return Self::new(key, ParamInput::Bare),
			(Some(key), Some("")) => return Self::new(key, ParamInput::Remove),
			(Some(key), Some(json)) => {
				return Self::new(key, ParamInput::Json(json.into()));
			}
			(None, Some(text)) => ParamInput::Text(text.into()),
		};
		Self::new(key, input)
	}
}

/// A request's params: every [`ParamEntry`] in the order the caller wrote
/// them, see the [module](self) docs.
#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestParams(Vec<ParamEntry>);

impl FromIterator<ParamEntry> for RequestParams {
	fn from_iter<I: IntoIterator<Item = ParamEntry>>(iter: I) -> Self {
		Self(iter.into_iter().collect())
	}
}

impl IntoIterator for RequestParams {
	type Item = ParamEntry;
	type IntoIter = alloc::vec::IntoIter<ParamEntry>;
	fn into_iter(self) -> Self::IntoIter { self.0.into_iter() }
}

impl<'a> IntoIterator for &'a RequestParams {
	type Item = &'a ParamEntry;
	type IntoIter = core::slice::Iter<'a, ParamEntry>;
	fn into_iter(self) -> Self::IntoIter { self.0.iter() }
}

impl RequestParams {
	/// The reserved key every token after a CLI `--` lands under, in order.
	pub const NESTED_ARGS: &'static str = "nested-args";

	/// No params.
	pub const fn new() -> Self { Self(Vec::new()) }

	/// Every occurrence, in order.
	pub fn entries(&self) -> &[ParamEntry] { &self.0 }

	/// Every occurrence, in order.
	pub fn iter(&self) -> core::slice::Iter<'_, ParamEntry> { self.0.iter() }

	/// The number of occurrences.
	pub fn len(&self) -> usize { self.0.len() }

	/// Whether there are no occurrences.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// Append an occurrence.
	pub fn push(&mut self, key: impl Into<SmolStr>, input: ParamInput) {
		self.0.push(ParamEntry::new(key, input));
	}

	/// Append an occurrence, returning self for chaining.
	pub fn with(mut self, key: impl Into<SmolStr>, input: ParamInput) -> Self {
		self.push(key, input);
		self
	}

	/// Append `key=text`.
	pub fn push_text(
		&mut self,
		key: impl Into<SmolStr>,
		text: impl Into<SmolStr>,
	) {
		self.push(key, ParamInput::Text(text.into()));
	}

	/// Append the bare `key`.
	pub fn push_bare(&mut self, key: impl Into<SmolStr>) {
		self.push(key, ParamInput::Bare);
	}

	/// Replace every occurrence of `key` with one carrying `input`, in the
	/// place of the first, or at the end when there was none: a value minted
	/// for the request that no earlier caller value may shadow.
	pub fn set(&mut self, key: impl Into<SmolStr>, input: ParamInput) {
		let key = key.into();
		match self.0.iter().position(|entry| entry.key == key) {
			Some(first) => {
				self.0[first].input = input;
				let mut index = 0;
				self.0.retain(|entry| {
					index += 1;
					index - 1 == first || entry.key != key
				});
			}
			None => self.push(key, input),
		}
	}

	/// Append every occurrence of `other`, after these.
	pub fn extend(&mut self, other: impl IntoIterator<Item = ParamEntry>) {
		self.0.extend(other);
	}

	/// Remove every occurrence of `key`, returning whether there were any.
	pub fn remove(&mut self, key: &str) -> bool {
		let len = self.0.len();
		self.0.retain(|entry| entry.key != key);
		self.0.len() != len
	}

	/// Keep only the occurrences `keep` accepts, in order.
	pub fn retain(&mut self, keep: impl FnMut(&ParamEntry) -> bool) {
		self.0.retain(keep);
	}

	/// These with every occurrence `owned` accepts replaced by `changes`,
	/// written where the first of them stood or else last, every other one
	/// kept in place.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// RequestParams::parse_query("lang=en&hue=red&page=2&hue=blue")
	/// 	.replacing(
	/// 		|entry| entry.key == "hue",
	/// 		RequestParams::parse_query("hue=green"),
	/// 	)
	/// 	.to_query()
	/// 	.xpect_eq("lang=en&hue=green&page=2");
	/// ```
	pub fn replacing(
		&self,
		owned: impl Fn(&ParamEntry) -> bool,
		changes: Self,
	) -> Self {
		let first = self.0.iter().position(&owned).unwrap_or(self.0.len());
		let (before, after) = self.0.split_at(first);
		before
			.iter()
			.cloned()
			.chain(changes.0)
			.chain(after.iter().filter(|entry| !owned(entry)).cloned())
			.collect()
	}

	/// Whether any occurrence names `key`.
	pub fn contains(&self, key: &str) -> bool {
		self.0.iter().any(|entry| entry.key == key)
	}

	/// The input of the last occurrence of `key`.
	pub fn last(&self, key: &str) -> Option<&ParamInput> {
		self.0
			.iter()
			.rev()
			.find(|entry| entry.key == key)
			.map(|entry| &entry.input)
	}

	/// Every input of `key`, in order.
	pub fn inputs<'a>(
		&'a self,
		key: &'a str,
	) -> impl Iterator<Item = &'a ParamInput> {
		self.0
			.iter()
			.filter(move |entry| entry.key == key)
			.map(|entry| &entry.input)
	}

	/// The text of the last occurrence of `key`: a [`Text`](ParamInput::Text)
	/// as written, a [`Json`](ParamInput::Json) as its raw JSON, `None` for a
	/// bare key, a removal or an absent one.
	pub fn get(&self, key: &str) -> Option<&str> {
		match self.last(key)? {
			ParamInput::Text(text) | ParamInput::Json(text) => Some(text),
			ParamInput::Bare | ParamInput::Remove => None,
		}
	}

	/// The texts of every occurrence of `key` carrying one, in order, as
	/// [`get`](Self::get) reads each.
	pub fn get_all<'a>(&'a self, key: &'a str) -> Vec<&'a str> {
		self.inputs(key)
			.filter_map(|input| match input {
				ParamInput::Text(text) | ParamInput::Json(text) => {
					Some(text.as_str())
				}
				ParamInput::Bare | ParamInput::Remove => None,
			})
			.collect()
	}

	/// Each distinct key once, in the order it first occurs.
	pub fn keys(&self) -> Vec<&SmolStr> {
		let mut keys = Vec::<&SmolStr>::new();
		for entry in &self.0 {
			if !keys.contains(&&entry.key) {
				keys.push(&entry.key);
			}
		}
		keys
	}

	/// The tokens after a CLI `--`, the [`NESTED_ARGS`](Self::NESTED_ARGS)
	/// occurrences in order.
	pub fn nested_args(&self) -> Vec<&str> { self.get_all(Self::NESTED_ARGS) }

	/// Read an encoded query string, the one query parser: pairs split on `&`,
	/// key and value percent decoded with `+` a space, a pair with no `=` a
	/// bare key, and a key ending in `:` (after decoding) the JSON form.
	pub fn parse_query(query: &str) -> Self {
		query
			.split('&')
			.filter(|pair| !pair.is_empty())
			.map(|pair| {
				let (key, value) = match pair.split_once('=') {
					Some((key, value)) => (key, Some(value)),
					None => (pair, None),
				};
				let key = percent_ext::decode(key, true);
				let value = value.map(|value| percent_ext::decode(value, true));
				ParamEntry::from_parts(&key, value.as_deref())
			})
			.collect()
	}

	/// The encoded query string, every occurrence in order, see the
	/// [module](self) docs.
	pub fn to_query(&self) -> String {
		self.to_query_escaping(
			percent_ext::PARAM_KEY_SAFE,
			percent_ext::PARAM_VALUE_SAFE,
		)
	}

	/// [`to_query`](Self::to_query) leaving only these unescaped in a key and
	/// in a value.
	pub(crate) fn to_query_escaping(
		&self,
		key_safe: &str,
		value_safe: &str,
	) -> String {
		self.0
			.iter()
			.map(|entry| entry.query_pair(key_safe, value_safe))
			.collect::<Vec<_>>()
			.join("&")
	}

	/// Read one CLI token: `--key`, `-k`, `--key=text`, `--key:=json` or
	/// `--key:=`. `None` for a positional, which has no leading dash, and for
	/// a lone `-` or `--`.
	pub fn parse_cli_token(token: &str) -> Option<ParamEntry> {
		let body = token
			.strip_prefix("--")
			.or_else(|| token.strip_prefix('-'))?;
		if body.is_empty() {
			return None;
		}
		match body.split_once('=') {
			Some((key, value)) => ParamEntry::from_parts(key, Some(value)),
			None => ParamEntry::from_parts(body, None),
		}
		.xsome()
	}

	/// The CLI tokens, every occurrence in order, the
	/// [`NESTED_ARGS`](Self::NESTED_ARGS) last as a `--` tail.
	pub fn to_argv(&self) -> Vec<String> {
		let mut argv = self
			.0
			.iter()
			.filter(|entry| entry.key != Self::NESTED_ARGS)
			.map(ParamEntry::to_cli_token)
			.collect::<Vec<_>>();
		let nested = self.nested_args();
		if !nested.is_empty() {
			argv.push("--".into());
			argv.extend(nested.into_iter().map(String::from));
		}
		argv
	}
}

impl core::fmt::Display for RequestParams {
	/// The encoded query string, see [`to_query`](Self::to_query).
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(&self.to_query())
	}
}

/// What a route's path pattern captured from the request path, ie the `id`
/// of `/users/:id` and the segments of `check/*entry`: a source of its own
/// beside the [`RequestParams`], applied before them by a resolution and
/// never overridden by one.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
pub struct PathCaptures(Vec<PathCapture>);

/// One capture of a [`PathCaptures`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PathCapture {
	/// The capture's name as the pattern spells it, ie `run-wasm-args`.
	pub name: SmolStr,
	/// The segments it matched, in order: one for a `:id`, every remaining
	/// one for a greedy `*entry`.
	pub segments: Vec<SmolStr>,
}

impl PathCapture {
	/// The segments a capture reads `text` from, the inverse of
	/// [`PathCaptures::joined`] for one taking the `rest` of a path: split at
	/// each `/`, but a `/` splitting off an empty segment, ie a url's scheme,
	/// is kept by the one segment holding the text whole, as any other
	/// capture's is. None for an empty text.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// PathCapture::split("a/b", true).len().xpect_eq(2);
	/// PathCapture::split("http://a.example", true).len().xpect_eq(1);
	/// PathCapture::split("a/b", false).len().xpect_eq(1);
	/// PathCapture::split("", true).len().xpect_eq(0);
	/// ```
	pub fn split(text: &str, rest: bool) -> Vec<SmolStr> {
		if text.is_empty() {
			return Vec::new();
		}
		let segments = text.split('/').collect::<Vec<_>>();
		match rest && !segments.contains(&"") {
			true => segments.into_iter().map(SmolStr::from).collect(),
			false => vec![text.into()],
		}
	}
}

impl PathCaptures {
	/// No captures.
	pub const fn new() -> Self { Self(Vec::new()) }

	/// Record the `segments` captured under `name`, appending to an earlier
	/// capture of the same name.
	pub fn push(
		&mut self,
		name: impl Into<SmolStr>,
		segments: impl IntoIterator<Item = SmolStr>,
	) {
		let name = name.into();
		match self.0.iter_mut().find(|capture| capture.name == name) {
			Some(capture) => capture.segments.extend(segments),
			None => self.0.push(PathCapture {
				name,
				segments: segments.into_iter().collect(),
			}),
		}
	}

	/// Every capture, in pattern order.
	pub fn iter(&self) -> core::slice::Iter<'_, PathCapture> { self.0.iter() }

	/// Whether nothing was captured.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// The number of captures.
	pub fn len(&self) -> usize { self.0.len() }

	/// The segments captured under `name`, by its name or flag spelling.
	pub fn get(&self, name: &str) -> Option<&[SmolStr]> {
		self.0
			.iter()
			.find(|capture| field_name_ext::same_key(&capture.name, name))
			.map(|capture| capture.segments.as_slice())
	}

	/// The segments captured under `name` joined as the path they were, ie
	/// `acme/01-plan` for `build/*rubric`.
	pub fn joined(&self, name: &str) -> Option<String> {
		self.get(name).map(|segments| segments.join("/"))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn query(query: &str) -> Vec<(String, ParamInput)> {
		RequestParams::parse_query(query)
			.into_iter()
			.map(|entry| (entry.key.to_string(), entry.input))
			.collect()
	}

	/// Every input survives the query both ways, a bare key apart from empty
	/// text and the marker read after decoding.
	#[crate::test]
	fn query_round_trips_every_input() {
		let params = RequestParams::new()
			.with("flag", ParamInput::Bare)
			.with("empty", ParamInput::Text("".into()))
			.with("name", ParamInput::Text("a&b=c#d".into()))
			.with("tags", ParamInput::Json(r#"["x"]"#.into()))
			.with("label", ParamInput::Remove);
		let encoded = params.to_query();
		encoded.xpect_eq(
			"flag&empty=&name=a%26b%3Dc%23d&tags:=%5B%22x%22%5D&label:=",
		);
		RequestParams::parse_query(&encoded).xpect_eq(params);
		// the marker is recognised after decoding
		query("tags%3A=%5B%5D")
			.xpect_eq(vec![("tags".into(), ParamInput::Json("[]".into()))]);
	}

	/// `+` is a space and `%XX` decodes, a key included.
	#[crate::test]
	fn query_decodes() {
		query("name=a+b&name=a%2Bb&name=%C3%A9&a%20b=1").xpect_eq(vec![
			("name".into(), ParamInput::Text("a b".into())),
			("name".into(), ParamInput::Text("a+b".into())),
			("name".into(), ParamInput::Text("é".into())),
			("a b".into(), ParamInput::Text("1".into())),
		]);
	}

	/// Order is meaning: two requests differing only in order are unequal.
	#[crate::test]
	fn order_is_meaning() {
		RequestParams::parse_query("b=1&a=2")
			.xpect_not_eq(RequestParams::parse_query("a=2&b=1"));
		RequestParams::parse_query("b=1&a=2")
			.to_query()
			.xpect_eq("b=1&a=2");
	}

	/// `set` replaces every occurrence in the place of the first.
	#[crate::test]
	fn set_replaces_every_occurrence() {
		let mut params = RequestParams::parse_query("a=1&b=2&a=3");
		params.set("a", ParamInput::Text("minted".into()));
		params.to_query().xpect_eq("a=minted&b=2");
		params.set("c", ParamInput::Bare);
		params.to_query().xpect_eq("a=minted&b=2&c");
	}

	/// The raw lookups read the last occurrence.
	#[crate::test]
	fn lookups_read_the_last() {
		let params = RequestParams::parse_query("a=1&b&a=2&c:=");
		params.get("a").xpect_eq(Some("2"));
		params.get_all("a").xpect_eq(vec!["1", "2"]);
		params.get("b").xpect_none();
		params.contains("b").xpect_true();
		params.get("c").xpect_none();
		params.keys().len().xpect_eq(3);
	}

	/// The CLI tokens read and write the same four inputs, the `--` tail
	/// last.
	#[crate::test]
	fn argv_round_trips() {
		let params = RequestParams::new()
			.with("v", ParamInput::Bare)
			.with(RequestParams::NESTED_ARGS, ParamInput::Text("a".into()))
			.with("stem.height", ParamInput::Text("0.8".into()))
			.with("tags", ParamInput::Json("[]".into()))
			.with("label", ParamInput::Remove)
			.with(RequestParams::NESTED_ARGS, ParamInput::Text("--b".into()));
		params.to_argv().xpect_eq(vec![
			"-v".to_string(),
			"--stem.height=0.8".into(),
			"--tags:=[]".into(),
			"--label:=".into(),
			"--".into(),
			"a".into(),
			"--b".into(),
		]);
		RequestParams::parse_cli_token("--x:=null")
			.unwrap()
			.input
			.xpect_eq(ParamInput::Json("null".into()));
		RequestParams::parse_cli_token("-").xpect_none();
		RequestParams::parse_cli_token("pos").xpect_none();
	}

	#[crate::test]
	fn captures_read_by_either_spelling() {
		let mut captures = PathCaptures::new();
		captures.push("run-wasm-args", ["a".into(), "b.wasm".into()]);
		captures
			.joined("run_wasm_args")
			.xpect_eq(Some("a/b.wasm".to_string()));
		captures.get("nope").xpect_none();
	}
}
