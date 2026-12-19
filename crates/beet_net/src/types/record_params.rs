//! [`RecordParams`]: a record bound to the query of the page showing it.
use super::props_projection::PropsProjection;
use crate::prelude::*;
use beet_core::prelude::*;

/// Binds the [`Record`] on its entity to the query of the page showing it
/// (design items 309 and 345): the url's params seed the record as the page
/// is built, and an edit of it replaces them, with no navigation, no route
/// invoked and nothing saved.
///
/// ```html
/// <div {Record{id:"org.beet.beetmania.logo"}} {RecordParams{select:"design"}}>
/// 	<Instance document="design/Logo.bsx" props=$record/>
/// </div>
/// ```
///
/// - **Its fields**: the record's, its collection's fields for a named
///   record and its authored value's shape for an inline one
///   ([`ValueSchema::shaped_by`]), a record with neither refused at compile
///   ([`UNSHAPED`](Self::UNSHAPED)), narrowed by `only` and `except`, each
///   pinned path and each sensitive field left out, which no url sets or
///   carries. `key` is the root's request name, a parent segment for an
///   object root (`?logo.stem.height=0.8`) and required for any other.
/// - **No selection**: the url lays over the fields' defaults alone, so a
///   link shows its sender's value to anyone, and the record is held on its
///   entity, reading and writing nothing stored.
/// - **A selection**, the param `select` names holding a record key of the
///   record's collection: that record is bound, the url's other params laid
///   over it in the session layer nearest it, a [`Draft`]'s, else one of
///   its own, so a draft's save writes them into it. A selection naming no
///   record is marked ([`RecordParamsFault`]) and the url laid over the
///   defaults. Without `select` a named record is unselected, its id naming
///   only its collection.
/// - **Arriving writes nothing**, and a malformed param is marked, never
///   read as its default.
///
/// The address bar encodes the changes from the base it was laid over, the
/// defaults or the selected record. A share link ([`share`](Self::share))
/// encodes the whole value from the defaults, every recipient's, and drops
/// the selection. A param the adapter does not own, `utm_source` or a route
/// input, survives every update untouched and in place.
///
/// [`Record`]: beet_core::prelude::Record
/// [`Draft`]: https://docs.rs/beet_scene
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", reflect(SceneMeta))]
pub struct RecordParams {
	/// The top level fields the url carries, every field when empty.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub only: Vec<SmolStr>,
	/// The top level fields the url never carries.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub except: Vec<SmolStr>,
	/// The paths fixed to the base's values, dotted for a nested field,
	/// which the url never sets or carries.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub pin: Vec<SmolStr>,
	/// The root's request name, a parent segment for an object root and
	/// required for any other.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub key: Option<SmolStr>,
	/// The param holding the key of the record of the bound record's
	/// collection the url selects.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub select: Option<SmolStr>,
	/// The params of the request the page is built for, captured as it is
	/// built.
	#[reflect(ignore)]
	#[cfg_attr(feature = "serde", serde(skip))]
	request: Option<RequestParams>,
}

/// What a [`RecordParams`]'s record is read by and laid over, set once the url
/// is laid over it: what the address bar and a share link encode from. A
/// clone binds its own, so it is never cloned.
#[derive(Debug, Clone, PartialEq, Component)]
#[component(clone_behavior = Ignore)]
pub struct RecordParamsBinding {
	/// The record's schema, its collection's fields or its default's shape.
	pub schema: ValueSchema,
	/// The fields' defaults every recipient holds, what a share link
	/// encodes from.
	pub defaults: Value,
	/// What the url was laid over, the defaults or the selected record as
	/// its owner's layer holds it: what the address bar encodes from.
	pub base: Value,
	/// What the url's `select` param says with each write, a listed row's
	/// name, so opening another row rewrites it; `None` leaves the url's
	/// selection as it stands.
	pub selected: Option<SmolStr>,
}

/// What is wrong with what a [`RecordParams`]'s url says, marked on the bound
/// record's entity and each element it holds, and raised once: the record
/// shows its base and the url is kept as written until an edit replaces it.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(
	on_insert = Classes::mark(RecordParamsFault::classes),
	on_discard = Classes::unmark(RecordParamsFault::classes)
)]
pub struct RecordParamsFault {
	/// Which way it is wrong.
	pub kind: RecordParamsFaultKind,
	/// What was wrong, as the url said it.
	pub message: SmolStr,
}

/// Which way a [`RecordParamsFault`] is wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordParamsFaultKind {
	/// A param the adapter owns does not read under its fields.
	Malformed,
	/// The selection names no record of the user's.
	Unselected,
}

impl RecordParamsFaultKind {
	/// Its word, the terminal's mark, ie `malformed`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Malformed => "malformed",
			Self::Unselected => "unselected",
		}
	}

	/// The class an element it marks carries, ie `record-params-malformed`.
	pub fn class(&self) -> ClassName {
		ClassName::new_static(match self {
			Self::Malformed => "record-params-malformed",
			Self::Unselected => "record-params-unselected",
		})
	}
}

impl RecordParamsFault {
	/// The class every faulted element carries, beside its kind's, ie
	/// `record-params-malformed`.
	pub const FAILED: ClassName = ClassName::new_static("record-params-failed");

	/// A fault of `kind`, saying `message`.
	pub fn new(
		kind: RecordParamsFaultKind,
		message: impl Into<SmolStr>,
	) -> Self {
		Self {
			kind,
			message: message.into(),
		}
	}

	/// The classes an element it marks carries, `record-params-failed` and its
	/// kind's.
	pub fn classes(&self) -> [ClassName; 2] {
		[Self::FAILED, self.kind.class()]
	}
}

/// A [`RecordParams`]'s edit its url does not say: too long to write, or a
/// history write its tab refused. Marked on the record's entity and each
/// element it holds while the edit and what shows it stay, the url left as
/// last written and never shared as current, until an edit fits again.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(
	on_insert = Classes::mark(RecordParamsStale::classes),
	on_discard = Classes::unmark(RecordParamsStale::classes)
)]
pub struct RecordParamsStale {
	/// Why the url does not say it.
	pub kind: RecordParamsStaleKind,
	/// What refused it.
	pub message: SmolStr,
}

/// Why a [`RecordParamsStale`] url does not say its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordParamsStaleKind {
	/// The url would be longer than [`RecordParams::MAX_URL_LENGTH`].
	Overflow,
	/// The tab refused the history write.
	History,
}

impl RecordParamsStaleKind {
	/// Its word, the terminal's mark, ie `overflow`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Overflow => "overflow",
			Self::History => "history",
		}
	}

	/// The class an element it marks carries, ie `record-params-overflow`.
	pub fn class(&self) -> ClassName {
		ClassName::new_static(match self {
			Self::Overflow => "record-params-overflow",
			Self::History => "record-params-history",
		})
	}
}

impl RecordParamsStale {
	/// The class every element whose url is stale carries, beside its
	/// kind's.
	pub const STALE: ClassName = ClassName::new_static("record-params-stale");

	/// A stale url of `kind`, saying `message`.
	pub fn new(
		kind: RecordParamsStaleKind,
		message: impl Into<SmolStr>,
	) -> Self {
		Self {
			kind,
			message: message.into(),
		}
	}

	/// The classes an element it marks carries, `record-params-stale` and its
	/// kind's.
	pub fn classes(&self) -> [ClassName; 2] { [Self::STALE, self.kind.class()] }
}

impl RecordParams {
	/// The name its declarations go by, in `--help` and a conflict.
	pub const NAME: &'static str = "RecordParams";

	/// The longest url a [`RecordParams`] writes, counted after encoding with its
	/// origin, path, query and fragment: a conservative product policy, a
	/// longer one left unwritten rather than cut.
	pub const MAX_URL_LENGTH: usize = 2048;

	/// The refusal of a [`RecordParams`] whose record has no shape to declare
	/// its params from, neither an authored value nor a collection.
	pub const UNSHAPED: &'static str = "a `RecordParams` declares its params from its record, which has no shape: author its value, `{Record{value:{count:0}}}`, or name a collection, `{Record{id:\"org.example.counter\"}}`";

	/// The params of the request the page is built for, `None` where it is
	/// built for none.
	pub fn request(&self) -> Option<&RequestParams> { self.request.as_ref() }

	/// Capture `params` as those of the request the page is built for.
	pub fn set_request(&mut self, params: Option<RequestParams>) {
		self.request = params;
	}

	/// The record key the url selects, `None` where it selects none or
	/// declares no selection.
	///
	/// ## Errors
	///
	/// Errors when the selection is no record key.
	pub fn selection(&self) -> Result<Option<Rkey>> {
		let (Some(select), Some(params)) = (&self.select, &self.request) else {
			return Ok(None);
		};
		params
			.get(select)
			.filter(|key| !key.is_empty())
			.map(Rkey::parse)
			.transpose()
	}

	/// The fields this reads, see [`PropsProjection`].
	fn projection(&self) -> PropsProjection<'_> {
		PropsProjection {
			only: &self.only,
			except: &self.except,
			pin: &self.pin,
			key: self.key.as_ref(),
			adapter: Self::NAME,
		}
	}

	/// What the url carries of a record of the root `schema` laid over
	/// `base`: one param per field, or the one `key` names, each optional,
	/// and each pin's value in `base`. A sensitive field is left out, and
	/// refused where `only` names it.
	///
	/// ## Errors
	///
	/// Errors as [`RequestProps::inputs`] does, and when `only` names a
	/// sensitive field.
	pub fn inputs(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		base: Option<&Value>,
	) -> Result<DocumentInputs> {
		let prepared = PropsProjection::prepared(resolver, schema, 0);
		if let ValueSchema::Struct(root) = &prepared
			&& let Some(field) = root.fields.iter().find(|field| {
				self.only.contains(&field.key)
					&& Self::is_sensitive(&field.schema)
			}) {
			bevybail!(
				"`{}` is sensitive, so no url carries it: remove it from `only`",
				field.key
			);
		}
		let mut inputs = self.projection().inputs(&prepared, base)?;
		inputs.fields.retain_mut(|field| {
			Self::strip_sensitive(&mut field.schema);
			!Self::is_sensitive(&field.schema)
		});
		inputs.xok()
	}

	/// The contract [`inputs`](Self::inputs) are, a named schema standing for
	/// a Rust type read by that type's parser.
	///
	/// ## Errors
	///
	/// Errors as [`inputs`](Self::inputs) does.
	pub fn contract(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		base: Option<&Value>,
	) -> Result<ParamContract> {
		self.inputs(resolver, schema, base)?
			.contract(resolver.types())
	}

	/// What a route showing the record declares: its
	/// [`inputs`](Self::inputs) and the selection param, each owned, so
	/// nothing else reads it.
	///
	/// ## Errors
	///
	/// Errors as [`inputs`](Self::inputs) does, and when the selection
	/// param is no param name or one of the record's.
	pub fn declared(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		base: Option<&Value>,
	) -> Result<DocumentInputs> {
		let mut inputs = self.inputs(resolver, schema, base)?;
		if let Some(select) = &self.select {
			if inputs.fields.iter().any(|field| field.key == *select) {
				bevybail!(
					"`select` names `{select}`, a field of the record, so the url could not tell a selection from an edit"
				);
			}
			inputs = inputs.with(DocumentInputs::new(
				[NamedFieldSchema {
					description: Some(
						"the key of the record the url selects, its base"
							.into(),
					),
					..NamedFieldSchema::new(
						select.clone(),
						ValueSchema::String(default()),
					)
				}],
				[],
			)?)?;
		}
		inputs.owned().xok()
	}

	/// The record the url says, laid over `base`, see
	/// [`apply`](Self::apply): `base` itself where the page is built for no
	/// request.
	///
	/// ## Errors
	///
	/// Errors as [`apply`](Self::apply) does.
	pub fn resolve(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		base: Value,
	) -> Result<Value> {
		match &self.request {
			Some(params) => self.apply(resolver, schema, base, params),
			None => base.xok(),
		}
	}

	/// `params` laid over `base`: each param the adapter owns applied in
	/// order, the rest passed over, each named type's text read into the form
	/// it stores as.
	///
	/// ## Errors
	///
	/// Errors where the adapter does not fit the schema, and with every
	/// param that does not read.
	pub fn apply(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		base: Value,
		params: &RequestParams,
	) -> Result<Value> {
		let projection = self.projection();
		let contract = self.contract(resolver, schema, Some(&base))?;
		let resolved = contract
			.resolver()
			.with_complete(false)
			.with_base(projection.base(base)?)
			.resolve(params)?
			.value;
		let mut value = projection.root(resolved).unwrap_or_default();
		if let Some(types) = resolver.types() {
			let prepared = PropsProjection::prepared(resolver, schema, 0);
			PropsProjection::store(&mut value, &prepared, types)?;
		}
		value.xok()
	}

	/// The params turning `base` into `value`, what the address bar
	/// carries: nothing pinned or sensitive, and no emitted path a prefix of
	/// another.
	///
	/// ## Errors
	///
	/// Errors where the adapter does not fit the schema.
	pub fn encode(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		value: &Value,
		base: &Value,
	) -> Result<RequestParams> {
		let projection = self.projection();
		self.contract(resolver, schema, Some(base))?
			.encode_from(
				&projection.base(value.clone())?,
				&projection.base(base.clone())?,
			)
			.xok()
	}

	/// The share link of `value` from `url`: its changes from the
	/// `defaults` every recipient holds, the selection dropped, every param
	/// the adapter does not own kept in place.
	///
	/// ## Errors
	///
	/// Errors where the adapter does not fit the schema.
	pub fn share(
		&self,
		resolver: SchemaResolver,
		schema: &ValueSchema,
		url: &Url,
		value: &Value,
		defaults: &Value,
	) -> Result<Url> {
		let contract = self.contract(resolver, schema, Some(defaults))?;
		let changes = self.encode(resolver, schema, value, defaults)?;
		let mut url = self.url_with(&contract, url, changes);
		if let Some(select) = &self.select {
			url.params_mut().remove(select);
		}
		url.xok()
	}

	/// `url` with every param `contract` owns replaced by `changes`, written
	/// where the first of them stood or else last, every other param kept in
	/// place.
	pub fn url_with(
		&self,
		contract: &ParamContract,
		url: &Url,
		changes: RequestParams,
	) -> Url {
		let mut url = url.clone();
		let owned = |entry: &ParamEntry| {
			self.select.as_deref() != Some(entry.key.as_str())
				&& contract.declares(&entry.key)
		};
		let entries = url.params().entries();
		let position = entries.iter().position(owned);
		let mut kept = entries
			.iter()
			.filter(|entry| !owned(entry))
			.cloned()
			.collect::<Vec<_>>();
		let at = position
			.map(|position| {
				entries[..position]
					.iter()
					.filter(|entry| !owned(entry))
					.count()
			})
			.unwrap_or(kept.len());
		kept.splice(at..at, changes.iter().cloned());
		let params = url.params_mut();
		params.retain(|_| false);
		params.extend(kept);
		url
	}

	/// Whether `url` already says `selected`, where it is one: a selection
	/// left as it stands is said by any url.
	pub fn says_selection(
		&self,
		url: &Url,
		selected: Option<&SmolStr>,
	) -> bool {
		match (&self.select, selected) {
			(Some(select), Some(selected)) => {
				url.params().get(select) == Some(selected.as_str())
			}
			_ => true,
		}
	}

	/// `url` saying `selected` in the `select` param, in its place or else
	/// last, where it is one.
	pub fn url_selecting(
		&self,
		mut url: Url,
		selected: Option<&SmolStr>,
	) -> Url {
		if let (Some(select), Some(selected)) = (&self.select, selected) {
			url.params_mut()
				.set(select.clone(), ParamInput::Text(selected.clone()));
		}
		url
	}

	/// Refuse `url` where it is longer than
	/// [`MAX_URL_LENGTH`](Self::MAX_URL_LENGTH).
	///
	/// ## Errors
	///
	/// Errors naming its length when it is.
	pub fn assert_fits(url: &str) -> Result {
		match url.len() > Self::MAX_URL_LENGTH {
			true => bevybail!(
				"the url is {} characters, longer than the {} a `RecordParams` writes",
				url.len(),
				Self::MAX_URL_LENGTH
			),
			false => Ok(()),
		}
	}

	/// Whether `schema` is a sensitive string, seen through `Optional`.
	fn is_sensitive(schema: &ValueSchema) -> bool {
		match schema {
			ValueSchema::Optional(inner) => Self::is_sensitive(inner),
			ValueSchema::String(string) => string.sensitive,
			_ => false,
		}
	}

	/// Remove every sensitive field beneath `schema`.
	fn strip_sensitive(schema: &mut ValueSchema) {
		match schema {
			ValueSchema::Optional(inner) => Self::strip_sensitive(inner),
			ValueSchema::Struct(root) => {
				root.fields
					.retain(|field| !Self::is_sensitive(&field.schema));
				for field in &mut root.fields {
					Self::strip_sensitive(&mut field.schema);
				}
			}
			_ => {}
		}
	}
}

#[cfg(test)]
mod test {
	use super::super::props_projection::fixture::schema;
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// What every recipient holds.
	fn defaults() -> Value { schema().default_value() }

	/// `record_params` built for a request of `query`.
	fn at(mut record_params: RecordParams, query: &str) -> RecordParams {
		record_params.set_request(Some(RequestParams::parse_query(query)));
		record_params
	}

	/// `value` encoded from `base` by `record_params` and read back over it.
	fn round_trip(
		record_params: &RecordParams,
		schema: &ValueSchema,
		value: Value,
		base: Value,
	) -> Value {
		let changes = record_params
			.encode(default(), schema, &value, &base)
			.unwrap();
		// through the query, as a link carries them
		let params = RequestParams::parse_query(&changes.to_query());
		record_params
			.apply(default(), schema, base, &params)
			.unwrap()
	}

	#[beet_core::test]
	fn lays_its_params_over_the_base() {
		at(default(), "utm_source=x&stem.height=0.8&tags=a&tags=b")
			.resolve(default(), &schema(), defaults())
			.unwrap()
			.xpect_eq(value!({
				"mode": "auto",
				"stem": { "height": 0.8, "width": 0 },
				"tags": ["a", "b"]
			}));
	}

	#[beet_core::test]
	fn a_malformed_param_is_refused() {
		at(default(), "stem.height=tall")
			.resolve(default(), &schema(), defaults())
			.unwrap_err()
			.to_string()
			.xpect_contains("stem.height");
	}

	#[beet_core::test]
	fn round_trips_nested_sparse_changes() {
		let record_params = RecordParams::default();
		for value in [
			value!({ "mode": "auto", "stem": { "height": 0.8, "width": 0 }, "tags": [] }),
			value!({ "mode": "dark", "stem": { "height": 0.5, "width": 4 }, "tags": ["[x]", "b"] }),
			value!({ "mode": "a&b=c#d é", "stem": { "height": 0.5, "width": 0 }, "tags": [""] }),
			defaults(),
		] {
			round_trip(&record_params, &schema(), value.clone(), defaults())
				.xpect_eq(value);
		}
	}

	#[beet_core::test]
	fn round_trips_a_root_scalar_and_list() {
		let count = RecordParams {
			key: Some("count".into()),
			..default()
		};
		let schema = ValueSchema::shaped_by(&value!(3));
		round_trip(&count, &schema, value!(4), value!(3)).xpect_eq(value!(4));
		let tags = RecordParams {
			key: Some("tags".into()),
			..default()
		};
		let schema = ValueSchema::shaped_by(&value!(["a"]));
		for value in [value!(["b", "c"]), value!([])] {
			round_trip(&tags, &schema, value.clone(), value!(["a"]))
				.xpect_eq(value);
		}
	}

	#[beet_core::test]
	fn changes_from_a_selected_base() {
		let record_params = RecordParams {
			select: Some("design".into()),
			..default()
		};
		let base = value!({ "mode": "dark", "stem": { "height": 0.7, "width": 2 }, "tags": ["a"] });
		let value = value!({ "mode": "dark", "stem": { "height": 0.9, "width": 2 }, "tags": ["a"] });
		record_params
			.encode(default(), &schema(), &value, &base)
			.unwrap()
			.to_query()
			.xpect_eq("stem.height=0.9");
		round_trip(&record_params, &schema(), value.clone(), base)
			.xpect_eq(value);
	}

	#[beet_core::test]
	fn replaces_only_its_own_params_in_place() {
		let record_params = RecordParams {
			select: Some("design".into()),
			..default()
		};
		let contract = record_params
			.contract(default(), &schema(), Some(&defaults()))
			.unwrap();
		let url = Url::coerce(
			"/logo?utm_source=x&stem.height=0.2&design=abc&tags=a&page=2#top",
		);
		record_params
			.url_with(
				&contract,
				&url,
				RequestParams::parse_query("stem.height=0.8"),
			)
			.to_string()
			.xpect_eq(
				"/logo?utm_source=x&stem.height=0.8&design=abc&page=2#top",
			);
		// with no param of its own yet, its changes go last
		record_params
			.url_with(
				&contract,
				&Url::coerce("/logo?page=2"),
				RequestParams::parse_query("mode=dark"),
			)
			.to_string()
			.xpect_eq("/logo?page=2&mode=dark");
	}

	#[beet_core::test]
	fn a_share_link_encodes_from_the_defaults_without_the_selection() {
		let record_params = RecordParams {
			select: Some("design".into()),
			..default()
		};
		let value = value!({ "mode": "dark", "stem": { "height": 0.5, "width": 0 }, "tags": [] });
		record_params
			.share(
				default(),
				&schema(),
				&Url::coerce("/logo?design=abc&stem.height=0.9&page=2"),
				&value,
				&defaults(),
			)
			.unwrap()
			.to_string()
			.xpect_eq("/logo?mode=dark&page=2");
	}

	#[beet_core::test]
	fn leaves_out_the_pinned_and_the_sensitive() {
		let ValueSchema::Struct(mut root) = schema() else {
			unreachable!()
		};
		root.fields.push(
			NamedFieldSchema::new(
				"password",
				ValueSchema::String(StringSchema::default().sensitive()),
			)
			.optional(),
		);
		let schema = ValueSchema::Struct(root);
		let pinned = RecordParams {
			pin: vec!["mode".into()],
			..default()
		};
		pinned
			.contract(default(), &schema, Some(&defaults()))
			.unwrap()
			.fields()
			.iter()
			.map(|field| field.key().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["stem".to_string(), "tags".to_string()]);
		// a pinned field set by the url is refused, never read
		at(pinned, "mode=dark")
			.resolve(default(), &schema, defaults())
			.xpect_err();
		RecordParams {
			only: vec!["password".into()],
			..default()
		}
		.inputs(default(), &schema, Some(&defaults()))
		.unwrap_err()
		.to_string()
		.xpect_contains("sensitive");
	}

	#[beet_core::test]
	fn fits_up_to_its_budget() {
		RecordParams::assert_fits(&"x".repeat(RecordParams::MAX_URL_LENGTH))
			.xpect_ok();
		RecordParams::assert_fits(
			&"x".repeat(RecordParams::MAX_URL_LENGTH + 1),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("2049 characters");
	}

	#[beet_core::test]
	fn counts_a_url_encoded() {
		let url = RecordParams::default()
			.share(
				default(),
				&schema(),
				&Url::coerce("/logo"),
				&value!({ "mode": "é", "stem": { "height": 0.5, "width": 0 }, "tags": [] }),
				&defaults(),
			)
			.unwrap()
			.to_string();
		url.as_str().xpect_eq("/logo?mode=%C3%A9");
		url.len().xpect_eq(17);
	}

	#[beet_core::test]
	fn a_scalar_root_takes_a_key() {
		RecordParams::default()
			.inputs(default(), &ValueSchema::shaped_by(&value!(3)), None)
			.unwrap_err()
			.to_string()
			.xpect_contains("{RecordParams{key: \"value\"}}");
	}
}
