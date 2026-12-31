//! [`PatchRecord`]: `org.beet.patch`, one stored edit to a compiled scene.
use crate::prelude::*;

/// `org.beet.patch`: at this [`target`](Self::target), make this
/// [`op`](Self::op). One collection held once per layer, an author's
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
/// 	PatchOp::Set(value!({ "hue": 300 })),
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
	/// The scoped address the op is made at: a document, `#`, then a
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
	/// When it was written, which decides a field two devices both changed
	/// when a sync merges them ([`merge`](Self::merge)). Absent from a patch
	/// written before any sync, which loses to any written one.
	written: Option<Timestamp>,
	/// What the patch does at its target.
	op: PatchOp,
}

/// What a patch does at its target, its op, in the order resolve applies them
/// within one layer: inserts, moves, then sets and component removes, then
/// entity removes.
#[derive(Debug, Clone, PartialEq)]
pub enum PatchOp {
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
	/// A patch making `op` at `target`, in a layer holding no branches,
	/// made against no scene record.
	pub fn new(target: SceneAddress, op: PatchOp) -> Self {
		Self {
			target,
			made_against: None,
			branch: None,
			written: None,
			op,
		}
	}

	/// This patch written at `written`.
	pub fn with_written(mut self, written: Timestamp) -> Self {
		self.written = Some(written);
		self
	}

	/// `ours` and `theirs`, two devices' versions of one patch, merged three
	/// ways against `base`, the version both last synced, `None` where
	/// neither had synced it: each field of a set from the side that changed
	/// it, the later write's ([`written`](Self::written)) only where both
	/// changed one field, so two devices changing different things never
	/// collide below the record. Two different ops at one target, a set on
	/// one device and a move on the other, take the later whole, as does
	/// anything that is no set. A list is a field's value, replaced whole,
	/// and text is never merged by character: ordered collaborative editing
	/// is an Automerge document's. An equal timestamp is settled by a stable
	/// order of the two records, so the merge is the same whichever device
	/// runs it.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let at = |secs| Timestamp::from_secs(secs);
	/// let set = |value, secs| {
	/// 	PatchRecord::parse("main.bsx#0/org.beet.ui#theme", PatchOp::Set(value))
	/// 		.unwrap()
	/// 		.with_written(at(secs))
	/// };
	/// let base = set(value!({ "hue": 1, "contrast": 1 }), 0);
	/// let ours = set(value!({ "hue": 2, "contrast": 1 }), 1);
	/// let theirs = set(value!({ "hue": 1, "contrast": 2 }), 2);
	/// PatchRecord::merge(Some(&base), &ours, &theirs)
	/// 	.op()
	/// 	.clone()
	/// 	.xpect_eq(PatchOp::Set(value!({ "hue": 2, "contrast": 2 })));
	/// ```
	pub fn merge(base: Option<&Self>, ours: &Self, theirs: &Self) -> Self {
		if ours == theirs || base == Some(theirs) {
			return ours.clone();
		}
		if base == Some(ours) {
			return theirs.clone();
		}
		// the later write leads; on an equal timestamp a stable order of the
		// two records decides, so two devices merging the pair in opposite
		// roles reach the same patch
		let later = match ours.written.cmp(&theirs.written).then_with(|| {
			Value::from_serde(ours)
				.ok()
				.cmp(&Value::from_serde(theirs).ok())
		}) {
			core::cmp::Ordering::Less => theirs,
			_ => ours,
		};
		let (
			PatchOp::Set(Value::Map(our_fields)),
			PatchOp::Set(Value::Map(their_fields)),
		) = (&ours.op, &theirs.op)
		else {
			return later.clone();
		};
		let base_fields = match base.map(|base| &base.op) {
			Some(PatchOp::Set(Value::Map(fields))) => Some(fields),
			_ => None,
		};
		let fields = Map::merge_three_way(
			base_fields,
			our_fields,
			their_fields,
			core::ptr::eq(later, ours),
		);
		Self {
			op: PatchOp::Set(Value::Map(fields)),
			written: ours.written.max(theirs.written),
			..later.clone()
		}
	}

	/// A patch making `op` at the scoped address `target`.
	///
	/// ## Errors
	/// Errors when `target` is no scoped address.
	pub fn parse(target: &str, op: PatchOp) -> Result<Self> {
		Self::new(SceneAddress::parse(target, AddressRoot::Scene)?, op).xok()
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

	/// The first [positional step](EntityKey::positional_step) this patch
	/// reaches by, its target's, else the sibling an insert or a move follows
	/// or the parent a move names: where one is, a source edit can renumber
	/// it onto a neighbor.
	pub fn positional_step(&self) -> Option<&str> {
		let named = match &self.op {
			PatchOp::Insert { after, .. } => [after.as_ref(), None],
			PatchOp::Move { parent, after } => {
				[parent.as_ref(), after.as_ref()]
			}
			PatchOp::Set(_) | PatchOp::Remove => [None, None],
		};
		self.target.positional_step().or_else(|| {
			named
				.into_iter()
				.flatten()
				.find_map(EntityKey::positional_step)
		})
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
	/// Errors when `value` is no patch, making none or two ops, and when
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

	/// The op written as the record writes it, ie `{ "set": { "hue": 300
	/// } }`, for a person reading it.
	pub fn op_value(&self) -> Value {
		let mut value = Value::from_serde(&PatchWire::of(
			&self.target,
			&None,
			&None,
			None,
			&self.op,
		))
		.unwrap_or_default();
		if let Value::Map(map) = &mut value {
			map.remove("target");
		}
		value
	}

	/// The lexicon form of the record: its target and branch as strings,
	/// the scene it was made against by strong ref, and each of the four
	/// ops optional.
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
			"One edit to a compiled scene, keyed by the digest of its target, \
			 making exactly one of set, remove, insert and move.",
			vec![
				field(
					"target",
					ValueSchema::String(default()),
					"The scoped address the op is made at.",
				),
				field(
					"madeAgainst",
					ValueSchema::reference(StrongRef::DEF),
					"The scene record the patch was made against.",
				)
				.optional(),
				key("branch", "The branch an author's patch belongs to."),
				field(
					"written",
					ValueSchema::string_format(StringFormat::Datetime),
					"When it was written, deciding a field two devices both \
					 changed.",
				)
				.optional(),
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
								ValueSchema::Map(default()),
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
	#[serde(
		default,
		skip_serializing_if = "Option::is_none",
		with = "timestamp_iso8601::option"
	)]
	written: Option<Timestamp>,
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
		written: Option<Timestamp>,
		op: &PatchOp,
	) -> Self {
		let mut wire = Self {
			target: target.to_string().into(),
			made_against: made_against.clone(),
			branch: branch.clone(),
			written,
			set: None,
			remove: None,
			insert: None,
			r#move: None,
		};
		match op.clone() {
			PatchOp::Set(value) => wire.set = Some(value),
			PatchOp::Remove => wire.remove = Some(RemoveWire {}),
			PatchOp::Insert { after, components } => {
				wire.insert = Some(InsertWire { after, components })
			}
			PatchOp::Move { parent, after } => {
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
			patch.written,
			&patch.op,
		)
	}
}

impl TryFrom<PatchWire> for PatchRecord {
	type Error = BevyError;

	fn try_from(wire: PatchWire) -> Result<Self> {
		let target = SceneAddress::parse(&wire.target, AddressRoot::Scene)?;
		let mut ops = [
			wire.set.map(PatchOp::Set),
			wire.remove.map(|_| PatchOp::Remove),
			wire.insert.map(|insert| PatchOp::Insert {
				after: insert.after,
				components: insert.components,
			}),
			wire.r#move.map(|r#move| PatchOp::Move {
				parent: r#move.parent,
				after: r#move.after,
			}),
		]
		.into_iter()
		.flatten();
		match (ops.next(), ops.next()) {
			(Some(op), None) => Self {
				target,
				made_against: wire.made_against,
				branch: wire.branch,
				written: wire.written,
				op,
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
	#[cfg(feature = "property")]
	use crate::testing::Arbitrary;
	#[cfg(feature = "property")]
	use crate::testing::PropGen;
	#[cfg(feature = "property")]
	use crate::testing::check;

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

	/// A patch reaches a counted step by its target, or by the keys an
	/// insert or a move names.
	#[crate::test]
	fn reaches_a_positional_step() {
		let key = |text: &str| Some(EntityKey::parse(text).unwrap());
		let step = |target: &str, op: PatchOp| {
			PatchRecord::parse(target, op)
				.unwrap()
				.positional_step()
				.map(SmolStr::new)
		};
		step("main.bsx#router/Route.1", PatchOp::Remove)
			.xpect_eq(Some("Route.1".into()));
		step("main.bsx#router", PatchOp::Remove).xpect_none();
		step("main.bsx#router/+3lf2a7kq3xc2a", PatchOp::Insert {
			after: key("router/Route.0"),
			components: default(),
		})
		.xpect_eq(Some("Route.0".into()));
		step("main.bsx#router/+3lf2a7kq3xc2a", PatchOp::Insert {
			after: key("router/docs"),
			components: default(),
		})
		.xpect_none();
		step("main.bsx#docs", PatchOp::Move {
			parent: key("0/nav.0"),
			after: None,
		})
		.xpect_eq(Some("nav.0".into()));
	}

	/// A body read at a key its target does not digest to is refused, and
	/// an author's key is its branch's.
	#[crate::test]
	fn keys_by_target_and_branch() {
		let patch =
			PatchRecord::parse("main.bsx#0/p.0", PatchOp::Remove).unwrap();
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

	/// A patch from a small alphabet, so an equal `written` (the tie the merge
	/// settles), a field both sides changed differently, and differing branches
	/// all come up often.
	#[cfg(feature = "property")]
	fn patch(source: &mut PropGen) -> PatchRecord {
		let target = [
			"main.bsx#0/org.beet.ui#theme",
			"main.bsx#1/org.beet.ui#theme",
		][source.below(2) as usize];
		let op = match source.below(4) {
			0 => PatchOp::Remove,
			_ => {
				let mut fields = Map::default();
				for key in ["a", "b", "c"] {
					if source.bool() {
						fields.insert(key, source.below(3) as i64);
					}
				}
				PatchOp::Set(Value::Map(fields))
			}
		};
		let mut patch = PatchRecord::parse(target, op).unwrap();
		if source.bool() {
			patch = patch
				.with_written(Timestamp::from_secs(source.below(2) as i64));
		}
		match source.below(3) {
			0 => patch,
			1 => patch.with_branch(BranchName::MAIN),
			_ => patch.with_branch(BranchName::parse("work").unwrap()),
		}
	}

	/// Two devices' patches and the base they both last synced.
	#[cfg(feature = "property")]
	#[derive(Debug, Clone)]
	struct Merge {
		base: Option<PatchRecord>,
		ours: PatchRecord,
		theirs: PatchRecord,
	}

	#[cfg(feature = "property")]
	impl Arbitrary for Merge {
		fn arbitrary(source: &mut PropGen) -> Self {
			let ours = patch(source);
			let theirs = patch(source);
			// the base is often one of the two, to reach the short-circuits
			let base = match source.below(4) {
				0 => None,
				1 => Some(ours.clone()),
				2 => Some(theirs.clone()),
				_ => Some(patch(source)),
			};
			Self { base, ours, theirs }
		}
	}

	/// Two people's changes merged in either order end the same: a stable order
	/// settles an equal `written`, so a merge of one pair is one patch whichever
	/// device runs it, and a space does not diverge.
	#[cfg(feature = "property")]
	#[crate::test]
	fn merged_in_either_order_ends_the_same() -> Result<(), String> {
		check(|Merge { base, ours, theirs }| {
			let forward = PatchRecord::merge(base.as_ref(), ours, theirs);
			let backward = PatchRecord::merge(base.as_ref(), theirs, ours);
			forward.xpect_eq(backward);
		})
	}
}
