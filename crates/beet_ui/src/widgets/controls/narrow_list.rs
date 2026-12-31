//! [`NarrowList`]: a list its reader narrows, by words and by a field's
//! values, every entry already on the page.
//!
//! Narrowing is the reader's side alone: the list is served whole, so it reads
//! without a script, and an entry left out is only `hidden`. The web runs
//! `narrow_list.js` and the terminal its native twin, [`narrow_lists`].
use crate::prelude::*;
use crate::style::material::classes;
use beet_core::prelude::*;

/// A field a [`NarrowList`] is narrowed by, a select of its values.
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect)]
pub struct NarrowField {
	/// The name an entry's values are under ([`NarrowList::entry`]), and the
	/// address keeps the choice by.
	pub name: SmolStr,
	/// What the select says before a choice, ie `Any sector`.
	pub label: SmolStr,
	/// The values to choose from, in the order listed.
	pub options: Vec<SmolStr>,
}

/// A list narrowed as it is read: a search over the text of its entries and a
/// select for each of `fields`, above the entries in its slot, each marked by
/// [`NarrowList::entry`]. An entry shows where it holds every word searched
/// for and every value chosen, and the count beside the controls says how
/// many do.
///
/// On the web what was asked for is kept in the address, ie
/// `?words=surf&region=Kiama`, so a link opens the list narrowed.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// let region = NarrowField {
/// 	name: "region".into(),
/// 	label: "Any region".into(),
/// 	options: vec!["Kiama".into(), "Wollongong".into()],
/// };
/// let surf = NarrowList::entry([("region".into(), vec!["Kiama".into()])]);
/// rsx! {
/// 	<NarrowList fields={vec![region]} total=1>
/// 		<div {surf}>"Kiama Surf Club"</div>
/// 	</NarrowList>
/// };
/// ```
#[template]
pub fn NarrowList(
	/// The fields a select narrows by.
	#[prop(default)]
	fields: Vec<NarrowField>,
	/// How many entries the list holds.
	total: usize,
) -> impl Bundle {
	let selects = fields
		.into_iter()
		.map(|field| {
			let options = field
				.options
				.into_iter()
				.map(|option| {
					let value = option.to_string();
					rsx! { <option value={value.clone()}>{value}</option> }
				})
				.collect::<Vec<_>>();
			let label = field.label.to_string();
			rsx! {
				<select
					{Classes::new([classes::SELECT, classes::SELECT_OUTLINED])}
					name={field.name.to_string()}
					aria-label={label.clone()}>
					<option value="">{label}</option>
					{options}
				</select>
			}
		})
		.collect::<Vec<_>>();
	let script = format!(
		"{{const ENTRY={:?},WORDS={:?},LIST={:?};\n{}}}",
		NarrowList::ENTRY,
		NarrowList::WORDS,
		classes::NARROW_LIST.as_selector(),
		include_str!("./narrow_list.js"),
	);
	rsx! {
		<div {Classes::new([classes::NARROW_LIST])}>
			<form {Classes::new([classes::NARROW_FORM, classes::PRINT_HIDDEN])} role="search">
				<input
					{Classes::new([classes::INPUT, classes::INPUT_OUTLINED])}
					type="search"
					name={NarrowList::WORDS}
					placeholder="Search"
					aria-label="Search"/>
				{selects}
				<output>{format!("{total} of {total}")}</output>
			</form>
			<slot/>
			<script {VouchedScript::new(&script)}>{script}</script>
		</div>
	}
}

impl NarrowList {
	/// The attribute an entry's values are in, JSON lists by field name.
	pub const ENTRY: &'static str = "data-narrow";
	/// The name of the search field, which no [`NarrowField`] takes.
	pub const WORDS: &'static str = "words";

	/// Marks an element an entry of the list it is in, holding `values` of
	/// each [`NarrowField`] by name.
	pub fn entry(
		values: impl IntoIterator<Item = (SmolStr, Vec<SmolStr>)>,
	) -> impl Bundle {
		let values = values
			.into_iter()
			.map(|(name, values)| {
				(
					name,
					Value::List(values.into_iter().map(Value::Str).collect()),
				)
			})
			.collect::<Map>()
			.xmap(Value::Map);
		Attribute::bundle(Self::ENTRY, values.to_json_string())
	}

	/// Whether an entry of `text` in lower case holding `values` shows where
	/// `wanted` is asked for, each control's name and what it holds.
	#[cfg(feature = "surface_input")]
	fn shows(text: &str, values: &Value, wanted: &[(SmolStr, String)]) -> bool {
		wanted.iter().all(|(name, wanted)| match name.as_str() {
			Self::WORDS => wanted
				.to_lowercase()
				.split_whitespace()
				.all(|word| text.contains(word)),
			name => values
				.get(name)
				.and_then(|values| values.as_list().ok())
				.is_some_and(|values| {
					values.iter().any(|value| {
						value.as_str().is_ok_and(|value| value == wanted)
					})
				}),
		})
	}
}

/// Native twin of `narrow_list.js`: each [`NarrowList`] one of whose controls
/// changed hides the entries that do not hold what its controls ask for, and
/// counts the rest.
// registered by `SurfaceInputPlugin`, so gated like it.
#[cfg(feature = "surface_input")]
pub(crate) fn narrow_lists(
	changed: Populated<Entity, (Changed<Value>, With<Element>)>,
	elements: ElementQuery,
	text: ElementTextQuery,
	ancestors: Query<&ChildOf>,
	children: Query<&Children>,
	values: Query<&Value>,
	mut commands: Commands,
) -> Result {
	let lists = changed
		.iter()
		.filter_map(|control| {
			ancestors.iter_ancestors(control).find(|ancestor| {
				elements.get(*ancestor).is_ok_and(|view| {
					view.contains_class_name(&classes::NARROW_LIST)
				})
			})
		})
		.collect::<HashSet<_>>();
	for list in lists {
		let mut wanted = Vec::new();
		let mut count = None;
		let mut entries = Vec::new();
		for view in elements.iter_descendants_inclusive(list) {
			if let Some(held) = view.attribute(NarrowList::ENTRY) {
				entries.push((
					view.entity,
					view.attribute("hidden").is_some(),
					Value::parse_json(held.value.as_str()?)?,
				));
			} else if view.tag() == "output" {
				count = children
					.get(view.entity)
					.ok()
					.and_then(|children| children.first().copied());
			} else if matches!(view.tag(), "input" | "select")
				&& let Some(name) = view.attribute("name")
				&& let Ok(asked) = values.get(view.entity)
				&& let asked = asked.to_string()
				&& !asked.trim().is_empty()
			{
				wanted.push((
					SmolStr::new(name.value.as_str()?),
					asked.trim().into(),
				));
			}
		}
		let mut shown = 0;
		let total = entries.len();
		for (entry, was_hidden, held) in entries {
			let content = text.text_content(entry).to_lowercase();
			let hidden = !NarrowList::shows(&content, &held, &wanted);
			shown += usize::from(!hidden);
			if hidden != was_hidden {
				commands.entity(entry).queue(|entity: EntityWorldMut| {
					let mut element = ElementWorldMut::new(entity);
					if !element.remove_attribute("hidden") {
						element.set_attribute("hidden", "");
					}
				});
			}
		}
		if let Some(count) = count {
			commands
				.entity(count)
				.insert(Value::str(format!("{shown} of {total}")));
		}
	}
	OK
}

#[cfg(all(test, feature = "tui"))]
mod test {
	use super::*;

	/// Three farms in a list narrowed by region.
	fn world() -> World {
		let mut world = (TemplatePlugin, RecordPlugin).into_world();
		let farms = [
			("East Patch", "Coast"),
			("Hill Farm", "Valley"),
			("Moss Bed", "Coast"),
		]
		.into_iter()
		.map(|(title, region)| {
			let entry =
				NarrowList::entry([("region".into(), vec![region.into()])]);
			rsx! { <article {entry}>{title}" beets"</article> }
		})
		.collect::<Vec<_>>();
		let region = NarrowField {
			name: "region".into(),
			label: "Any region".into(),
			options: vec!["Coast".into(), "Valley".into()],
		};
		world
			.spawn_template(rsx! {
				<NarrowList fields={vec![region]} total=3>{farms}</NarrowList>
			})
			.unwrap();
		world
	}

	/// The entries shown and what the count says once the search holds `words`
	/// and the select `region`.
	fn narrow(
		world: &mut World,
		words: &str,
		region: &str,
	) -> (Vec<String>, String) {
		for (tag, value) in [("input", words), ("select", region)] {
			let control = world
				.query::<(Entity, &Element)>()
				.iter(world)
				.find(|(_, element)| element.tag() == tag)
				.unwrap()
				.0;
			world.entity_mut(control).insert(Value::str(value));
		}
		world
			.run_system_cached::<Result, _, _>(narrow_lists)
			.unwrap()
			.unwrap();
		world.flush();
		world.with_state::<(Query<Entity, With<Element>>, ElementQuery, ElementTextQuery), _>(
			|(entities, elements, text)| {
				let views = entities
					.iter()
					.map(|entity| elements.get(entity).unwrap())
					.collect::<Vec<_>>();
				(
					views
						.iter()
						.filter(|view| {
							view.tag() == "article"
								&& view.attribute("hidden").is_none()
						})
						.map(|view| text.text_content(view.entity))
						.collect(),
					views
						.iter()
						.find(|view| view.tag() == "output")
						.unwrap()
						.xmap(|view| text.text_content(view.entity)),
				)
			},
		)
	}

	/// Every word and every value chosen narrows, and clearing them brings the
	/// entries back.
	#[beet_core::test]
	fn narrows_by_words_and_values() {
		let mut world = world();
		narrow(&mut world, "", "Coast").xpect_eq((
			vec!["East Patch beets".into(), "Moss Bed beets".into()],
			"2 of 3".into(),
		));
		narrow(&mut world, "BEETS moss", "Coast")
			.xpect_eq((vec!["Moss Bed beets".into()], "1 of 3".into()));
		narrow(&mut world, "moss", "Valley")
			.xpect_eq((vec![], "0 of 3".into()));
		narrow(&mut world, "", "").1.xpect_eq("3 of 3");
	}
}
