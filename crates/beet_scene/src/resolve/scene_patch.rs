//! [`ScenePatch`]: one patch to a scene, what resolve lays over a body.
use beet_core::prelude::*;

/// One patch rooted at a scene, making one change at its
/// [`target`](Self::target): set fields of a component, remove a component
/// or an entity, insert an entity or move one (design item 151). Never a
/// patch of the whole scene: a scene has as many as it has patched targets,
/// one per target per layer. A patch record's content, held in memory and
/// read from no record, so [`ResolvedScene::resolve`] is a pure transform
/// over a body.
///
/// The target is scoped (`document#address`) and below its document reaches
/// one body: a place of one step at most, since a patch entering the
/// document an `Instance` shows resolves with that document. Its field path
/// names struct fields and map keys alone, since a list is set whole.
///
/// Its [`cid`](Self::cid) is its wire form's, `{ target, set }` or one of
/// `remove`, `insert` and `move` in place of `set`, the record's own shape
/// less what only a record carries, so a resolve is keyed by what its
/// patches say.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_scene::prelude::*;
/// let patch = ScenePatch::parse(
/// 	"main.bsx#router/org.beet.ui#theme",
/// 	PatchKind::Set(value!({ "hue": 300 })),
/// )
/// .unwrap();
/// patch.target().entity().unwrap().as_str().xpect_eq("router");
/// ScenePatch::parse("main.bsx#router", PatchKind::Set(value!({})))
/// 	.unwrap_err()
/// 	.to_string()
/// 	.xpect_contains("sets no component");
/// ```
#[derive(Debug, Clone, PartialEq, Get, Serialize, Deserialize)]
#[serde(try_from = "PatchWire", into = "PatchWire")]
pub struct ScenePatch {
	/// What the patch is made at, scoped to its scene.
	target: SceneAddress,
	/// What it does there.
	kind: PatchKind,
	/// The content id of its wire form.
	cid: Cid,
}

/// What a [`ScenePatch`] does at its target, in the order resolve applies
/// them within one layer: inserts, moves, then sets and component removes,
/// then entity removes.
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

impl ScenePatch {
	/// The separator before an inserted entity's minted part, after its
	/// parent's key.
	const INSERTED: &'static str = "/+";

	/// A patch of `kind` at the scoped address `target`, ie
	/// `main.bsx#router/org.beet.ui#theme`.
	///
	/// ## Errors
	/// Errors as [`SceneAddress::parse`] and [`new`](Self::new) do.
	pub fn parse(target: &str, kind: PatchKind) -> Result<Self> {
		Self::new(SceneAddress::parse(target, AddressRoot::Scene)?, kind)
	}

	/// A patch of `kind` at `target`.
	///
	/// ## Errors
	/// Errors naming the target when it is unscoped, enters an instance's
	/// document, names a field by index, or does not suit `kind`: a set
	/// names a component, a remove no field, an insert or move a place
	/// alone, an insert's place a parent's key, `/+` and a [`Tid`].
	pub fn new(target: SceneAddress, kind: PatchKind) -> Result<Self> {
		Self::check(&target, &kind)
			.map_err(|reason| bevyhow!("the patch at `{target}` {reason}"))?;
		let cid = Value::from_serde(&PatchWire::of(&target, &kind))?
			.dag_cbor_cid()?;
		Self { target, kind, cid }.xok()
	}

	/// Why `kind` cannot be made at `target`, if it cannot.
	fn check(target: &SceneAddress, kind: &PatchKind) -> Result<(), String> {
		if target.scene().is_none() {
			return Err(
				"names no scene, ie `main.bsx#0/org.beet.ui#theme`".into()
			);
		}
		if let [first, _, ..] = target.place().as_slice() {
			return Err(format!(
				"enters the document the instance at `{first}` shows, which \
				 resolves with that document"
			));
		}
		if target
			.field()
			.iter()
			.any(|segment| matches!(segment, FieldSegment::ArrayIndex(_)))
		{
			return Err("sets into a list, which is set whole".into());
		}
		if let Some(AddressComponent::Named(name)) = target.component() {
			return Err(format!(
				"names `{name}` as markup does, where a patch names a def id"
			));
		}
		let place_alone =
			target.component().is_none() && target.field().is_empty();
		match kind {
			PatchKind::Set(_) if target.component().is_none() => {
				Err("sets no component, ie `main.bsx#0/org.beet.ui#theme`"
					.into())
			}
			PatchKind::Remove if !target.field().is_empty() => {
				Err("removes a field, where a remove takes a component or an \
				 entity and a field is set"
					.into())
			}
			PatchKind::Insert { .. } | PatchKind::Move { .. }
				if !place_alone || target.entity().is_none() =>
			{
				Err("inserts or moves no place alone".into())
			}
			PatchKind::Insert { .. } => {
				match target.entity().and_then(Self::inserted_parent) {
					Some(_) => Ok(()),
					None => Err(format!(
						"inserts at a key no device mints, its parent's key, \
						 `{}` and a tid, ie `0/ul.0/+3lf2a7kq3xc2a`",
						Self::INSERTED
					)),
				}
			}
			_ => Ok(()),
		}
	}

	/// The parent of the entity an insert keys `key`, `None` when `key` is
	/// no parent's key, `/+` and a [`Tid`].
	pub(super) fn inserted_parent(key: &EntityKey) -> Option<EntityKey> {
		let (parent, tid) = key.as_str().rsplit_once(Self::INSERTED)?;
		Tid::parse(tid).ok()?;
		EntityKey::parse(parent).ok()
	}

	/// How many inserted steps deep `key` is, so an insert under another
	/// applies after it.
	pub(super) fn inserted_depth(key: &EntityKey) -> usize {
		key.as_str().matches(Self::INSERTED).count()
	}

	/// The component the target names, `None` for an entity.
	pub fn def(&self) -> Option<&DefId> { self.target.def() }
}

/// The wire form, the patch record's shape less what only a record carries:
/// exactly one of `set`, `remove`, `insert` and `move` beside the target.
#[derive(Serialize, Deserialize)]
struct PatchWire {
	target: SmolStr,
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
	fn of(target: &SceneAddress, kind: &PatchKind) -> Self {
		let mut wire = Self {
			target: target.to_string().into(),
			set: None,
			remove: None,
			insert: None,
			r#move: None,
		};
		match kind.clone() {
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

impl From<ScenePatch> for PatchWire {
	fn from(patch: ScenePatch) -> Self { Self::of(&patch.target, &patch.kind) }
}

impl TryFrom<PatchWire> for ScenePatch {
	type Error = BevyError;

	fn try_from(wire: PatchWire) -> Result<Self> {
		let target = SceneAddress::parse(&wire.target, AddressRoot::Scene)?;
		let mut kinds = [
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
		match (kinds.next(), kinds.next()) {
			(Some(kind), None) => Self::new(target, kind),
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
	use beet_core::prelude::*;

	fn err(target: &str, kind: PatchKind) -> String {
		ScenePatch::parse(target, kind).unwrap_err().to_string()
	}

	#[beet_core::test]
	fn refuses_what_its_kind_cannot_make() {
		let theme = "main.bsx#router/org.beet.ui#theme";
		err(
			"main.bsx#0/Instance.0>0/org.beet.core#value",
			PatchKind::Set(value!({})),
		)
		.xpect_contains("instance at `0/Instance.0`");
		err("main.bsx#0/org.beet.ui#theme.rows.[0]", PatchKind::Remove)
			.xpect_contains("set whole");
		err("main.bsx#0/org.beet.ui#theme.hue", PatchKind::Remove)
			.xpect_contains("removes a field");
		err(theme, PatchKind::Move {
			parent: None,
			after: None,
		})
		.xpect_contains("no place alone");
		err("main.bsx#0/ul.0/li.3", PatchKind::Insert {
			after: None,
			components: default(),
		})
		.xpect_contains("no device mints");
		ScenePatch::parse(
			"main.bsx#0/ul.0/+3lf2a7kq3xc2a",
			PatchKind::Insert {
				after: None,
				components: default(),
			},
		)
		.unwrap();
	}

	#[beet_core::test]
	fn wire_round_trips_and_refuses_none_or_two() {
		let patch = ScenePatch::parse("main.bsx#0/ul.0", PatchKind::Move {
			parent: Some(EntityKey::ROOT),
			after: Some(EntityKey::parse("0/p.0").unwrap()),
		})
		.unwrap();
		let value = Value::from_serde(&patch).unwrap();
		value.clone().xpect_eq(value!({
			"target": "main.bsx#0/ul.0",
			"move": { "parent": "0", "after": "0/p.0" }
		}));
		value.into_serde::<ScenePatch>().unwrap().xpect_eq(patch);
		value!({ "target": "main.bsx#0" })
			.into_serde::<ScenePatch>()
			.unwrap_err()
			.to_string()
			.xpect_contains("none of set");
		value!({ "target": "main.bsx#0", "remove": {}, "move": {} })
			.into_serde::<ScenePatch>()
			.unwrap_err()
			.to_string()
			.xpect_contains("more than one");
	}

	#[beet_core::test]
	fn cid_follows_what_it_says() {
		let set = |hue: u32| {
			ScenePatch::parse(
				"main.bsx#org.beet.ui#theme",
				PatchKind::Set(value!({ "hue": hue })),
			)
			.unwrap()
			.cid()
			.clone()
		};
		set(300).xpect_eq(set(300));
		set(300).xpect_not_eq(set(200));
	}
}
