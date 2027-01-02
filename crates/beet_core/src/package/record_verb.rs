//! The six verbs a package's record takes ([`RecordVerb`]), one change as its
//! client sends it ([`RecordOp`]), who sent it ([`Caller`]) and the typed
//! refusal of a verb its [`Grants`] do not give the caller
//! ([`GrantRefusal`]).
use crate::prelude::*;

/// The six verbs. Three act on a collection, a record's
/// lifecycle: read, create and delete. Three act on a field: set, and
/// increment and decrement, which a counter takes alone. An operation earns
/// a verb when two concurrent uses both survive, so two creates with fresh
/// keys, two increments and two deletes all hold where two sets lose one.
#[derive(
	Debug,
	Clone,
	Copy,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Reflect,
	Serialize,
	Deserialize,
)]
#[serde(rename_all = "snake_case")]
#[reflect(
	Serialize,
	Deserialize,
	@ValueSchema::unit_enum("RecordVerb", [
		"read", "create", "delete", "set", "increment", "decrement"
	])
)]
pub enum RecordVerb {
	/// Read a record.
	Read,
	/// Create a record.
	Create,
	/// Delete a record.
	Delete,
	/// Set a field, the last write winning.
	Set,
	/// Add to a counter.
	Increment,
	/// Take from a counter.
	Decrement,
}

impl RecordVerb {
	/// Whether the verb acts on a field rather than the whole record.
	pub fn on_field(&self) -> bool {
		matches!(self, Self::Set | Self::Increment | Self::Decrement)
	}
}

impl core::fmt::Display for RecordVerb {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(match self {
			Self::Read => "read",
			Self::Create => "create",
			Self::Delete => "delete",
			Self::Set => "set",
			Self::Increment => "increment",
			Self::Decrement => "decrement",
		})
	}
}

/// One change to a record, as a client sends it to the package's server:
/// the verb and its arguments, never the record it makes, so the server
/// checks the change against its [`Grants`] and applies it to the record it
/// holds. Read is a request of its own and never a change.
///
/// ```
/// # use beet_core::prelude::*;
/// let op = RecordOp::increment("count");
/// op.verb().xpect_eq(RecordVerb::Increment);
/// Value::from_serde(&op)
/// 	.unwrap()
/// 	.xpect_eq(value!({ "verb": "increment", "field": "count", "by": 1 }));
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "verb", rename_all = "snake_case", deny_unknown_fields)]
pub enum RecordOp {
	/// Create the record holding `value`, refused where it exists.
	Create {
		/// The record, each counter at its default.
		#[serde(with = "atproto_value_serde")]
		value: Value,
	},
	/// Delete the record.
	Delete,
	/// Set the fields `value` names, merged by field into the record, a
	/// group's fields by field and anything else replaced whole.
	Set {
		/// The fields set, a map of the record's shape.
		#[serde(with = "atproto_value_serde")]
		value: Value,
	},
	/// Add `by` to the counter `field`.
	Increment {
		/// The counter's field path, ie `count`.
		field: SmolStr,
		/// How much, one unless given.
		#[serde(default = "RecordOp::one")]
		by: u64,
	},
	/// Take `by` from the counter `field`.
	Decrement {
		/// The counter's field path.
		field: SmolStr,
		/// How much, one unless given.
		#[serde(default = "RecordOp::one")]
		by: u64,
	},
}

impl RecordOp {
	fn one() -> u64 { 1 }

	/// An increment of `field` by one.
	pub fn increment(field: impl Into<SmolStr>) -> Self {
		Self::Increment {
			field: field.into(),
			by: 1,
		}
	}

	/// A decrement of `field` by one.
	pub fn decrement(field: impl Into<SmolStr>) -> Self {
		Self::Decrement {
			field: field.into(),
			by: 1,
		}
	}

	/// The verbs that change `held` into `next` under `decl`, a counter's
	/// change its increment or decrement and every other field's a set of
	/// what changed, so a change of the whole value a client holds still
	/// sums with another's: an absent record is created, or where its key
	/// is the collection's one literal key, changed from its default.
	pub fn diff(
		decl: &CollectionDecl,
		held: Option<&Value>,
		next: Option<&Value>,
	) -> Result<Vec<Self>> {
		let grants = &decl.grants;
		let default = decl.default_value().unwrap_or(Value::Map(default()));
		let mut ops = Vec::new();
		let (from, next) = match (held, next) {
			(_, None) => {
				if held.is_some() {
					ops.push(Self::Delete);
				}
				return ops.xok();
			}
			(Some(held), Some(next)) => (held, next),
			(None, Some(next)) => match decl.key {
				RecordKeyKind::Literal(_) => (&default, next),
				_ => {
					// created at each counter's default, then moved
					let mut created = next.clone();
					for field in grants.counters() {
						let path = FieldPath::parse(field);
						if let Some(start) = default.get_path(path.as_slice()) {
							created.set_path(path.as_slice(), start.clone())?;
						}
					}
					ops.push(Self::Create { value: created });
					Self::diff_counters(grants, &default, next, &mut ops)?;
					return ops.xok();
				}
			},
		};
		let mut set = Map::default();
		Self::diff_fields(grants, from, next, "", &mut set);
		if !set.is_empty() {
			ops.push(Self::Set {
				value: Value::Map(set),
			});
		}
		Self::diff_counters(grants, from, next, &mut ops)?;
		ops.xok()
	}

	/// A record of `decl` two devices changed since `base`, the one they both
	/// started from: `upstream` with each field `local` changed laid over it,
	/// one both changed as the later has it, `local` where `is_later`, and
	/// every counter moved by both. The rule [`PatchRecord::merge`] keeps for a
	/// patch, over a record's own fields.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let fields = ValueSchema::Struct(StructSchema::default());
	/// let decl =
	/// 	CollectionDecl::table(nsid!("org.example.note"), RecordKeyKind::Tid, fields);
	/// let base = value!({ "title": "plant", "done": false });
	/// let local = value!({ "title": "plant the beans", "done": false });
	/// let upstream = value!({ "title": "plant", "done": true });
	/// RecordOp::merge(&decl, Some(&base), &local, &upstream, false)
	/// 	.unwrap()
	/// 	.xpect_eq(value!({ "title": "plant the beans", "done": true }));
	/// ```
	///
	/// ## Errors
	/// Errors where a counter holds no integer or leaves the `i64` range.
	pub fn merge(
		decl: &CollectionDecl,
		base: Option<&Value>,
		local: &Value,
		upstream: &Value,
		is_later: bool,
	) -> Result<Value> {
		let grants = &decl.grants;
		let (set, fields) = Self::changed(decl, base, local);
		let (_, elsewhere) = Self::changed(decl, base, upstream);
		let mut merged = upstream.clone();
		for field in fields {
			if !is_later && elsewhere.contains(&field) {
				continue;
			}
			let path = FieldPath::parse(&field);
			match set.get_path(path.as_slice()) {
				Some(value) => {
					merged.set_path(path.as_slice(), value.clone())?
				}
				None => {}
			}
		}
		let mut moves = Vec::new();
		let default = decl.default_value().unwrap_or(Value::Map(default()));
		let base = base.unwrap_or(&default);
		Self::diff_counters(grants, base, local, &mut moves)?;
		for op in moves {
			op.make_on(&mut merged, grants)?;
		}
		merged.xok()
	}

	/// The fields of a record of `decl` that `side`, one of two versions
	/// [merged](Self::merge) into `merged`, set since `base` and `merged` has
	/// otherwise, by path. A counter loses nothing, and a field `side` cleared
	/// is not told of.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let fields = ValueSchema::Struct(StructSchema::default());
	/// let decl =
	/// 	CollectionDecl::table(nsid!("org.example.note"), RecordKeyKind::Tid, fields);
	/// let base = value!({ "title": "plant", "done": false });
	/// let phone = value!({ "title": "plant at five", "done": true });
	/// let merged = value!({ "title": "plant at nine", "done": true });
	/// RecordOp::fields_lost(&decl, Some(&base), &phone, &merged)
	/// 	.xpect_eq(vec!["title"]);
	/// ```
	pub fn fields_lost(
		decl: &CollectionDecl,
		base: Option<&Value>,
		side: &Value,
		merged: &Value,
	) -> Vec<SmolStr> {
		let (set, mut fields) = Self::changed(decl, base, side);
		fields.retain(|field| {
			let path = FieldPath::parse(field);
			match set.get_path(path.as_slice()) {
				None | Some(Value::Null) => false,
				lost => merged.get_path(path.as_slice()) != lost,
			}
		});
		fields
	}

	/// What `next`, a record of `decl`, sets since `base`, and each field of
	/// it by path, a counter never among them.
	fn changed(
		decl: &CollectionDecl,
		base: Option<&Value>,
		next: &Value,
	) -> (Value, Vec<SmolStr>) {
		let default = decl.default_value().unwrap_or(Value::Map(default()));
		// one neither had was begun by each from its default, a field either
		// left out being no change to it
		let is_begun = base.is_none();
		let mut set = Map::default();
		Self::diff_fields(
			&decl.grants,
			base.unwrap_or(&default),
			next,
			"",
			&mut set,
		);
		let set = Value::Map(set);
		let mut fields = decl.grants.fields_set(&set);
		fields.retain(|field| {
			!is_begun
				|| !matches!(
					set.get_path(FieldPath::parse(field).as_slice()),
					Some(Value::Null)
				)
		});
		(set, fields)
	}

	/// Into `set`, each field other than a counter that `next` changes from
	/// `from` below `prefix`, a group descended into where its fields are
	/// granted apart, a field `next` drops set null.
	fn diff_fields(
		grants: &Grants,
		from: &Value,
		next: &Value,
		prefix: &str,
		set: &mut Map,
	) {
		let (Value::Map(from_map), Value::Map(next_map)) = (from, next) else {
			return;
		};
		let path_of = |key: &str| -> SmolStr {
			match prefix {
				"" => key.into(),
				prefix => format!("{prefix}.{key}").into(),
			}
		};
		for (key, value) in next_map.0.iter() {
			let path = path_of(key);
			if grants.is_counter(&path) {
				continue;
			}
			let held = from_map.0.get(key.as_str());
			match (value, held, grants.is_group(&path)) {
				(Value::Map(_), Some(held @ Value::Map(_)), true) => {
					let mut inner = Map::default();
					Self::diff_fields(grants, held, value, &path, &mut inner);
					if !inner.is_empty() {
						set.insert(key.clone(), Value::Map(inner));
					}
				}
				_ if held != Some(value) => {
					set.insert(key.clone(), value.clone());
				}
				_ => {}
			}
		}
		for key in from_map.0.keys() {
			let path = path_of(key);
			if !next_map.0.contains_key(key.as_str())
				&& !grants.is_counter(&path)
			{
				set.insert(key.clone(), Value::Null);
			}
		}
	}

	/// Push the increment or decrement of each counter `next` moves from
	/// `from`.
	fn diff_counters(
		grants: &Grants,
		from: &Value,
		next: &Value,
		ops: &mut Vec<Self>,
	) -> Result {
		let count = |value: &Value, path: &FieldPath| -> Result<i64> {
			match value.get_path(path.as_slice()) {
				None | Some(Value::Null) => 0.xok(),
				Some(count) => count.as_i64(),
			}
		};
		for field in grants.counters() {
			let path = FieldPath::parse(field);
			let by = count(next, &path)? - count(from, &path)?;
			match by.signum() {
				1 => ops.push(Self::Increment {
					field: field.clone(),
					by: by.unsigned_abs(),
				}),
				-1 => ops.push(Self::Decrement {
					field: field.clone(),
					by: by.unsigned_abs(),
				}),
				_ => {}
			}
		}
		OK
	}

	/// Make this field verb on `value`, a record of the collection `grants`
	/// are of: a set writes each field it names whole, a counter moves
	/// from zero where it holds none. A create or a delete changes no field.
	///
	/// ## Errors
	/// Errors where a counter would leave the `i64` range, or holds no
	/// integer.
	pub fn make_on(&self, value: &mut Value, grants: &Grants) -> Result {
		match self {
			Self::Set { value: set } => {
				for field in grants.fields_set(set) {
					let path = FieldPath::parse(&field);
					let at = set
						.get_path(path.as_slice())
						.cloned()
						.unwrap_or(Value::Null);
					value.set_path(path.as_slice(), at)?;
				}
				OK
			}
			Self::Increment { field, by } | Self::Decrement { field, by } => {
				let path = FieldPath::parse(field);
				let count = match value.get_path(path.as_slice()) {
					None | Some(Value::Null) => 0,
					Some(count) => count.as_i64()?,
				};
				let by = i64::try_from(*by)
					.map_err(|_| bevyhow!("`{field}` cannot move by {by}"))?;
				match self {
					Self::Increment { .. } => count.checked_add(by),
					_ => count.checked_sub(by),
				}
				.ok_or_else(|| {
					bevyhow!(
						"the counter `{field}` at {count} cannot move by {by}"
					)
				})
				.and_then(|moved| value.set_path(path.as_slice(), moved))
			}
			Self::Create { .. } | Self::Delete => OK,
		}
	}

	/// Whether it only moves a counter, so sums with another's in any order.
	pub fn is_move(&self) -> bool {
		matches!(self, Self::Increment { .. } | Self::Decrement { .. })
	}

	/// The verb it is.
	pub fn verb(&self) -> RecordVerb {
		match self {
			Self::Create { .. } => RecordVerb::Create,
			Self::Delete => RecordVerb::Delete,
			Self::Set { .. } => RecordVerb::Set,
			Self::Increment { .. } => RecordVerb::Increment,
			Self::Decrement { .. } => RecordVerb::Decrement,
		}
	}
}

/// Who changes a package's records, as its server proved it: a visitor
/// proving nothing, an account proving its did, one of the package's own
/// actions, or the package's own process, holding its runtime key, which
/// holds every verb as its records' single writer.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Caller {
	/// Nobody it could name.
	#[default]
	Anonymous,
	/// The account `did`, signed in.
	Account(Did),
	/// The package's action at its route's path, run by its server, which
	/// holds what is granted to `action:<path>` and to anyone.
	Action(FwdPath),
	/// The package's own process.
	Package,
}

impl Caller {
	/// The account it is, `None` for anyone else.
	pub fn did(&self) -> Option<&Did> {
		match self {
			Self::Account(did) => Some(did),
			_ => None,
		}
	}

	/// Whether what `owner` opened is this caller's. An anonymous caller
	/// owns nothing, since any other is anonymous too.
	pub fn is_owner(&self, owner: &Self) -> bool {
		*self != Self::Anonymous && self == owner
	}
}

impl core::fmt::Display for Caller {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Anonymous => write!(f, "an anonymous caller"),
			Self::Account(did) => write!(f, "`{did}`"),
			Self::Action(path) => write!(f, "the action `{path}`"),
			Self::Package => write!(f, "the package's own process"),
		}
	}
}

/// What a grant is checked against: the caller, the record's creator and
/// what the caller is in the package's space.
#[derive(Debug, Clone, Copy)]
pub struct GrantContext<'a> {
	/// Who asks.
	pub caller: &'a Caller,
	/// The record's creator, the caller for a create, `None` where it has
	/// none.
	pub author: Option<&'a Did>,
	/// What the caller is in the package's space.
	pub access: &'a CallerAccess,
}

impl Grantee {
	/// Whether `cx`'s caller holds what this grants: the package's own
	/// process holds everything, an action what is granted to it by its
	/// path, so a remote caller holds an action's grant only by calling it,
	/// and an account what `members` and each role it holds are granted.
	pub fn admits(&self, cx: &GrantContext) -> bool {
		match (self, cx.caller) {
			(_, Caller::Package) => true,
			(Self::Anyone, _) => true,
			(Self::Action(granted), Caller::Action(path)) => granted == path,
			(Self::SignedIn, Caller::Account(_)) => true,
			(Self::Members, Caller::Account(_)) => {
				cx.access.known().is_some_and(|access| access.read)
			}
			(Self::Role(role), Caller::Account(_)) => {
				cx.access.known().is_some_and(|access| access.holds(role))
			}
			(Self::Author, Caller::Account(did)) => cx.author == Some(did),
			_ => false,
		}
	}

	/// Whether any of `grantees` is held by what an account is in the
	/// package's space.
	fn any_needs_access(grantees: &[Self]) -> bool {
		grantees.iter().any(Self::needs_access)
	}

	/// Whether it is held by what an account is in the package's space, so a
	/// check needs the caller's [`CallerAccess`].
	pub fn needs_access(&self) -> bool {
		matches!(self, Self::Members | Self::Role(_))
	}
}

impl Grants {
	/// Whether any verb is granted to members or a role, so a check needs
	/// the caller's [`CallerAccess`].
	pub fn needs_access(&self) -> bool {
		self.all()
			.any(|grantees| Grantee::any_needs_access(grantees))
	}

	/// Whether anyone reads the collection's records, signed in or not, so
	/// what is written in them is already public: a seed of the collection,
	/// a file of the package anyone reads, gives away nothing the records do
	/// not. Of any other, even that it changed tells somebody who may not read
	/// it what those who may are doing.
	pub fn reads_publicly(&self) -> bool {
		self.read.contains(&Grantee::Anyone)
	}

	/// Every role a verb is granted to, each once, in order.
	pub fn roles(&self) -> BTreeSet<RoleId> {
		self.all()
			.flatten()
			.filter_map(|grantee| match grantee {
				Grantee::Role(role) => Some(role.clone()),
				_ => None,
			})
			.collect()
	}

	/// Every verb's grantees.
	fn all(&self) -> impl Iterator<Item = &Vec<Grantee>> {
		[&self.read, &self.create, &self.delete].into_iter().chain(
			self.fields.values().flat_map(|field| {
				[&field.set, &field.increment, &field.decrement]
					.into_iter()
					.flatten()
			}),
		)
	}

	/// The grantees of the collection verb `verb`, refusing a field verb.
	fn of_record(&self, verb: RecordVerb) -> &[Grantee] {
		match verb {
			RecordVerb::Read => &self.read,
			RecordVerb::Create => &self.create,
			RecordVerb::Delete => &self.delete,
			RecordVerb::Set | RecordVerb::Increment | RecordVerb::Decrement => {
				&[]
			}
		}
	}

	/// The refusal of a verb naming none of the fields these grant.
	fn no_field(&self) -> GrantRefusalKind {
		GrantRefusalKind::NoField {
			fields: self.fields.keys().cloned().collect(),
		}
	}

	/// The grantees of the field verb `verb` on `field`.
	fn of_field(
		&self,
		verb: RecordVerb,
		field: &str,
	) -> Result<&[Grantee], GrantRefusalKind> {
		let Some(grants) = self.fields.get(field) else {
			return Err(self.no_field());
		};
		let (holders, kind) = match verb {
			RecordVerb::Set => (&grants.set, GrantRefusalKind::Counter),
			RecordVerb::Increment => {
				(&grants.increment, GrantRefusalKind::NoCounter)
			}
			RecordVerb::Decrement => {
				(&grants.decrement, GrantRefusalKind::NoCounter)
			}
			RecordVerb::Read | RecordVerb::Create | RecordVerb::Delete => {
				return Ok(self.of_record(verb));
			}
		};
		holders.as_deref().ok_or(kind)
	}

	/// Each counter's field path, a field taking no set.
	pub fn counters(&self) -> impl Iterator<Item = &SmolStr> {
		self.fields
			.iter()
			.filter(|(_, grants)| grants.set.is_none())
			.map(|(field, _)| field)
	}

	/// Whether `path` is a counter's.
	pub fn is_counter(&self, path: &str) -> bool {
		self.fields
			.get(path)
			.is_some_and(|grants| grants.set.is_none())
	}

	/// Whether `path` is a group whose fields are granted apart.
	fn is_group(&self, path: &str) -> bool {
		let group = format!("{path}.");
		self.fields.keys().any(|field| field.starts_with(&group))
	}

	/// The fields a set of `value` names, by path: a group's fields where
	/// it names them by a map, the group whole where it does not.
	pub fn fields_set(&self, value: &Value) -> Vec<SmolStr> {
		let mut touched = Vec::new();
		self.touch(value, "", &mut touched);
		touched
	}

	fn touch(&self, value: &Value, prefix: &str, touched: &mut Vec<SmolStr>) {
		let Value::Map(map) = value else {
			return;
		};
		for (key, value) in map.0.iter() {
			let path: SmolStr = match prefix {
				"" => key.clone(),
				prefix => format!("{prefix}.{key}").into(),
			};
			match (value, self.is_group(&path)) {
				(Value::Map(_), true) => self.touch(value, &path, touched),
				_ => touched.push(path),
			}
		}
	}

	/// Refuse `op` on the record `key` of `collection` where a verb it makes
	/// is held by none of `cx`, every field a set names checked apart.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] naming the verb, the field and who
	/// holds it.
	pub fn check(
		&self,
		collection: &Nsid,
		key: &Rkey,
		op: &RecordOp,
		cx: &GrantContext,
	) -> Result<(), GrantRefusal> {
		let verb = op.verb();
		let refuse =
			|field: Option<SmolStr>, kind: GrantRefusalKind| GrantRefusal {
				collection: collection.clone(),
				key: key.clone(),
				verb,
				field,
				caller: cx.caller.clone(),
				kind,
			};
		let check = |field: Option<&str>| -> Result<(), GrantRefusal> {
			let holders = match field {
				Some(field) => self
					.of_field(verb, field)
					.map_err(|kind| refuse(Some(field.into()), kind))?,
				None => self.of_record(verb),
			};
			match holders.iter().any(|grantee| grantee.admits(cx)) {
				true => Ok(()),
				false => Err(refuse(
					field.map(SmolStr::from),
					GrantRefusalKind::not_held(holders, cx.access),
				)),
			}
		};
		match op {
			RecordOp::Create { .. } | RecordOp::Delete => check(None),
			RecordOp::Set { value } => {
				let touched = self.fields_set(value);
				if touched.is_empty() {
					return Err(refuse(None, self.no_field()));
				}
				touched.iter().try_for_each(|field| check(Some(field)))
			}
			RecordOp::Increment { field, by }
			| RecordOp::Decrement { field, by } => {
				check(Some(field))?;
				match (*by, cx.caller) {
					(0 | 1, _) | (_, Caller::Package | Caller::Action(_)) => {
						Ok(())
					}
					(by, _) => Err(refuse(
						Some(field.clone()),
						GrantRefusalKind::Step { by },
					)),
				}
			}
		}
	}

	/// Whether `cx` holds `verb` on a record, a field's verb held on
	/// `field`, or on any field where that names none: what a page asks
	/// before it shows a control, the check itself being
	/// [`check`](Self::check).
	pub fn holds(
		&self,
		verb: RecordVerb,
		field: Option<&str>,
		cx: &GrantContext,
	) -> bool {
		let admits = |holders: &[Grantee]| {
			holders.iter().any(|grantee| grantee.admits(cx))
		};
		match (verb.on_field(), field) {
			(false, _) => admits(self.of_record(verb)),
			(true, Some(field)) => self.of_field(verb, field).is_ok_and(admits),
			(true, None) => self
				.fields
				.keys()
				.any(|field| self.of_field(verb, field).is_ok_and(admits)),
		}
	}

	/// Which records of `collection` `cx`'s caller reads: every one, or, where
	/// only `author` grants it the read, those it created.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] naming who reads it, where the caller
	/// reads none, or may read every one and who is in the package's space
	/// could not be read.
	pub fn read_reach(
		&self,
		collection: &Nsid,
		key: Option<&Rkey>,
		cx: &GrantContext,
	) -> Result<ReadReach, GrantRefusal> {
		match (self.check_read(collection, key, cx), cx.caller) {
			(Ok(()), _) => Ok(ReadReach::Every),
			(
				Err(GrantRefusal {
					kind: GrantRefusalKind::NotHeld { .. },
					..
				}),
				Caller::Account(did),
			) if self.read.contains(&Grantee::Author) => Ok(ReadReach::Own(did.clone())),
			(Err(refusal), _) => Err(refusal),
		}
	}

	/// Whether somebody may read only some of the collection's records, its
	/// creators their own where not every account reads them all, so nothing
	/// said of the rest may reach them.
	pub fn is_partly_read(&self) -> bool {
		self.read.contains(&Grantee::Author)
			&& !self.read.iter().any(|grantee| {
				matches!(grantee, Grantee::Anyone | Grantee::SignedIn)
			})
	}

	/// Refuse a read of the record `key` of `collection` where `cx` holds
	/// no read.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] naming who reads it.
	pub fn check_read(
		&self,
		collection: &Nsid,
		key: Option<&Rkey>,
		cx: &GrantContext,
	) -> Result<(), GrantRefusal> {
		match self.read.iter().any(|grantee| grantee.admits(cx)) {
			true => Ok(()),
			false => Err(GrantRefusal {
				collection: collection.clone(),
				key: key.cloned().unwrap_or(Rkey::SELF),
				verb: RecordVerb::Read,
				field: None,
				caller: cx.caller.clone(),
				kind: GrantRefusalKind::not_held(&self.read, cx.access),
			}),
		}
	}
}

/// Which records of a collection a caller reads ([`Grants::read_reach`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadReach {
	/// Every one.
	Every,
	/// Those this account created.
	Own(Did),
}

impl ReadReach {
	/// Whether a record `author` created is read.
	pub fn admits(&self, author: Option<&Did>) -> bool {
		match self {
			Self::Every => true,
			Self::Own(did) => author == Some(did),
		}
	}
}

/// A verb refused by a package collection's [`Grants`], the typed error the
/// package's server answers (`403`, the refusal as json) and its client
/// raises, so the page renders it where it asked.
#[derive(
	Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize,
)]
#[error("{}", self.message())]
pub struct GrantRefusal {
	/// The collection.
	pub collection: Nsid,
	/// The record's key.
	pub key: Rkey,
	/// The verb refused.
	pub verb: RecordVerb,
	/// The field, for a field verb.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub field: Option<SmolStr>,
	/// Who asked.
	pub caller: Caller,
	/// Why.
	pub kind: GrantRefusalKind,
}

/// Why a verb is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GrantRefusalKind {
	/// Its holders, none of them the caller.
	NotHeld {
		/// Who holds it.
		holders: Vec<Grantee>,
	},
	/// Its holders, a member or a role among them, while who is in the
	/// package's space could not be read: the caller may hold it, and asks
	/// again.
	Unread {
		/// Who holds it.
		holders: Vec<Grantee>,
		/// Why who is in the space could not be read.
		why: SmolStr,
	},
	/// The collection declares no such field.
	NoField {
		/// Those it declares.
		#[serde(default)]
		fields: Vec<SmolStr>,
	},
	/// The field is a counter, which takes increment and decrement alone.
	Counter,
	/// The field is no counter, so it takes set alone.
	NoCounter,
	/// A counter moves by one at a time for any caller outside the
	/// package, and this moves it by more.
	Step {
		/// How far it moves.
		by: u64,
	},
}

impl GrantRefusalKind {
	/// A verb `holders` hold and a caller of `access` does not.
	fn not_held(holders: &[Grantee], access: &CallerAccess) -> Self {
		let holders = holders.to_vec();
		match access {
			CallerAccess::Unread { why }
				if Grantee::any_needs_access(&holders) =>
			{
				Self::Unread {
					holders,
					why: why.clone(),
				}
			}
			_ => Self::NotHeld { holders },
		}
	}
}

impl GrantRefusal {
	/// The refusal `err` is, where it is one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }

	/// Whether `err` says its caller may not, and not that who may is unread
	/// for now ([`GrantRefusalKind::Unread`]).
	pub fn is_settled(err: &BevyError) -> bool {
		Self::of(err).is_some_and(|refusal| {
			!matches!(refusal.kind, GrantRefusalKind::Unread { .. })
		})
	}

	fn message(&self) -> String {
		let target = match &self.field {
			Some(field) => {
				format!("`{field}` of `{}/{}`", self.collection, self.key)
			}
			None => format!("`{}/{}`", self.collection, self.key),
		};
		let verb = self.verb;
		match &self.kind {
			GrantRefusalKind::NoField { fields } => format!(
				"{verb} names no field of {target}'s collection, whose fields \
				 are {}",
				fields
					.iter()
					.map(|field| format!("`{field}`"))
					.collect::<Vec<_>>()
					.join(", ")
			),
			GrantRefusalKind::Counter => format!(
				"{target} is a counter, which takes increment and decrement \
				 alone, never {verb}"
			),
			GrantRefusalKind::NoCounter => {
				format!("{target} is no counter, so it takes set, never {verb}")
			}
			GrantRefusalKind::Step { by } => format!(
				"{target} moves by one at a time for {}, and this {verb} \
				 moves it by {by}",
				self.caller
			),
			GrantRefusalKind::NotHeld { holders } => {
				let held = Self::held_by(holders);
				format!(
					"{} may not {verb} {target}: its collection grants that to \
					 {held}",
					self.caller
				)
			}
			GrantRefusalKind::Unread { holders, why } => format!(
				"{} may not {verb} {target}: its collection grants \
				 that to {}, and who is in the package's space cannot be \
				 read just now: {why}",
				self.caller,
				Self::held_by(holders)
			),
		}
	}

	/// Who holds a verb, as a refusal says it: the action to call where one
	/// holds it.
	fn held_by(holders: &[Grantee]) -> String {
		holders
			.iter()
			.map(|grantee| match grantee {
				Grantee::Anyone => "anyone".into(),
				Grantee::SignedIn => "anyone signed in".into(),
				Grantee::Members => "the package's members".into(),
				Grantee::Author => "the record's author".into(),
				Grantee::Role(role) => {
					format!("whoever holds the role `{role}`")
				}
				Grantee::Nobody => "the package itself alone".into(),
				Grantee::Action(path) => {
					format!("the action `{path}` alone, so call it")
				}
			})
			.collect::<Vec<_>>()
			.join(" or ")
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn grants() -> Grants {
		let mut grants = Grants {
			read: vec![Grantee::Anyone],
			create: vec![Grantee::Members],
			delete: vec![Grantee::Author],
			set: None,
			fields: default(),
		};
		grants.fields.insert("count".into(), FieldGrants {
			set: None,
			increment: Some(vec![Grantee::Anyone]),
			decrement: Some(vec![Grantee::Nobody]),
		});
		grants.fields.insert("title".into(), FieldGrants {
			set: Some(vec![
				Grantee::Author,
				Grantee::Role(RoleId::parse("mod").unwrap()),
			]),
			..default()
		});
		grants.fields.insert("address".into(), FieldGrants {
			set: Some(vec![Grantee::SignedIn]),
			..default()
		});
		grants.fields.insert("address.city".into(), FieldGrants {
			set: Some(vec![Grantee::Action(fwd_path!("moves"))]),
			..default()
		});
		grants
	}

	fn did(text: &str) -> Did { Did::parse(text).unwrap() }

	fn check(op: RecordOp, caller: Caller, author: Option<&Did>) -> Result {
		check_access(op, caller, author, &CallerAccess::None)
	}

	fn check_access(
		op: RecordOp,
		caller: Caller,
		author: Option<&Did>,
		access: &CallerAccess,
	) -> Result {
		let cx = GrantContext {
			caller: &caller,
			author,
			access,
		};
		grants()
			.check(&nsid!("org.beet.test.todo"), &Rkey::SELF, &op, &cx)
			.map_err(BevyError::from)
	}

	#[crate::test]
	fn checks_each_verb_against_its_holders() {
		let ada = did("did:web:ada.example");
		check(RecordOp::increment("count"), Caller::Anonymous, None).unwrap();
		// a forged set of a counter
		check(
			RecordOp::Set {
				value: value!({ "count": 1000000 }),
			},
			Caller::Anonymous,
			None,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("is a counter");
		check(RecordOp::decrement("count"), Caller::Anonymous, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("grants that to the package itself alone");
		// the package's own process holds every verb
		check(RecordOp::decrement("count"), Caller::Package, None).unwrap();
		// a member alone creates
		check(
			RecordOp::Create { value: value!({}) },
			Caller::Account(ada.clone()),
			None,
		)
		.unwrap_err();
		// the author sets the title, and no stranger
		let title = RecordOp::Set {
			value: value!({ "title": "milk" }),
		};
		check(title.clone(), Caller::Account(ada.clone()), Some(&ada)).unwrap();
		check(
			title,
			Caller::Account(did("did:web:bob.example")),
			Some(&ada),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("the record's author or whoever holds the role `mod`");
		// a group's fields are checked apart, the action named
		check(
			RecordOp::Set {
				value: value!({ "address": { "city": "Hobart" } }),
			},
			Caller::Account(ada.clone()),
			None,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("`address.city`")
		.xpect_contains("the action `moves` alone, so call it");
		// a group set whole is the group's
		check(
			RecordOp::Set {
				value: value!({ "address": null }),
			},
			Caller::Account(ada),
			None,
		)
		.unwrap();
		check(
			RecordOp::Set {
				value: value!({ "colour": "red" }),
			},
			Caller::Package,
			None,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("names no field")
		.xpect_contains("whose fields are `address`, ")
		.xpect_contains("`title`");
		check(RecordOp::increment("title"), Caller::Package, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("is no counter");
	}

	/// A set is refused unless the caller holds every field it names, not the
	/// first alone: a set bundling a held field with one the caller may not set
	/// is refused for the field they may not.
	#[crate::test]
	fn a_set_holds_every_field_it_names() {
		let bob = did("did:web:bob.example");
		// address is a signed-in account's to set, title the author's or a
		// moderator's: bob is neither, so the set is refused for the title it
		// also names, though he holds the address beside it.
		check(
			RecordOp::Set {
				value: value!({ "address": "home", "title": "milk" }),
			},
			Caller::Account(bob),
			None,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("`title`");
	}

	/// A set that names no field of the collection is refused, so an empty
	/// change is never silently taken as held.
	#[crate::test]
	fn a_set_that_names_no_field_is_refused() {
		check(RecordOp::Set { value: value!({}) }, Caller::Package, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("names no field");
	}

	/// `members` admits an account let in to read, a role whoever holds it,
	/// and neither one the other's.
	#[crate::test]
	fn an_account_holds_what_its_standing_does() {
		let bob = did("did:web:bob.example");
		let create = RecordOp::Create { value: value!({}) };
		let title = RecordOp::Set {
			value: value!({ "title": "milk" }),
		};
		let checked = |op: &RecordOp, access: &CallerAccess| {
			check_access(op.clone(), Caller::Account(bob.clone()), None, access)
		};
		let member = MemberAccess::listed(bob.clone(), true, true).into();
		checked(&create, &member).unwrap();
		checked(&title, &member).unwrap_err();
		let moderator = MemberAccess {
			roles: vec![RoleId::parse("mod").unwrap()],
			..MemberAccess::none(bob.clone())
		}
		.into();
		checked(&title, &moderator).unwrap();
		checked(&create, &moderator).unwrap_err();
		grants().needs_access().xpect_true();
		grants()
			.roles()
			.into_iter()
			.collect::<Vec<_>>()
			.xpect_eq(vec![RoleId::parse("mod").unwrap()]);
	}

	/// While who is in the space cannot be read, what members and roles hold
	/// is refused saying so, and everyone else's goes on.
	#[crate::test]
	fn an_unread_space_refuses_members_alone() {
		let bob = Caller::Account(did("did:web:bob.example"));
		let unread = CallerAccess::Unread {
			why: "the host did not answer".into(),
		};
		check_access(
			RecordOp::Create { value: value!({}) },
			bob.clone(),
			None,
			&unread,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("the package's members")
		.xpect_contains("cannot be read just now: the host did not answer");
		check_access(RecordOp::increment("count"), bob.clone(), None, &unread)
			.unwrap();
		check_access(RecordOp::Delete, bob, None, &unread)
			.unwrap_err()
			.to_string()
			.xpect_contains("grants that to the record's author");
	}

	#[crate::test]
	fn a_refusal_round_trips() {
		let refusal =
			check(RecordOp::decrement("count"), Caller::Anonymous, None)
				.unwrap_err();
		let refusal = GrantRefusal::of(&refusal).unwrap().clone();
		let value = Value::from_serde(&refusal).unwrap();
		value
			.into_serde::<GrantRefusal>()
			.unwrap()
			.xpect_eq(refusal);
	}

	fn decl(key: RecordKeyKind) -> CollectionDecl {
		CollectionDecl {
			name: nsid!("org.beet.test.todo"),
			owner: Owner::Package,
			from: None,
			kept: default(),
			permissions: default(),
			key,
			grants: grants(),
			fields: Some(ValueSchema::Struct(StructSchema {
				fields: vec![
					NamedFieldSchema::new(
						"title",
						ValueSchema::String(default()),
					)
					.with_on_missing(OnMissing::Zero),
					NamedFieldSchema::new("count", ValueSchema::I64(default()))
						.with_on_missing(OnMissing::Zero),
				],
				..default()
			})),
			fields_document: None,
			seed: None,
			typed: false,
			component: false,
			labels: None,
		}
	}

	#[crate::test]
	fn diffs_a_change_into_its_verbs() {
		let tid = decl(RecordKeyKind::Tid);
		let held = value!({ "title": "Sow", "count": 2 });
		// a counter moves, every other field changed is set
		RecordOp::diff(
			&tid,
			Some(&held),
			Some(&value!({ "title": "Sow beets", "count": 3 })),
		)
		.unwrap()
		.xpect_eq(vec![
			RecordOp::Set {
				value: value!({ "title": "Sow beets" }),
			},
			RecordOp::increment("count"),
		]);
		RecordOp::diff(&tid, Some(&held), Some(&held))
			.unwrap()
			.xpect_empty();
		RecordOp::diff(&tid, Some(&held), None)
			.unwrap()
			.xpect_eq(vec![RecordOp::Delete]);
		// created at the counter's default, then moved
		RecordOp::diff(&tid, None, Some(&held))
			.unwrap()
			.xpect_eq(vec![
				RecordOp::Create {
					value: value!({ "title": "Sow", "count": 0 }),
				},
				RecordOp::Increment {
					field: "count".into(),
					by: 2,
				},
			]);
		// the one literal key's record changes from its default
		RecordOp::diff(
			&decl(RecordKeyKind::Literal(Rkey::SELF)),
			None,
			Some(&value!({ "title": "", "count": 1 })),
		)
		.unwrap()
		.xpect_eq(vec![RecordOp::increment("count")]);
	}
}
