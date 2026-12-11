//! [`PatchRecord`]: `org.beet.patch`, a stored change to a scene a release
//! froze.
use crate::prelude::*;

/// `org.beet.patch`: at this [`target`](Self::target), make this
/// [`change`](Self::change). One collection held once per layer, an author's
/// branch in the package's space among them, each record keyed by the
/// digest of its target ([`rkey`](Self::rkey)), so any device computes the
/// same key for the same target and a layer holds one patch per target.
///
/// Exactly one of `set`, `remove`, `insert` and `move` sits beside the
/// target as siblings, so a person reading the record, in a diagnostic or
/// the edits list, reads what it does: `{ "set": { "hue": 300 } }`. A record
/// holding none or two is refused as it is read.
///
/// An inline record is a patch whose target ends in `org.beet.core#value`,
/// setting fields of that value.
///
/// ```
/// # use beet_core::prelude::*;
/// let patch = PatchRecord::parse(
/// 	"main.bsx#router/org.beet.ui#theme",
/// 	PatchKind::Set(value!({ "hue": 300 })),
/// )
/// .unwrap()
/// .with_branch(BranchName::MAIN);
/// let value = Value::from_serde(&patch).unwrap();
/// value.clone().xpect_eq(value!({
/// 	"target": "main.bsx#router/org.beet.ui#theme",
/// 	"branch": "main",
/// 	"set": { "hue": 300 }
/// }));
/// PatchRecord::read(&patch.rkey(), value).unwrap().xpect_eq(patch);
/// ```
#[derive(Debug, Clone, PartialEq, Get, Serialize, Deserialize)]
#[serde(try_from = "PatchWire", into = "PatchWire")]
pub struct PatchRecord {
	/// The scoped address the change is made at: a document, `#`, then a
	/// place, a component or both, a component with no place naming one of
	/// the scene's resources.
	target: SceneAddress,
	/// The scene record the patch was made against, so a release that moved
	/// its target is noticed. Absent where its writer read no scene record:
	/// an inline record written through the records a package keeps.
	made_against: Option<StrongRef>,
	/// The branch an author's patch belongs to, in a space holding branches
	/// of its own, absent in every other layer.
	branch: Option<BranchName>,
	/// What the patch does at its target.
	change: PatchKind,
}

/// What a patch does at its target, in the order resolve applies them
/// within one layer: inserts, moves, then sets and component removes, then
/// entity removes.
#[derive(Debug, Clone, PartialEq)]
pub enum PatchKind {
	/// Merge into the component the target names by struct field and map
	/// key, replacing an enum, a list or a scalar whole; a component the
	/// entity lacks is added, completed over its type's default as it spawns.
	Set(Value),
	/// Remove the component the target names, or with a place alone the
	/// entity and its subtree.
	Remove,
	/// Add an entity at a place no release mints, its parent's key, `/`, `+`
	/// and a device-minted [`Tid`], ie `0/ul.0/+3lf2a7kq3xc2a`.
	Insert {
		/// The sibling it follows, first among its siblings when `None`.
		after: Option<EntityKey>,
		/// Its components by def id, an entity body.
		components: EntityBody,
	},
	/// Give a place a new parent and the sibling it follows.
	Move {
		/// The new parent, the current one when `None`.
		parent: Option<EntityKey>,
		/// The sibling it follows, first among its siblings when `None`.
		after: Option<EntityKey>,
	},
}

impl AtprotoRecord for PatchRecord {
	const COLLECTION: Nsid = nsid!("org.beet.patch");
}

impl PatchRecord {
	/// A patch making `change` at `target`, in a layer holding no branches,
	/// made against no scene record.
	pub fn new(target: SceneAddress, change: PatchKind) -> Self {
		Self {
			target,
			made_against: None,
			branch: None,
			change,
		}
	}

	/// A patch making `change` at the scoped address `target`.
	///
	/// ## Errors
	/// Errors when `target` is no scoped address.
	pub fn parse(target: &str, change: PatchKind) -> Result<Self> {
		Self::new(SceneAddress::parse(target, AddressRoot::Scene)?, change)
			.xok()
	}

	/// This patch made against the scene record `scene`.
	pub fn with_made_against(mut self, scene: StrongRef) -> Self {
		self.made_against = Some(scene);
		self
	}

	/// This patch on the branch `branch`, an author's.
	pub fn with_branch(mut self, branch: BranchName) -> Self {
		self.branch = Some(branch);
		self
	}

	/// The key a layer holds this patch at: the digest of its target,
	/// `<branch>:` before it for an author's, so one target is one record
	/// per branch.
	pub fn rkey(&self) -> Rkey { Self::rkey_of(&self.target, &self.branch) }

	/// The key a patch at `target` on `branch` is held at.
	pub fn rkey_of(target: &SceneAddress, branch: &Option<BranchName>) -> Rkey {
		match branch {
			Some(branch) => Rkey::digest(&format!("{branch}:{target}")),
			None => Rkey::digest(&target.to_string()),
		}
	}

	/// The patch `value` holds, read at `rkey`, its `$type` ignored.
	///
	/// ## Errors
	/// Errors when `value` is no patch, making none or two changes, and when
	/// its target is not the one `rkey` keys, a digest collision never
	/// silent.
	pub fn read(rkey: &Rkey, value: Value) -> Result<Self> {
		let mut value = value;
		if let Value::Map(map) = &mut value {
			map.remove("$type");
		}
		let patch = value.into_serde::<Self>()?;
		if patch.rkey() != *rkey {
			bevybail!(
				"the patch at `{}` is held at `{rkey}`, the key of another \
				 target",
				patch.target
			);
		}
		patch.xok()
	}

	/// The change written as the record writes it, ie `{ "set": { "hue": 300
	/// } }`, for a person reading it.
	pub fn change_value(&self) -> Value {
		let mut value = Value::from_serde(&PatchWire::of(
			&self.target,
			&None,
			&None,
			&self.change,
		))
		.unwrap_or_default();
		if let Value::Map(map) = &mut value {
			map.remove("target");
		}
		value
	}

	/// The lexicon form of the record: its target and branch as strings,
	/// the scene it was made against by strong ref, and each of the four
	/// changes optional.
	pub fn value_schema() -> ValueSchema {
		let field = |key: &str, schema: ValueSchema, description: &str| {
			NamedFieldSchema::new(key, schema)
				.with_description(SmolStr::from(description))
		};
		let object = |name: &str, description: &str, fields| {
			ValueSchema::Struct(StructSchema {
				name: Some(name.into()),
				description: Some(description.into()),
				allow_additional: false,
				fields,
			})
		};
		let key = |key: &str, description: &str| {
			field(key, ValueSchema::String(default()), description).optional()
		};
		object(
			"PatchRecord",
			"A change to a scene a release froze, keyed by the digest of its \
			 target, making exactly one of set, remove, insert and move.",
			vec![
				field(
					"target",
					ValueSchema::String(default()),
					"The scoped address the change is made at.",
				),
				field(
					"madeAgainst",
					ValueSchema::reference(StrongRef::DEF),
					"The scene record the patch was made against.",
				)
				.optional(),
				key("branch", "The branch an author's patch belongs to."),
				field(
					"set",
					ValueSchema::Any,
					"Fields merged into the component the target names.",
				)
				.optional(),
				field(
					"remove",
					object(
						"PatchRemove",
						"Remove the component or entity the target names.",
						default(),
					),
					"Remove what the target names.",
				)
				.optional(),
				field(
					"insert",
					object(
						"PatchInsert",
						"Add an entity at the place the target names.",
						vec![
							key("after", "The sibling it follows."),
							field(
								"components",
								ValueSchema::Any,
								"Its components by def id.",
							),
						],
					),
					"Add an entity.",
				)
				.optional(),
				field(
					"move",
					object(
						"PatchMove",
						"Give the place the target names a new parent and the \
						 sibling it follows.",
						vec![
							key("parent", "The new parent."),
							key("after", "The sibling it follows."),
						],
					),
					"Move an entity.",
				)
				.optional(),
			],
		)
	}
}

/// The record as written: exactly one of `set`, `remove`, `insert` and
/// `move` beside the target.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchWire {
	target: SmolStr,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	made_against: Option<StrongRef>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	branch: Option<BranchName>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	set: Option<Value>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	remove: Option<RemoveWire>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	insert: Option<InsertWire>,
	#[serde(default, rename = "move", skip_serializing_if = "Option::is_none")]
	r#move: Option<MoveWire>,
}

/// A remove names nothing beyond its target, so it is the empty object.
#[derive(Serialize, Deserialize)]
struct RemoveWire {}

#[derive(Serialize, Deserialize)]
struct InsertWire {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	after: Option<EntityKey>,
	components: EntityBody,
}

#[derive(Serialize, Deserialize)]
struct MoveWire {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	parent: Option<EntityKey>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	after: Option<EntityKey>,
}

impl PatchWire {
	fn of(
		target: &SceneAddress,
		made_against: &Option<StrongRef>,
		branch: &Option<BranchName>,
		change: &PatchKind,
	) -> Self {
		let mut wire = Self {
			target: target.to_string().into(),
			made_against: made_against.clone(),
			branch: branch.clone(),
			set: None,
			remove: None,
			insert: None,
			r#move: None,
		};
		match change.clone() {
			PatchKind::Set(value) => wire.set = Some(value),
			PatchKind::Remove => wire.remove = Some(RemoveWire {}),
			PatchKind::Insert { after, components } => {
				wire.insert = Some(InsertWire { after, components })
			}
			PatchKind::Move { parent, after } => {
				wire.r#move = Some(MoveWire { parent, after })
			}
		}
		wire
	}
}

impl From<PatchRecord> for PatchWire {
	fn from(patch: PatchRecord) -> Self {
		Self::of(
			&patch.target,
			&patch.made_against,
			&patch.branch,
			&patch.change,
		)
	}
}

impl TryFrom<PatchWire> for PatchRecord {
	type Error = BevyError;

	fn try_from(wire: PatchWire) -> Result<Self> {
		let target = SceneAddress::parse(&wire.target, AddressRoot::Scene)?;
		let mut changes = [
			wire.set.map(PatchKind::Set),
			wire.remove.map(|_| PatchKind::Remove),
			wire.insert.map(|insert| PatchKind::Insert {
				after: insert.after,
				components: insert.components,
			}),
			wire.r#move.map(|r#move| PatchKind::Move {
				parent: r#move.parent,
				after: r#move.after,
			}),
		]
		.into_iter()
		.flatten();
		match (changes.next(), changes.next()) {
			(Some(change), None) => Self {
				target,
				made_against: wire.made_against,
				branch: wire.branch,
				change,
			}
			.xok(),
			(None, _) => bevybail!(
				"the patch at `{target}` makes none of set, remove, insert \
				 and move"
			),
			(Some(_), Some(_)) => bevybail!(
				"the patch at `{target}` makes more than one of set, remove, \
				 insert and move"
			),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn refuses_none_or_two() {
		value!({ "target": "main.bsx#0" })
			.into_serde::<PatchRecord>()
			.unwrap_err()
			.to_string()
			.xpect_contains("none of set");
		value!({ "target": "main.bsx#0", "remove": {}, "move": {} })
			.into_serde::<PatchRecord>()
			.unwrap_err()
			.to_string()
			.xpect_contains("more than one");
	}

	/// A body read at a key its target does not digest to is refused, and
	/// an author's key is its branch's.
	#[crate::test]
	fn keys_by_target_and_branch() {
		let patch =
			PatchRecord::parse("main.bsx#0/p.0", PatchKind::Remove).unwrap();
		let authored = patch.clone().with_branch(BranchName::MAIN);
		patch.rkey().xpect_eq(Rkey::digest("main.bsx#0/p.0"));
		authored
			.rkey()
			.xpect_eq(Rkey::digest("main:main.bsx#0/p.0"));
		PatchRecord::read(&patch.rkey(), Value::from_serde(&authored).unwrap())
			.unwrap_err()
			.to_string()
			.xpect_contains("the key of another target");
	}

	/// A row holding a target and a set alone reads as a patch, its scene
	/// unnamed.
	#[crate::test]
	fn reads_a_set_alone() {
		let target = "routes/index.md#0/Instance.0>0/org.beet.core#value";
		PatchRecord::read(
			&Rkey::digest(target),
			value!({
				"$type": "org.beet.patch",
				"target": target,
				"set": { "count": 3 }
			}),
		)
		.unwrap()
		.made_against()
		.xpect_none();
	}
}
