//! [`SceneTree`]: the scene document's hierarchy, one selectable row per
//! entity.
use super::SceneQuery;
use super::SceneSelection;
use super::style::*;
use crate::prelude::*;
use crate::widgets::schema_ui::field_layout::empty_note;
use crate::widgets::schema_ui::value_rebuild::RebuildKey;
use crate::widgets::schema_ui::value_rebuild::ValueRebuild;
use beet_core::prelude::*;

/// The hierarchy of the scene document this widget binds into: one focusable
/// row per entity in document order, nested under its parent (a `ChildOf`) or
/// its element (an `AttributeOf`) with tree guides, labelled by name else by
/// key and kind ([`SceneEntities::label`]). Activating a row selects its
/// entity ([`SceneSelection`]), which the [`EntityInspector`] beside it
/// follows.
///
/// The rows ride a [`ValueRebuild`] over the whole document keyed by each
/// entity's key, place and label, so an entity added, moved, renamed or
/// removed rebuilds its own row alone and every other row keeps its entity
/// and focus. The editor ui never appears: it is [`Derived`], so it
/// is not in the document the tree reads.
///
/// [`EntityInspector`]: super::EntityInspector
#[template]
pub fn SceneTree() -> impl Bundle {
	let rebuild = ValueRebuild::new(
		|scene| match rows(scene) {
			rows if rows.is_empty() => vec![RebuildKey::Empty],
			rows => rows.into_iter().map(|row| row.rebuild_key()).collect(),
		},
		|_resolver, scene, key| match key {
			RebuildKey::Name(_) => rows(scene)
				.into_iter()
				.find(|row| row.rebuild_key() == *key)
				.map(|row| row.build())
				.unwrap_or_else(|| Snippet::from_bundle(())),
			_ if SceneEntities::of(scene).is_ok() => {
				empty_note("No entities in this scene")
			}
			_ => empty_note("No scene document to edit"),
		},
	);
	rsx! {
		<div {(FieldRef::default(), rebuild, Classes::new([SCENE_TREE]))}/>
	}
}

/// Marks a [`SceneTree`] row, carrying the file key of the entity it stands
/// for.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(on_add = hook_ext::observe(select_row_on_activate))]
pub struct SceneTreeRow {
	/// The entity's file key.
	pub key: EntityKey,
}

/// One row of the tree as the document describes it.
struct TreeRow {
	key: EntityKey,
	/// The guide glyphs that draw the row's place in the tree.
	guides: String,
	label: String,
}

impl TreeRow {
	/// The identity a row keeps across edits: its entity, its place and its
	/// label, so a change to any of them rebuilds the row and nothing else does.
	fn rebuild_key(&self) -> RebuildKey {
		RebuildKey::Name(
			format!("{}|{}|{}", self.key, self.guides, self.label).into(),
		)
	}

	fn build(self) -> Snippet {
		let Self { key, guides, label } = self;
		rsx! {
			<div
				{(SceneTreeRow { key }, Focusable, Classes::new([SCENE_TREE_ROW]))}
				tabindex="0"
			>
				<span {Classes::new([SCENE_TREE_GUIDES])}>{guides}</span>
				{label}
			</div>
		}
		.any_snippet()
	}
}

/// The tree's rows in display order: every entity of `scene`, depth first
/// under the entity that owns it, each with the guides that draw its place.
fn rows(scene: &Value) -> Vec<TreeRow> {
	let Ok(entities) = SceneEntities::of(scene) else {
		return Vec::new();
	};
	let keys = entities.keys().unwrap_or_default();
	// what owns each entity: its parent, else the element an attribute
	// belongs to, else nothing (a root), an owner outside the scene counting
	// as nothing rather than as a hole in the tree
	let owner = |key: &EntityKey| {
		entities
			.target(key, &DefId::of::<ChildOf>())
			.or_else(|| entities.target(key, &DefId::of::<AttributeOf>()))
			.filter(|owner| entities.contains(owner))
	};
	let mut children = HashMap::<Option<EntityKey>, Vec<EntityKey>>::default();
	for key in &keys {
		children.entry(owner(key)).or_default().push(key.clone());
	}
	let mut rows = Vec::with_capacity(keys.len());
	// a root draws no guides; below it each frame carries whether every
	// ancestor level under the root, and the row itself, has a later sibling,
	// which is what its guide column draws
	let mut stack = children
		.remove(&None)
		.unwrap_or_default()
		.into_iter()
		.rev()
		.map(|key| (key, None::<(Vec<bool>, bool)>))
		.collect::<Vec<_>>();
	while let Some((key, place)) = stack.pop() {
		let guides = place
			.as_ref()
			.map(|(ancestors, has_next)| {
				ancestors
					.iter()
					.map(|open| match open {
						true => "│\u{a0}",
						false => "\u{a0}\u{a0}",
					})
					.chain([match has_next {
						true => "├\u{a0}",
						false => "└\u{a0}",
					}])
					.collect::<String>()
			})
			.unwrap_or_default();
		rows.push(TreeRow {
			label: entities.label(&key),
			key: key.clone(),
			guides,
		});
		let lineage = place
			.map(|(mut ancestors, has_next)| {
				ancestors.push(has_next);
				ancestors
			})
			.unwrap_or_default();
		let kids = children.remove(&Some(key)).unwrap_or_default();
		let last = kids.len().saturating_sub(1);
		for (index, kid) in kids.into_iter().enumerate().rev() {
			stack.push((kid, Some((lineage.clone(), index != last))));
		}
	}
	rows
}

/// Observer: activating a row (a click, or Enter while focused) selects its
/// entity on the scene the editor is bound to.
fn select_row_on_activate(
	ev: On<PointerUp>,
	rows: Query<&SceneTreeRow>,
	scene: SceneQuery,
	mut selections: Query<&mut SceneSelection>,
) -> Result {
	// the event bubbles; act only at the row itself
	let target = ev.event_target();
	let Ok(row) = rows.get(target) else {
		return OK;
	};
	let Some(host) = scene.host(target) else {
		return OK;
	};
	selections
		.get_mut(host)?
		.set_if_neq(SceneSelection(Some(row.key.clone())));
	OK
}

/// System: mark each row `aria-selected` exactly when its entity is the
/// scene's selection, the attribute both targets style by.
///
/// Runs when a selection changes or a row arrives, so a rebuilt row (its
/// entity renamed, say) wears the state its predecessor did.
pub(super) fn sync_tree_selection(
	rows: Query<(Entity, &SceneTreeRow)>,
	added: Query<(), Added<SceneTreeRow>>,
	scene: SceneQuery,
	selections: Query<Ref<SceneSelection>>,
	mut elements: ElementQueryMut,
) {
	for (entity, row) in rows.iter() {
		let Some(selection) = scene
			.host(entity)
			.and_then(|host| selections.get(host).ok())
		else {
			continue;
		};
		if !added.contains(entity) && !selection.is_changed() {
			continue;
		}
		let selected = selection.0.as_ref() == Some(&row.key);
		if let Ok(mut row) = elements.get_mut(entity) {
			row.set_attribute(
				"aria-selected",
				if selected { "true" } else { "false" },
			);
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::widgets::scene_editor::test_ext;

	/// Every entity of the open scene has a row, nested under what owns it,
	/// guides drawing the tree and labels naming what each is.
	#[beet_core::test]
	async fn rows_follow_the_hierarchy() {
		let (mut world, _) = test_ext::editor().await;
		test_ext::render_charcell(&mut world)
			.xpect_contains("#0 main")
			.xpect_contains("├ #0/h1.0 h1")
			.xpect_contains("│ └ #0/h1.0/#text.0 \"Garden\"")
			.xpect_contains("└ #0/p.0 p")
			.xpect_contains("└ #0/p.0/@class @class");
	}

	/// Activating a row selects its entity on the scene's host, and the row
	/// alone wears the selected state.
	#[beet_core::test]
	async fn activating_a_row_selects_its_entity() {
		let (mut world, host) = test_ext::editor().await;
		let (heading, paragraph) = (
			test_ext::key(&world, host, " h1"),
			test_ext::key(&world, host, " p"),
		);
		let row = test_ext::row(&mut world, &paragraph);
		test_ext::click_world(&mut world, row);
		world
			.get::<SceneSelection>(host)
			.unwrap()
			.xpect_eq(SceneSelection(Some(paragraph)));
		let html = test_ext::render_html(&mut world);
		html.matches("aria-selected=\"true\"").count().xpect_eq(1);
		let row = test_ext::row(&mut world, &heading);
		test_ext::click_world(&mut world, row);
		world
			.get::<SceneSelection>(host)
			.unwrap()
			.xpect_eq(SceneSelection(Some(heading)));
	}

	/// A row picked asks for the frame that shows it, so a runner at rest does
	/// not hold the inspector back until the next key.
	#[beet_core::test]
	async fn a_picked_row_asks_for_a_frame() {
		let (mut world, host) = test_ext::editor().await;
		test_ext::settle(&mut world).await;
		let asked = |world: &mut World| {
			world.resource_mut::<Messages<RequestFrame>>().clear();
			world.run_schedule(PostUpdate);
			!world.resource::<Messages<RequestFrame>>().is_empty()
		};
		asked(&mut world).xpect_false();
		let paragraph = test_ext::key(&world, host, " p");
		let row = test_ext::row(&mut world, &paragraph);
		world.entity_mut(row).trigger(PointerUp::new(row));
		asked(&mut world).xpect_true();
	}

	/// A child of the last sibling indents under it: its guides open with
	/// no-break spaces where an ancestor's rail is closed, and the terminal
	/// keeps them rather than collapsing them away.
	#[beet_core::test]
	async fn a_child_of_the_last_sibling_indents() {
		let (mut world, host) = test_ext::editor().await;
		let paragraph = test_ext::key(&world, host, " p");
		test_ext::edit(&mut world, host, |scene| {
			SceneEntities::of_mut(scene).unwrap().insert_entity(
				EntityKey::parse("0/p.0/em.0").unwrap(),
				Map::new([(
					DefId::of::<ChildOf>().as_str(),
					paragraph.reference(),
				)]),
			);
		});
		let frame = test_ext::render_charcell(&mut world);
		// the column each row's corner glyph paints at, the nearest before its
		// label, since a box beside the tree draws corners too
		let corner = |label: &str| {
			frame
				.lines()
				.find_map(|line| line.find(label).map(|label| &line[..label]))
				.and_then(|before| {
					before
						.chars()
						.rev()
						.position(|ch| ch == '└')
						.map(|from_end| before.chars().count() - 1 - from_end)
				})
				.unwrap_or_else(|| panic!("no row {label:?} in:\n{frame}"))
		};
		corner("#0/p.0/em.0").xpect_eq(corner("#0/p.0 p") + 2);
	}

	/// A selected entity removed from outside the editor clears the selection,
	/// so the inspector shows nothing rather than a form over a missing entity.
	#[beet_core::test]
	async fn a_removed_selection_clears() {
		let (mut world, host) = test_ext::editor().await;
		let class = test_ext::key(&world, host, "@class");
		test_ext::select(&mut world, &class);
		test_ext::edit(&mut world, host, move |scene| {
			SceneEntities::of_mut(scene).unwrap().remove_entity(class);
		});
		world
			.get::<SceneSelection>(host)
			.unwrap()
			.xpect_eq(SceneSelection(None));
		test_ext::render_html(&mut world)
			.xpect_contains("Select an entity in the tree");
	}

	/// An edit elsewhere rebuilds only the row it changed: renaming the
	/// heading keeps every other row's entity, and the renamed row's state.
	#[beet_core::test]
	async fn an_edit_rebuilds_only_its_row() {
		let (mut world, host) = test_ext::editor().await;
		let (heading, paragraph) = (
			test_ext::key(&world, host, " h1"),
			test_ext::key(&world, host, " p"),
		);
		test_ext::select(&mut world, &heading);
		let (heading_row, paragraph_row) = (
			test_ext::row(&mut world, &heading),
			test_ext::row(&mut world, &paragraph),
		);
		let renamed = heading.clone();
		test_ext::edit(&mut world, host, move |scene| {
			SceneEntities::of_mut(scene)
				.unwrap()
				.insert_component(renamed, &DefId::of::<Name>(), "Heading")
				.unwrap();
		});
		test_ext::row(&mut world, &paragraph).xpect_eq(paragraph_row);
		test_ext::row(&mut world, &heading).xpect_not_eq(heading_row);
		test_ext::render_charcell(&mut world).xpect_contains("├ Heading");
		// the rebuilt row is still the selected one
		test_ext::render_html(&mut world)
			.matches("aria-selected=\"true\"")
			.count()
			.xpect_eq(1);
	}
}
