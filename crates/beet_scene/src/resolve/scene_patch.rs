//! [`ScenePatch`]: one patch to a scene, what resolve lays over a body.
use beet_core::prelude::*;

/// One patch rooted at a scene, making one op at its
/// [`target`](Self::target): set fields of a component, remove a component
/// or an entity, insert an entity or move one (design item 151). Never a
/// patch of the whole scene: a scene has as many as it has patched targets,
/// one per target per layer. A patch record's content, held in memory and
/// read from a [`PatchRecord`] (`try_from`), so [`ResolvedScene::resolve`]
/// is a pure transform over a body.
///
/// The target is scoped (`document#address`) and below its document reaches
/// one body: a place of one step at most, since a patch entering the
/// document an `Instance` shows resolves with that document. Its field path
/// names struct fields and map keys alone, since a list is set whole.
///
/// Its [`cid`](Self::cid) is its wire form's, `{ target, set }` or one of
/// `remove`, `insert` and `move` in place of `set`: a [`PatchRecord`] less
/// what only a record carries (the scene it was made against, its branch),
/// so a resolve is keyed by what its patches say and a patch written again
/// against a later scene, saying the same, resolves from the cache.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_scene::prelude::*;
/// let patch = ScenePatch::parse(
/// 	"main.bsx#router/org.beet.ui#theme",
/// 	PatchOp::Set(value!({ "hue": 300 })),
/// )
/// .unwrap();
/// patch.target().entity().unwrap().as_str().xpect_eq("router");
/// ScenePatch::parse("main.bsx#router", PatchOp::Set(value!({})))
/// 	.unwrap_err()
/// 	.to_string()
/// 	.xpect_contains("sets no component");
/// ```
#[derive(Debug, Clone, PartialEq, Get, Serialize, Deserialize)]
#[serde(try_from = "PatchRecord", into = "PatchRecord")]
pub struct ScenePatch {
	/// What the patch is made at, scoped to its scene.
	target: SceneAddress,
	/// What it does there.
	op: PatchOp,
	/// The content id of its wire form.
	cid: Cid,
}

impl ScenePatch {
	/// The separator before an inserted entity's minted part, after its
	/// parent's key.
	const INSERTED: &'static str = "/+";

	/// A patch making `op` at the scoped address `target`, ie
	/// `main.bsx#router/org.beet.ui#theme`.
	///
	/// ## Errors
	/// Errors as [`SceneAddress::parse`] and [`new`](Self::new) do.
	pub fn parse(target: &str, op: PatchOp) -> Result<Self> {
		Self::new(SceneAddress::parse(target, AddressRoot::Scene)?, op)
	}

	/// A patch making `op` at `target`.
	///
	/// ## Errors
	/// Errors naming the target when it is unscoped, enters an instance's
	/// document, names a field by index, or does not suit `op`: a set
	/// names a component, a remove no field, an insert or move a place
	/// alone, an insert's place a parent's key, `/+` and a [`Tid`].
	pub fn new(target: SceneAddress, op: PatchOp) -> Result<Self> {
		Self::check(&target, &op)
			.map_err(|reason| bevyhow!("the patch at `{target}` {reason}"))?;
		let cid =
			Value::from_serde(&PatchRecord::new(target.clone(), op.clone()))?
				.dag_cbor_cid()?;
		Self { target, op, cid }.xok()
	}

	/// Why `op` cannot be made at `target`, if it cannot.
	fn check(target: &SceneAddress, op: &PatchOp) -> Result<(), String> {
		if target.scene().is_none() {
			return Err(
				"names no scene, ie `main.bsx#0/org.beet.ui#theme`".into()
			);
		}
		Self::check_op(target, op)
	}

	/// Why `op` cannot be made at `target` within its scene, if it cannot:
	/// all a patch is refused for but naming no scene, which a timeline's
	/// edits never do.
	pub(crate) fn check_op(
		target: &SceneAddress,
		op: &PatchOp,
	) -> Result<(), String> {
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
		if let Some(part) = target.view_part() {
			return Err(format!(
				"names the view part `{part}`, where a patch sets the whole \
				 field, ie `{}`",
				target.clone().without_view_part().without_scene()
			));
		}
		if let Some(AddressComponent::Named(name)) = target.component() {
			return Err(format!(
				"names `{name}` as markup does, where a patch names a def id"
			));
		}
		let place_alone =
			target.component().is_none() && target.field().is_empty();
		match op {
			PatchOp::Set(_) if target.component().is_none() => {
				Err("sets no component, ie `main.bsx#0/org.beet.ui#theme`"
					.into())
			}
			PatchOp::Remove if !target.field().is_empty() => {
				Err("removes a field, where a remove takes a component or an \
				 entity and a field is set"
					.into())
			}
			PatchOp::Insert { .. } | PatchOp::Move { .. }
				if !place_alone || target.entity().is_none() =>
			{
				Err("inserts or moves no place alone".into())
			}
			PatchOp::Insert { .. } => {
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

	/// The key an entity a person adds under `parent` takes: its parent's
	/// key, `/+` and a [`Tid`] minted on this device, which no release
	/// mints, so an insert never lands on an authored entity.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_scene::prelude::*;
	/// ScenePatch::insert_key(&EntityKey::ROOT)
	/// 	.as_str()
	/// 	.starts_with("0/+")
	/// 	.xpect_true();
	/// ```
	pub fn insert_key(parent: &EntityKey) -> EntityKey {
		EntityKey::parse(&format!("{parent}{}{}", Self::INSERTED, Tid::now()))
			.expect("a parent's key, `/+` and a tid is a key")
	}

	/// Whether `key` is one an insert mints, a parent's key, `/+` and a
	/// [`Tid`].
	pub fn is_inserted(key: &EntityKey) -> bool {
		Self::inserted_parent(key).is_some()
	}

	/// The parent of the entity an insert keys `key`, `None` when `key` is
	/// no parent's key, `/+` and a [`Tid`].
	pub(crate) fn inserted_parent(key: &EntityKey) -> Option<EntityKey> {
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

impl From<ScenePatch> for PatchRecord {
	fn from(patch: ScenePatch) -> Self {
		PatchRecord::new(patch.target, patch.op)
	}
}

impl ScenePatch {
	/// The patch `record` makes inside the document an instance shows, its
	/// first `steps` steps stripped and rescoped to `document`, the
	/// document the last of them enters: what resolve lays over that
	/// document for the one instance its place reaches, ie
	/// `routes/index.md#0/Instance.0>0/org.beet.ui#theme` entering
	/// `Card.bsx` as `Card.bsx#0/org.beet.ui#theme`.
	///
	/// ## Errors
	/// Errors when its place enters no further than `steps`, and as
	/// [`new`](Self::new) refuses what is left.
	pub fn entering(
		record: &PatchRecord,
		steps: usize,
		document: DocPath,
	) -> Result<Self> {
		let target = record.target();
		let place = target.place();
		if place.len() <= steps {
			bevybail!(
				"the patch at `{target}` enters no instance {steps} steps down"
			);
		}
		Self::new(
			target
				.clone()
				.with_place(place[steps..].iter().cloned())
				.with_scene(document),
			record.op().clone(),
		)
	}

	/// How many instances the place of `target` enters: a step past its
	/// first is one entered.
	pub fn steps_entered(target: &SceneAddress) -> usize {
		target.place().len().saturating_sub(1)
	}
}

impl TryFrom<PatchRecord> for ScenePatch {
	type Error = BevyError;

	fn try_from(record: PatchRecord) -> Result<Self> {
		Self::new(record.target().clone(), record.op().clone())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn err(target: &str, op: PatchOp) -> String {
		ScenePatch::parse(target, op).unwrap_err().to_string()
	}

	#[beet_core::test]
	fn refuses_an_op_its_target_cannot_take() {
		let theme = "main.bsx#router/org.beet.ui#theme";
		err(
			"main.bsx#0/Instance.0>0/org.beet.core#value",
			PatchOp::Set(value!({})),
		)
		.xpect_contains("instance at `0/Instance.0`");
		err("main.bsx#0/org.beet.ui#theme.rows.[0]", PatchOp::Remove)
			.xpect_contains("set whole");
		err("main.bsx#0/org.beet.ui#theme.hue", PatchOp::Remove)
			.xpect_contains("removes a field");
		err(
			"main.bsx#logo/org.beet.vnd.bevytransform#transform.rotation:z",
			PatchOp::Set(value!(30.)),
		)
		.xpect_contains("view part `z`")
		.xpect_contains("`logo/org.beet.vnd.bevytransform#transform.rotation`");
		err(theme, PatchOp::Move {
			parent: None,
			after: None,
		})
		.xpect_contains("no place alone");
		err("main.bsx#0/ul.0/li.3", PatchOp::Insert {
			after: None,
			components: default(),
		})
		.xpect_contains("no device mints");
		ScenePatch::parse("main.bsx#0/ul.0/+3lf2a7kq3xc2a", PatchOp::Insert {
			after: None,
			components: default(),
		})
		.unwrap();
	}

	#[beet_core::test]
	fn wire_round_trips_and_refuses_none_or_two() {
		let patch = ScenePatch::parse("main.bsx#0/ul.0", PatchOp::Move {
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
				PatchOp::Set(value!({ "hue": hue })),
			)
			.unwrap()
			.cid()
			.clone()
		};
		set(300).xpect_eq(set(300));
		set(300).xpect_not_eq(set(200));
	}
}
