//! The incremental pass: what changed in the world since the last frame,
//! patched into the nodes it is bound to.
use super::*;
use crate::prelude::*;
#[cfg(feature = "style")]
use crate::style::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemState;
use wasm_bindgen::JsCast;

/// Runs the DOM sink's incremental pass each frame in [`DomRenderSet`], after
/// the document sync chain, so a painted tree follows its world the frame it
/// changes. Whatever derives elements orders itself before the set.
#[derive(Default)]
pub struct DomRenderPlugin;

impl Plugin for DomRenderPlugin {
	fn build(&self, app: &mut App) {
		app.add_systems(PostUpdate, sync_dom.in_set(DomRenderSet))
			// read before the frame decides, written once it has painted
			.add_systems(PreUpdate, super::dom_scroll::read_dom_scroll)
			.add_systems(
				PostUpdate,
				(
					super::dom_scroll::write_dom_scroll,
					super::dom_scroll::scroll_to_dom_element,
				)
					.chain()
					.after(DomRenderSet),
			);
		// before any of its user's tables land, which copy what it claims
		#[cfg(feature = "json")]
		match PageTable::document_claims() {
			Ok(claims) => {
				app.insert_resource(claims);
			}
			Err(err) => error!("the page's table could not be read: {err}"),
		}
		#[cfg(feature = "style")]
		app.add_systems(
			PostUpdate,
			sync_inline_tokens.after(sync_dom).in_set(DomRenderSet),
		);
	}
}

/// The [`PostUpdate`] set the incremental pass runs in, for a first paint to
/// order after: a host mounting once the pass has run leaves it nothing
/// stale to patch next frame.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct DomRenderSet;

/// What changed since the last pass, read once per frame so each change is
/// patched exactly once.
#[derive(SystemParam)]
struct DomChanges<'w, 's> {
	/// An element's tag, ie a shape that turned from a `<polygon>` into a
	/// `<path>`.
	tags: Query<'w, 's, Entity, (Changed<Element>, With<DomNode>)>,
	/// A text node's content, or a control's value.
	values: Query<
		'w,
		's,
		Entity,
		(Changed<Value>, With<DomNode>, Without<Attribute>),
	>,
	/// An attribute added or edited.
	attributes: Query<
		'w,
		's,
		Entity,
		(Changed<Value>, With<Attribute>, With<AttributeOf>),
	>,
	/// An element's classes.
	classes: Query<'w, 's, Entity, (Changed<Classes>, With<DomNode>)>,
	/// A parent's child list, or a holder's transclusion.
	children: Query<'w, 's, Entity, Or<(Changed<Children>, Changed<Portal>)>>,
	/// What shows a page of its own whose url changed, its links relative to it.
	followers: Query<'w, 's, Entity, Changed<FollowsLinks>>,
	/// Whether anything is painted at all.
	painted: Query<'w, 's, (), With<DomNode>>,
}

/// System: patch every change into the nodes it is bound to. Exclusive,
/// since a changed child list may paint fresh subtrees whose bindings the
/// next reconcile in the same pass must see.
fn sync_dom(world: &mut World, state: &mut SystemState<DomChanges>) {
	let Ok(changes) = state.get(world) else {
		return;
	};
	if changes.painted.is_empty() {
		return;
	}
	let tags: Vec<Entity> = changes.tags.iter().collect();
	let values: Vec<Entity> = changes.values.iter().collect();
	let attributes: Vec<Entity> = changes.attributes.iter().collect();
	let classes: Vec<Entity> = changes.classes.iter().collect();
	let children: Vec<Entity> = changes.children.iter().collect();
	let followers: Vec<Entity> = changes.followers.iter().collect();
	for entity in tags {
		sync_tag(world, entity);
	}
	for entity in values {
		sync_value(world, entity);
	}
	for entity in attributes {
		sync_attribute(world, entity);
	}
	for entity in classes {
		sync_classes(world, entity);
	}
	for entity in followers {
		sync_links(world, entity);
	}
	// every changed list under one painted element reconciles that element
	// once
	let targets = world.with_state::<(
		RenderTreeQuery,
		Query<&DomNode>,
		Query<(), With<ForeignChildren>>,
	), _>(|(tree, nodes, foreign)| {
		let mut targets: Vec<(Entity, web_sys::Element)> = Vec::new();
		for entity in children {
			if let Some(target) =
				reconcile_target(&tree, &nodes, &foreign, entity)
				&& !targets.iter().any(|(known, _)| *known == target.0)
			{
				targets.push(target);
			}
		}
		targets
	});
	for (entity, target) in targets {
		sync_children(world, entity, target);
	}
}

/// A changed [`Element`] whose node shows another tag: the element painted
/// afresh in the node's place, its bound children moved into it, since a
/// node's tag never changes.
fn sync_tag(world: &mut World, entity: Entity) {
	let (Some(node), Some(tag)) = (
		world
			.get::<DomNode>(entity)
			.and_then(DomNode::element)
			.cloned(),
		world
			.get::<Element>(entity)
			.map(|element| element.tag().to_string()),
	) else {
		return;
	};
	let Some(parent) = node.parent_element() else {
		return;
	};
	if DomRenderer::shows_tag(&node, &tag) {
		return;
	}
	// the binding's removal takes the node with it
	let next = node.next_sibling();
	world.entity_mut(entity).remove::<DomNode>();
	let painted = DomRenderer::new(parent.clone()).render(world, entity);
	for fresh in &painted {
		parent.insert_before(fresh, next.as_ref()).ok();
	}
}

/// A changed [`Value`]: a text node's content, or a control's live value.
fn sync_value(world: &mut World, entity: Entity) {
	let Ok(entity_ref) = world.get_entity(entity) else {
		return;
	};
	let (Some(DomNode::Node(node)), Some(value)) =
		(entity_ref.get::<DomNode>(), entity_ref.get::<Value>())
	else {
		return;
	};
	match entity_ref.get::<Element>() {
		None => {
			if let Some(text) = node.dyn_ref::<web_sys::Text>() {
				let data = value.to_string();
				if text.data() != data {
					DomCell::write_text(text, &data);
				}
			}
		}
		Some(element) if element.displays_value() => {
			DomRenderer::set_control_value(node, value);
		}
		Some(_) => {}
	}
}

/// An attribute entity added or edited: set on its element, or taken off where
/// it is absent ([`Attribute::is_absent`]) or left out
/// ([`HtmlRenderer::leaves_out`]), and bound to it.
fn sync_attribute(world: &mut World, entity: Entity) {
	let Ok(entity_ref) = world.get_entity(entity) else {
		return;
	};
	let (Some(of), Some(attribute), Some(value)) = (
		entity_ref.get::<AttributeOf>(),
		entity_ref.get::<Attribute>(),
		entity_ref.get::<Value>(),
	) else {
		return;
	};
	let element_entity = **of;
	let Some(element) = world
		.get::<DomNode>(element_entity)
		.and_then(DomNode::element)
		.cloned()
	else {
		return;
	};
	let name = attribute.to_string();
	let text = DomRenderer::text_of(value);
	let bound = entity_ref.contains::<DomNode>();
	let is_absent =
		attribute.is_absent(value, entity_ref.contains::<FieldRef>());
	let text = match name.as_str() {
		"href" => world
			.with_state::<LinkQuery, _>(|links| {
				links.resolved_href(element_entity)
			})
			.unwrap_or(text),
		_ => text,
	};
	let is_left_out = is_absent
		|| world.get::<Element>(element_entity).is_some_and(|element| {
			HtmlRenderer::leaves_out(element.tag(), &name, &text)
		});
	match name.as_str() {
		"class" => sync_classes(world, element_entity),
		_ if is_left_out => {
			element.remove_attribute(&name).ok();
		}
		_ => {
			element.set_attribute(&name, &text).ok();
		}
	}
	if !bound {
		world.entity_mut(entity).insert(DomNode::attribute(element));
	}
}

/// The links of what follows its own, each told as the page it shows now
/// resolves it.
fn sync_links(world: &mut World, follower: Entity) {
	let links = world
		.with_state::<LinkQuery, _>(|links| links.resolved_hrefs(follower));
	for (link, href) in links {
		if let Some(element) =
			world.get::<DomNode>(link).and_then(DomNode::element)
			&& element.get_attribute("href").as_ref() != Some(&href)
		{
			element.set_attribute("href", &href).ok();
		}
	}
}

/// An element's merged `class`: its `Classes`, its `class` attribute and its
/// [`InlineTokens`]' class, or none.
fn sync_classes(world: &mut World, entity: Entity) {
	let Some(element) = world
		.get::<DomNode>(entity)
		.and_then(DomNode::element)
		.cloned()
	else {
		return;
	};
	let inline = world
		.get::<InlineTokens>(entity)
		.filter(|style| !style.is_empty())
		.map(InlineTokens::class);
	let class = world.with_state::<ElementQuery, _>(|elements| {
		InlineTokens::class_attribute(
			elements
				.get(entity)
				.ok()
				.and_then(|view| view.class_attribute()),
			inline.as_ref(),
		)
	});
	match class {
		Some(class) => {
			element.set_attribute("class", &class).ok();
		}
		None => {
			element.remove_attribute("class").ok();
		}
	}
}

/// On an element painted past the page's sheet: its [`InlineTokens`], which no
/// rule there says, are still to be set on it.
#[cfg(feature = "style")]
#[derive(Debug, Default, Clone, Copy, Component)]
#[component(storage = "SparseSet", clone_behavior = Ignore)]
pub(super) struct UnstyledNode;

/// The [`InlineTokens`] changes since the last pass.
#[cfg(feature = "style")]
#[derive(SystemParam)]
struct InlineTokenChanges<'w, 's> {
	restyled: Query<
		'w,
		's,
		Entity,
		(
			With<DomNode>,
			Or<(Changed<InlineTokens>, With<UnstyledNode>)>,
		),
	>,
	unstyled: RemovedComponents<'w, 's, InlineTokens>,
	rule_sets: Query<'w, 's, (), Changed<RuleSet>>,
	css_map: Res<'w, CssTokenMap>,
}

/// The CSSOM properties [`sync_inline_tokens`] set, and the variable names it
/// writes them with.
#[cfg(feature = "style")]
#[derive(Default)]
struct InlineProperties {
	/// The properties last set on each element, so one its style no longer
	/// declares is removed.
	applied: HashMap<Entity, Vec<String>>,
	/// The name each variable takes in the page's sheet, per scope
	/// ([`StyleQuery::layers`]), forgotten when a rule set changes.
	names: HashMap<Vec<Entity>, HashMap<CssVariable, CssVariable>>,
}

/// System: set a changed [`InlineTokens`] as its element's CSSOM properties,
/// important as the sheet writes the minted class's rule, so a style
/// changing every frame (a tween) never waits on a sheet re-bake. A style
/// gone takes its properties with it.
#[cfg(feature = "style")]
fn sync_inline_tokens(
	world: &mut World,
	state: &mut SystemState<InlineTokenChanges>,
	mut properties: Local<InlineProperties>,
) -> Result {
	// a world without the style system has no inline tokens to set
	let Ok(mut changes) = state.get_mut(world) else {
		return Ok(());
	};
	let restyled: Vec<Entity> = changes.restyled.iter().collect();
	let unstyled: Vec<Entity> = changes.unstyled.read().collect();
	if !changes.rule_sets.is_empty() || changes.css_map.is_changed() {
		properties.names.clear();
	}
	for entity in unstyled {
		let applied = properties.applied.remove(&entity).unwrap_or_default();
		if let Some(style) = css_style_of(world, entity) {
			for property in applied {
				style.remove_property(&property).ok();
			}
		}
		sync_classes(world, entity);
	}
	for entity in restyled {
		world.entity_mut(entity).remove::<UnstyledNode>();
		let Some(style) = css_style_of(world, entity) else {
			continue;
		};
		let declarations = world
			.get::<InlineTokens>(entity)
			.filter(|style| !style.is_empty())
			.map(|style| {
				CssRule::from_rule(
					world.resource::<CssTokenMap>(),
					&style.rule(),
				)
			})
			.transpose()?
			.map(CssRule::into_declarations)
			.unwrap_or_default();
		let names =
			world.with_state::<StyleQuery, _>(|query| -> Result<_> {
				let layers = query.layers(entity);
				match properties.names.get(&layers) {
					Some(names) => names.clone().xok(),
					None => query
						.variable_names(entity, &CssBuilder::page(false))?
						.xtap(|names| {
							properties.names.insert(layers, names.clone());
						})
						.xok(),
				}
			})?;
		let applied: Vec<String> = declarations
			.iter()
			.map(|(key, value)| {
				let property = key.format(&names);
				style
					.set_property_with_priority(
						&property,
						&value.format(&names),
						"important",
					)
					.ok();
				property
			})
			.collect();
		for stale in properties
			.applied
			.insert(entity, applied.clone())
			.unwrap_or_default()
			.into_iter()
			.filter(|property| !applied.contains(property))
		{
			style.remove_property(&stale).ok();
		}
		sync_classes(world, entity);
	}
	Ok(())
}

/// The CSSOM declaration of `entity`'s painted element, html or svg.
#[cfg(feature = "style")]
fn css_style_of(
	world: &World,
	entity: Entity,
) -> Option<web_sys::CssStyleDeclaration> {
	let element = world.get::<DomNode>(entity)?.element()?;
	element
		.dyn_ref::<web_sys::HtmlElement>()
		.map(web_sys::HtmlElement::style)
		.or_else(|| {
			element
				.dyn_ref::<web_sys::SvgElement>()
				.map(web_sys::SvgElement::style)
		})
}

/// Reconcile `target`'s DOM children against the entities `entity` holds: a
/// surviving node already in place is untouched, one elsewhere moves before
/// what is there, a new one is painted, and what is left past the end is
/// gone.
fn sync_children(world: &mut World, entity: Entity, target: web_sys::Element) {
	let mut renderer = DomRenderer::new(target.clone());
	let mut expected = Vec::new();
	collect_children(world, &mut renderer, entity, &mut expected);
	let current = target.child_nodes();
	for (index, node) in expected.iter().enumerate() {
		let existing = current.item(index as u32);
		if existing.as_ref() == Some(node) {
			continue;
		}
		target.insert_before(node, existing.as_ref()).ok();
	}
	while current.length() as usize > expected.len() {
		let Some(last) = target.last_child() else {
			break;
		};
		target.remove_child(&last).ok();
	}
}

/// The painted element `entity`'s children land in: itself when it paints as
/// one, else the nearest visual ancestor that does, crossing a transclusion
/// to its holder. `None` outside any painted tree, and inside a
/// [`ForeignChildren`] element, whose children are the document's.
fn reconcile_target(
	tree: &RenderTreeQuery,
	nodes: &Query<&DomNode>,
	foreign: &Query<(), With<ForeignChildren>>,
	entity: Entity,
) -> Option<(Entity, web_sys::Element)> {
	for ancestor in tree.iter_ancestors_inclusive(entity) {
		if foreign.contains(ancestor) {
			return None;
		}
		if let Some(element) =
			nodes.get(ancestor).ok().and_then(DomNode::element)
		{
			return Some((ancestor, element.clone()));
		}
	}
	None
}

/// What one entity contributes to its parent's DOM child list.
enum Contribution {
	/// The node it is bound to.
	Node(web_sys::Node),
	/// Its own children, through it: a document element, a group with no
	/// node of its own.
	Children,
	/// Nodes painted fresh.
	Paint,
	/// Nothing: an attribute's binding, never a child.
	None,
}

fn contribution(world: &World, entity: Entity) -> Contribution {
	match world.get::<DomNode>(entity) {
		Some(DomNode::Node(node)) => Contribution::Node((**node).clone()),
		Some(DomNode::Document(_)) => Contribution::Children,
		Some(DomNode::Attribute(_)) => Contribution::None,
		// the document's own `<html>` is transparent; anything else with a
		// node of its own paints, and a group without one contributes its
		// children
		None if world
			.get::<Element>(entity)
			.is_some_and(|element| element.tag() != "html")
			|| world.get::<Value>(entity).is_some()
			|| world.get::<Comment>(entity).is_some() =>
		{
			Contribution::Paint
		}
		None => Contribution::Children,
	}
}

/// The nodes `entity`'s children contribute to its DOM child list, in order,
/// each holder contributing what it transcludes.
fn collect_children(
	world: &mut World,
	renderer: &mut DomRenderer,
	entity: Entity,
	out: &mut Vec<web_sys::Node>,
) {
	let children: Vec<Entity> =
		world.with_state::<RenderTreeQuery, _>(|tree| {
			tree.children(entity).collect()
		});
	for child in children {
		collect(world, renderer, child, out);
	}
}

/// The nodes `entity` contributes to its parent's DOM child list.
fn collect(
	world: &mut World,
	renderer: &mut DomRenderer,
	entity: Entity,
	out: &mut Vec<web_sys::Node>,
) {
	match contribution(world, entity) {
		Contribution::Node(node) => out.push(node),
		Contribution::Children => {
			collect_children(world, renderer, entity, out)
		}
		Contribution::Paint => out.extend(renderer.render(world, entity)),
		Contribution::None => {}
	}
}

#[cfg(test)]
mod test {
	use super::super::test_ext::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use wasm_bindgen::JsCast;

	/// A box in each row of a list shows what its record holds, as the row
	/// arrives and after, on a page painted before any did.
	///
	/// REGRESSION: a row's `false` was written as `checked="false"`, which html
	/// reads as ticked, so everything in a shared list was done.
	#[cfg(feature = "scene")]
	#[beet_core::test(browser)]
	async fn a_listed_box_shows_its_record() {
		use beet_net::prelude::*;

		let mut app = dom_app();
		app.install_types::<(
			AsyncPlugin,
			StorePlugin,
			beet_scene::prelude::SceneStorePlugin,
		)>();
		let source = BlobStore::temp();
		for (path, text) in [
			(
				"main.bsx",
				r#"<main>
	<Collection name="org.beet.beetmania.todo" key="tid" seed="todos.json">
		<StringField name="title"/>
		<BoolField name="done"/>
	</Collection>
	<ul bx:for="$collection:org.beet.beetmania.todo">
		<li><input type="checkbox" checked=$record:done/><button disabled=$record:done>Water</button></li>
	</ul>
</main>"#,
			),
			(
				"todos.json",
				r#"{
	"3lf2a7kq3xc2a": {"title": "Sow", "done": false},
	"3lf2a7kq3xc2b": {"title": "Water", "done": true},
	"3lf2a7kq3xc2c": {"title": "Pick"}
}"#,
			),
		] {
			source
				.insert(&FwdPath::new(path).unwrap(), text)
				.await
				.unwrap();
		}
		// the runtime's own package, its user's rows kept in the page
		let root = app
			.world_mut()
			.spawn((
				PackageStore::root(source.clone()),
				UserTableStore,
				InMemoryTableStore::default(),
			))
			.id();
		let host = app.world_mut().spawn_empty().add_child(root).id();
		let target = paint(&mut app, host);
		app.world_mut()
			.run_async_local_then(async move |world| {
				beet_scene::prelude::LinkedPackage::compile(
					&world,
					&source,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await
			.unwrap();
		let settle = async |app: &mut App| {
			for _ in 0..8 {
				AsyncRunner::settle_async_tasks(app.world_mut()).await;
				app.update();
			}
		};
		let ticked = |target: &web_sys::Element| {
			let boxes = target.query_selector_all("input").unwrap();
			(0..boxes.length())
				.map(|i| {
					let input = boxes
						.get(i)
						.unwrap()
						.unchecked_into::<web_sys::HtmlInputElement>();
					let button = input.next_element_sibling().unwrap();
					(input.checked(), button.has_attribute("disabled"))
				})
				.collect::<Vec<_>>()
		};
		settle(&mut app).await;
		ticked(&target).xpect_eq(vec![
			(false, false),
			(true, true),
			(false, false),
		]);
		// the page a server sends of the same rows ticks the same one
		let served = serve(&mut app, host);
		ticked(&served).xpect_eq(ticked(&target));

		// and another's change shows in a box nobody here has touched
		for mut record in app
			.world_mut()
			.query::<&mut Record>()
			.iter_mut(app.world_mut())
			.filter(|record| record.value.get("done").is_some())
		{
			let done = record.value["done"] == Value::Bool(true);
			record.value.insert("done", !done).unwrap();
		}
		settle(&mut app).await;
		ticked(&target).xpect_eq(vec![
			(true, true),
			(false, false),
			(true, true),
		]);
	}

	/// An element whose tag changes, as a shape's does on rounding its
	/// corners, is painted afresh where it stood, in its namespace, with its
	/// attributes and its children, the same nodes moved into it.
	#[beet_core::test(browser)]
	fn a_changed_tag_paints_afresh() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<svg viewBox="0 0 2 2">
				<polygon points="0,0 2,0 0,2"><title>"beet"</title></polygon>
				<circle r="1"/>
			</svg>
		});
		let target = paint(&mut app, host);
		let shape = element(app.world_mut(), "polygon");
		let title = element(app.world_mut(), "title");
		let title = node_of(app.world(), title);
		app.world_mut()
			.entity_mut(shape)
			.insert(Element::new("path"));
		app.update();
		let svg = target.query_selector("svg").unwrap().unwrap();
		let path = svg.first_element_child().unwrap();
		path.local_name().xpect_eq("path");
		path.namespace_uri()
			.xpect_eq(Some("http://www.w3.org/2000/svg".to_string()));
		path.get_attribute("points")
			.xpect_eq(Some("0,0 2,0 0,2".to_string()));
		path.first_child().xpect_eq(Some(title));
		path.next_element_sibling()
			.unwrap()
			.local_name()
			.xpect_eq("circle");
		svg.child_element_count().xpect_eq(2);
		node_of(app.world(), shape).xpect_eq(web_sys::Node::from(path));
	}

	/// Changed [`InlineTokens`] are set as their element's important properties,
	/// its tokens as the page's sheet names them, a property it no longer
	/// declares leaves, and a style gone takes its properties and class with
	/// it.
	#[cfg(feature = "style")]
	#[beet_core::test(browser)]
	fn inline_tokens_set_their_properties() {
		let mut app = dom_app();
		app.add_plugins((material::MaterialStylePlugin, StylePlugin));
		let host = build(&mut app, rsx! { <p>"beets"</p> });
		paint(&mut app, host);
		let para = element(app.world_mut(), "p");
		let restyle = |app: &mut App, source: &str| {
			app.world_mut()
				.entity_mut(para)
				.insert(InlineTokens::parse(source).unwrap());
			app.update();
		};
		restyle(&mut app, "{opacity:0.5, fill:\"#ff0000\"}");
		let element = html_element(app.world(), para);
		let style = element.style();
		style.get_property_value("opacity").unwrap().xpect_eq("0.5");
		style.get_property_priority("opacity").xpect_eq("important");
		element.class_name().xpect_starts_with("inline-");
		// a token reads the variable by the name the page's sheet gives it
		restyle(&mut app, "{fill:$token:Primary}");
		style.get_property_value("opacity").unwrap().xpect_eq("");
		style
			.get_property_value("fill")
			.unwrap()
			.xpect_eq("var(--primary)");
		app.world_mut().entity_mut(para).remove::<InlineTokens>();
		app.update();
		style.get_property_value("fill").unwrap().xpect_eq("");
		element.class_name().xpect_eq("");
	}

	/// An element styled in a frame before the one that paints it, ie of a page
	/// built off its surface, has its properties as it is painted.
	#[cfg(feature = "style")]
	#[beet_core::test(browser)]
	fn an_element_painted_late_keeps_its_style() {
		let mut app = dom_app();
		app.add_plugins((material::MaterialStylePlugin, StylePlugin));
		let host = build(&mut app, rsx! { <main/> });
		paint(&mut app, host);
		let main = element(app.world_mut(), "main");
		let para = app
			.world_mut()
			.spawn_template(rsx! {
				<p {InlineTokens::parse("{opacity:0.5}").unwrap()}>"beets"</p>
			})
			.unwrap()
			.id();
		app.update();
		app.world_mut().spawn((ChildOf(main), Portal::new(para)));
		app.update();
		html_element(app.world(), para)
			.style()
			.get_property_value("opacity")
			.unwrap()
			.xpect_eq("0.5");
	}

	/// A record's value that would run a script goes nowhere: a link and a
	/// frame bound to one are painted, adopted and edited without it, a click
	/// on the link runs nothing, and the address of a page is told as ever.
	#[beet_core::test(browser)]
	async fn a_records_script_never_runs() {
		// what ran by a click on the link of `page`, and by the frame loading
		let ran = async |page: &web_sys::Element| {
			page.query_selector("a")
				.unwrap()
				.unwrap()
				.unchecked_into::<web_sys::HtmlElement>()
				.click();
			time_ext::sleep_millis(300).await;
			js_sys::eval("window.beetRan ?? ''")
				.unwrap()
				.as_string()
				.unwrap()
		};
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<main><a href="">"their site"</a><iframe src=""></iframe></main>
		});
		let (link, frame) = (
			element(app.world_mut(), "a"),
			element(app.world_mut(), "iframe"),
		);
		for (element, name) in [(link, "site"), (frame, "clip")] {
			let attribute = app.world().get::<Attributes>(element).unwrap()[0];
			app.world_mut()
				.entity_mut(attribute)
				.insert(FieldRef::new(name));
		}
		let script =
			|from: &str| format!(" Java\tScript:void(top.beetRan='{from}')");
		set_document(
			&mut app,
			host,
			value!({ "site": (script("link")), "clip": (script("frame")) }),
		);
		app.update();
		// served, and adopted with nothing to mend
		let served = serve(&mut app, host);
		let markup = served.inner_html();
		adopt(&mut app, host, &served).is_clean().xpect_true();
		ran(&served).await.xpect_eq("");
		markup.xnot().xpect_contains("beetRan");
		// painted from nothing, then edited to another
		let painted = paint(&mut app, host);
		set_document(
			&mut app,
			host,
			value!({ "site": (script("edit")), "clip": (script("edit")) }),
		);
		app.update();
		ran(&painted).await.xpect_eq("");
		painted.inner_html().xnot().xpect_contains("beetRan");
		// a page is an address like any other
		set_document(
			&mut app,
			host,
			value!({ "site": "https://example.com/beets", "clip": "about:blank" }),
		);
		app.update();
		painted
			.inner_html()
			.xpect_contains("href=\"https://example.com/beets\"")
			.xpect_contains("src=\"about:blank\"");
		// and is taken off again by what runs
		set_document(
			&mut app,
			host,
			value!({ "site": (script("last")), "clip": "about:blank" }),
		);
		app.update();
		html_element(app.world(), link)
			.has_attribute("href")
			.xpect_false();
	}

	/// A handler written onto an element once it is painted is no attribute of
	/// it, so a click runs nothing.
	#[beet_core::test(browser)]
	fn a_handler_written_later_never_runs() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<main><button>"press"</button></main>
		});
		let painted = paint(&mut app, host);
		let button = element(app.world_mut(), "button");
		app.world_mut().spawn((
			Attribute::new("onclick"),
			Value::new("window.beetPressed = 1"),
			AttributeOf::new(button),
		));
		app.update();
		let button = html_element(app.world(), button);
		button.has_attribute("onclick").xpect_false();
		button.click();
		js_sys::eval("window.beetPressed === undefined")
			.unwrap()
			.as_bool()
			.unwrap()
			.xpect_true();
		painted.inner_html().xpect_contains("press");
	}

	/// A link in what follows its own is told resolved against the page that
	/// shows, and told again as its url changes, one to another site as written.
	#[beet_core::test(browser)]
	fn links_follow_the_page_they_are_on() {
		let mut app = dom_app();
		let host = build(
			&mut app,
			rsx! { <main><a href="next">"next"</a><a href="https://example.org/">"away"</a></main> },
		);
		let main = element(app.world_mut(), "main");
		let show = |app: &mut App, page: &str| {
			app.world_mut().entity_mut(main).insert(FollowsLinks {
				page: Url::coerce(page),
			});
		};
		let hrefs = |container: &web_sys::Element| {
			let links = container.query_selector_all("a").unwrap();
			(0..links.length())
				.filter_map(|i| links.item(i))
				.map(|link| {
					link.unchecked_into::<web_sys::Element>()
						.get_attribute("href")
						.unwrap()
				})
				.collect::<Vec<_>>()
		};
		show(&mut app, "/docs/intro");
		let container = paint(&mut app, host);
		hrefs(&container).xpect_eq(vec![
			"/docs/next".to_string(),
			"https://example.org/".into(),
		]);
		show(&mut app, "/blog/intro");
		app.update();
		hrefs(&container)[0].as_str().xpect_eq("/blog/next");
	}

	/// A shape filled by a token aliasing a tone follows that tone's
	/// variable overridden in a doubled `:root`, as a stylesheet laid over
	/// the page's would recolor it with no world.
	#[cfg(feature = "style")]
	#[beet_core::test(browser)]
	fn an_alias_follows_an_overridden_tone() {
		use crate::style::CssBuilder;
		use crate::style::StyleQuery;
		use crate::style::material::*;
		use crate::style::properties::FillProp;
		let mut app = dom_app();
		app.add_plugins((MaterialStylePlugin, StylePlugin));
		app.world_mut()
			.spawn(DeclaredToken::alias("LogoBottom", "Primary24"));
		app.world_mut()
			.global_mut()
			.get_mut::<RuleSet>()
			.unwrap()
			.insert_rule(
				Rule::new()
					.with_selector(Selector::class("logo-part"))
					.with_value(
						FillProp,
						Paint::parse("$token:LogoBottom").unwrap(),
					),
			);
		let host = build(&mut app, rsx! {
			<svg viewBox="0 0 10 10"><rect class="logo-part" width="10" height="10"/></svg>
		});
		app.update();
		let page = serve(&mut app, host);
		// the page's sheet, as its head carries it
		let sheet = document_ext::create_element("style");
		sheet.set_text_content(Some(
			&app.world_mut()
				.with_state::<StyleQuery, _>(|style| {
					style.build_css(host, &CssBuilder::page(false))
				})
				.unwrap(),
		));
		document_ext::head().append_child(&sheet).unwrap();
		let fill = || {
			let rect = page.query_selector("rect").unwrap().unwrap();
			web_sys::window()
				.unwrap()
				.get_computed_style(&rect)
				.unwrap()
				.unwrap()
				.get_property_value("fill")
				.unwrap()
		};
		let tone = ThemeTones::of(app.world(), host)
			.unwrap()
			.tone(ThemePalette::Primary, 24)
			.to_srgba();
		let channel = |value: f32| (value * 255.).round() as u8;
		fill().xpect_eq(format!(
			"rgb({}, {}, {})",
			channel(tone.red),
			channel(tone.green),
			channel(tone.blue)
		));
		// an override of the tone a changed key derives
		let overrides = document_ext::create_element("style");
		overrides.set_text_content(Some(
			":root:root{--org-beet-ui-themeTones-primary-24:#ff0000;}",
		));
		document_ext::head().append_child(&overrides).unwrap();
		fill().xpect_eq("rgb(255, 0, 0)");
		sheet.remove();
		overrides.remove();
		page.remove();
	}

	/// A changed value patches its text node in place: the same node, new
	/// data.
	#[beet_core::test(browser)]
	fn a_value_change_patches_the_same_text_node() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! { <h1>"Garden"</h1> });
		let target = paint(&mut app, host);
		let heading = element(app.world_mut(), "h1");
		let text = app.world().get::<Children>(heading).unwrap()[0];
		let node = node_of(app.world(), text);
		*app.world_mut().get_mut::<Value>(text).unwrap() =
			Value::str("Orchard");
		app.update();
		target.text_content().unwrap().xpect_eq("Orchard");
		node_of(app.world(), heading)
			.first_child()
			.unwrap()
			.xpect_eq(node);
	}

	/// A control the DOM already agrees with is left alone, caret and all;
	/// one it disagrees with is reassigned.
	#[beet_core::test(browser)]
	fn a_control_the_dom_agrees_with_is_left_alone() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<TextField field={FieldRef::new("name")}/>
		});
		set_document(&mut app, host, value!({ "name": "pete" }));
		app.update();
		paint(&mut app, host);
		let input = element(app.world_mut(), "input");
		let input = node_of(app.world(), input)
			.dyn_into::<web_sys::HtmlInputElement>()
			.unwrap();
		// the user typed ahead: the DOM holds what the world is about to
		input.set_value("peter");
		input.set_selection_range(1, 1).unwrap();
		set_document(&mut app, host, value!({ "name": "peter" }));
		app.update();
		input.selection_start().unwrap().xpect_eq(Some(1));
		// a value the DOM does not hold is written
		set_document(&mut app, host, value!({ "name": "pete" }));
		app.update();
		input.value().xpect_eq("pete");
	}

	/// A changed child list moves what moved and paints only what is new: a
	/// surviving node is the same instance, the departed one is gone.
	#[beet_core::test(browser)]
	fn a_children_change_keeps_surviving_nodes() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<ul><li>"a"</li><li>"b"</li><li>"c"</li></ul>
		});
		let target = paint(&mut app, host);
		let list = element(app.world_mut(), "ul");
		let items: Vec<Entity> =
			app.world().get::<Children>(list).unwrap().iter().collect();
		let (first, second, third) = (items[0], items[1], items[2]);
		let (node_first, node_third) =
			(node_of(app.world(), first), node_of(app.world(), third));
		// the third moves first, the second leaves, a fourth arrives last
		let fourth = app
			.world_mut()
			.spawn((Element::new("li"), children![Value::str("d")]))
			.id();
		app.world_mut().entity_mut(second).despawn();
		app.world_mut()
			.entity_mut(list)
			.detach_children(&[first, third])
			.add_children(&[third, first, fourth]);
		app.update();
		let painted = target.query_selector_all("li").unwrap();
		painted.length().xpect_eq(3);
		painted.item(0).unwrap().xpect_eq(node_third);
		painted.item(1).unwrap().xpect_eq(node_first);
		painted
			.item(2)
			.unwrap()
			.text_content()
			.unwrap()
			.xpect_eq("d");
	}

	/// A despawned entity's node leaves the document with it.
	#[beet_core::test(browser)]
	fn a_despawn_removes_the_node() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! { <ul><li>"a"</li><li>"b"</li></ul> });
		let target = paint(&mut app, host);
		let list = element(app.world_mut(), "ul");
		let second = app.world().get::<Children>(list).unwrap()[1];
		let node = node_of(app.world(), second);
		app.world_mut().entity_mut(second).despawn();
		app.update();
		target
			.query_selector_all("li")
			.unwrap()
			.length()
			.xpect_eq(1);
		node.parent_node().xpect_none();
	}

	/// An attribute the world never stated survives a reconcile of the ones
	/// it does: a `<details>` the user opened stays open while its id, its
	/// classes and its stated attributes change around it.
	#[beet_core::test(browser)]
	fn an_unstated_attribute_survives() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! {
			<details id="editor"><summary>"Scene editor"</summary></details>
		});
		let _target = paint(&mut app, host);
		let details = element(app.world_mut(), "details");
		let node = node_of(app.world(), details)
			.dyn_into::<web_sys::Element>()
			.unwrap();
		node.set_attribute("open", "").unwrap();
		// the world edits a stated attribute
		ElementWorldMut::new(app.world_mut().entity_mut(details))
			.set_attribute("id", "inspector");
		app.update();
		node.has_attribute("open").xpect_true();
		node.get_attribute("id")
			.xpect_eq(Some("inspector".to_string()));
		// classes arrive from the world
		app.world_mut()
			.entity_mut(details)
			.insert(Classes::new(["open-editor"]));
		app.update();
		node.get_attribute("class")
			.xpect_eq(Some("open-editor".to_string()));
		node.has_attribute("open").xpect_true();
		// a stated attribute leaving takes only itself
		ElementWorldMut::new(app.world_mut().entity_mut(details))
			.remove_attribute("id");
		app.update();
		node.has_attribute("id").xpect_false();
		node.has_attribute("open").xpect_true();
	}

	/// A painted subtree re-parented under a fresh parent is reused, node
	/// and all, rather than painted again.
	#[beet_core::test(browser)]
	fn a_painted_subtree_is_reused_under_a_new_parent() {
		let mut app = dom_app();
		let host = build(&mut app, rsx! { <div><span>"keep"</span></div> });
		let target = paint(&mut app, host);
		let span = element(app.world_mut(), "span");
		let node = node_of(app.world(), span);
		let section = app
			.world_mut()
			.spawn((Element::new("section"), ChildOf(host)))
			.id();
		app.world_mut().entity_mut(span).insert(ChildOf(section));
		app.update();
		target
			.query_selector("section > span")
			.unwrap()
			.unwrap()
			.xpect_eq(node.dyn_into::<web_sys::Element>().unwrap());
		target
			.query_selector_all("span")
			.unwrap()
			.length()
			.xpect_eq(1);
	}
}
