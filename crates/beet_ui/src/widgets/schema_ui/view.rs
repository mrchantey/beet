//! [`DynamicView`]: the read representation of any value, generated from a
//! [`ValueSchema`].
//!
//! The read side of [`DynamicForm`]'s contract, and the same walk: a schema kind
//! picks the presentation, a struct recurses into its fields, and every leaf
//! binds one `(document, field path)` through its own [`FieldRef`], so a view
//! shows what the document holds and nothing here holds a copy of it.
//!
//! Where the form has a control per leaf, the view has a line: a scalar reads as
//! `key: value`, a struct as a titled block between rules, and a list as one
//! line per item — or, when its items are structs, as the column-aligned table
//! whose headers are the item's own fields. Reading is total where editing is
//! not: every kind renders, because a [`Value`] is already text, so the view
//! needs no [`UneditableField`] to fall back to.
//!
//! Three things are reactive, at three grains: a leaf's value through its own
//! binding, a list's rows through [`ReactiveChildren`], and the layout itself
//! through the [`SchemaRebuild`] it holds, so a committed schema edit grows the
//! table a column.
use super::field_layout::empty_note;
use super::schema_rebuild::SchemaRebuild;
use super::schema_rebuild::SchemaSource;
use super::value_rebuild::RebuildKey;
use super::value_rebuild::ValueRebuild;
use crate::prelude::*;
use beet_core::prelude::*;

/// The name a field reads under: its own label hint verbatim, else its key made
/// readable.
///
/// A view names no `required`, unlike the form's [`field_label`]: a column
/// header describes what is in the column, and whether the schema demands a
/// value is a question for whoever is filling it in.
///
/// [`field_label`]: super::field_layout::field_label
fn column_label(named: &NamedFieldSchema) -> String {
	named
		.label
		.as_ref()
		.map(|label| label.to_string())
		.unwrap_or_else(|| field_name_ext::humanize(&named.key))
}

/// Cap on nested [`ValueSchema::Struct`] recursion, the twin of
/// [`DynamicForm`]'s: a schema graph is finite by construction, so this is a
/// defensive bound, and a deeper subtree reads as its raw value.
const MAX_DEPTH: usize = 8;

/// A read-only view of the document value at `field`, laid out from `schema`:
///
/// - a scalar (`Bool`/`I64`/`U64`/`F64`/`String`/`Bytes`/`Entity`/`Enum`/..)
///   reads as a `key: value` line, the key being the field's label hint else its
///   key
/// - a `Struct` reads as its title over an open and close rule, one nested view
///   per field, each [`FieldRef`] extending this one's path. At the top level
///   the fields are the view's own rows, since the view is already the group.
/// - a `List` of structs reads as a table, one column per item field and one row
///   per item; a `List` of anything else as one value line per item. Both ride a
///   [`ReactiveChildren`] over the list field, so an appended item appears
///   without anything rebuilding the view.
/// - `Optional` reads as its inner schema, and `Reference` as the schema it
///   names, resolved against the [`SchemaRegistry`]
///
/// Editing a value is a [`DynamicForm`] over the same field.
///
/// ```rsx
/// <DynamicView schema={ValueSchema::of::<Vec<TodoItem>>()} field={FieldRef::new("items")}/>
/// ```
#[template(system)]
pub fn DynamicView(
	/// The schema of the value this view reads. Omitted, the view reads the
	/// schema the bound document declares at `field`, which is the authored
	/// form for a document loaded out of a store.
	#[prop]
	schema: Option<ValueSchema>,
	/// The document field the view reads: the path every generated leaf's own
	/// [`FieldRef`] extends. Defaults to the whole document.
	#[prop]
	field: FieldRef,
	/// Rule a table of structs fully, rather than with only horizontal row
	/// rules.
	#[prop]
	vertical_lines: bool,
	/// The registry a [`SchemaRef`] resolves against; absent until [`RecordPlugin`] has initialized it, which leaves every
	/// reference unresolved and reads its value raw.
	schemas: Option<Res<SchemaRegistry>>,
	/// The reflect fallback a keyed map's entry resolves through.
	types: Option<Res<AppTypeRegistry>>,
	def_ids: Option<Res<DefIds>>,
) -> impl Bundle {
	let types = types.as_ref().map(|types| types.read());
	let resolver = super::resolver(
		schemas.as_deref(),
		types.as_deref(),
		def_ids.as_deref(),
	);
	// the laid-out value is one generation, respawned when an edit to
	// its fields changes what this schema resolves to (a table gaining a column)
	let rows = {
		let field = field.clone();
		move |resolver: SchemaResolver, schema: &ValueSchema| {
			let cx = ViewCx {
				resolver,
				vertical_lines,
			};
			view_field(cx, schema, field.clone(), None, 0)
		}
	};
	let source = match schema {
		Some(schema) => SchemaSource::Authored(schema),
		None => SchemaSource::Record(field),
	};
	rsx! {
		<div>{SchemaRebuild::new(resolver, source, rows).holder(resolver)}</div>
	}
}

/// A record is read as it changes, by rows a list builds and a generation a
/// schema edit replaces, which its document says nothing of but this tag.
impl NeedsRuntime for DynamicView {
	fn need(&self) -> RuntimeNeed { RuntimeNeed::full(BootPolicy::Immediate) }
}

/// The recursion's carried state: the registries a reference resolves against,
/// and the chrome the author chose. `Copy`, so an arm passes it on rather than
/// threading each piece.
#[derive(Clone, Copy)]
struct ViewCx<'a> {
	resolver: SchemaResolver<'a>,
	vertical_lines: bool,
}

/// One dispatched leaf. Returns a [`Snippet`] because each arm builds a
/// differently-shaped tree, which is also what lets the struct arm recurse.
///
/// `depth` counts *struct nesting* only, exactly as [`DynamicForm`]'s walk does:
/// a reference hop or an `Optional` unwrap is the same value seen more
/// precisely, so neither consumes budget, and depth `0` stays "the view's own
/// top level".
fn view_field<'a>(
	cx: ViewCx<'a>,
	schema: &'a ValueSchema,
	field: FieldRef,
	label: Option<String>,
	depth: usize,
) -> Snippet {
	match schema {
		// null is one of the values, which an empty line already reads as
		ValueSchema::Optional(inner) => {
			view_field(cx, inner, field, label, depth)
		}
		// the registry's schema is borrowed, never copied out, whatever names
		// it: a name, a type or another document
		ValueSchema::Ref(schema_ref) => {
			match cx.resolver.lookup(schema_ref).found() {
				Some(resolved) => view_field(cx, resolved, field, label, depth),
				// still arriving, or never coming: the value still reads
				None => value_row(field, label),
			}
		}
		ValueSchema::Struct(_) if depth >= MAX_DEPTH => value_row(field, label),
		ValueSchema::Struct(schema) => {
			struct_block(cx, schema, field, label, depth)
		}
		ValueSchema::List(schema) => list_block(cx, schema, field, label),
		// every other kind is a value the document already renders as text
		_ => value_row(field, label),
	}
}

/// The scalar arm: a `key: value` line, the value bound so an outside edit
/// reflows into it. A text node carries no element, so nothing can focus or type
/// into it — the view is read-only by construction, not by convention.
fn value_row(field: FieldRef, label: Option<String>) -> Snippet {
	match label {
		Some(label) => rsx! {
			<div>{format!("{label}: ")}{field}</div>
		}
		.any_snippet(),
		None => rsx! { <div>{field}</div> }.any_snippet(),
	}
}

/// The struct arm: the title over an open and close rule, one nested view per
/// named field, each [`FieldRef`] extending this one's path and labelled by the
/// field's label hint (else its key). The view's own top level *is* the group,
/// so only a nested struct draws the chrome.
fn struct_block<'a>(
	cx: ViewCx<'a>,
	schema: &'a StructSchema,
	field: FieldRef,
	label: Option<String>,
	depth: usize,
) -> Snippet {
	let rows = schema
		.fields
		.iter()
		.map(|named| {
			let child = FieldRef {
				record: field.record.clone(),
				field_path: field.field_path.with_pushed(named.key.clone()),
				on_missing: default(),
			};
			let label = column_label(named);
			view_field(cx, &named.schema, child, Some(label), depth + 1)
		})
		.collect::<Vec<_>>();
	if depth == 0 {
		return flatten(rows);
	}
	let title = label
		.or_else(|| schema.name.as_ref().map(|name| name.to_string()))
		.unwrap_or_else(|| field.field_path.to_string());
	titled(Some(title), rsx! { <hr/>{rows}<hr/> })
}

/// The list arm: a table when the items are structs, else one value line per
/// item.
fn list_block<'a>(
	cx: ViewCx<'a>,
	schema: &'a ListSchema,
	field: FieldRef,
	label: Option<String>,
) -> Snippet {
	match resolved(cx.resolver, &schema.item) {
		Some(ValueSchema::Struct(item)) => {
			titled(label, item_table(cx, item, field))
		}
		_ => titled(label, value_list(field)),
	}
}

/// Follow `Optional`/`Reference` hops to the schema they name, `None` when a
/// reference never resolved. The two arms [`view_field`] recurses through
/// without changing what is being described.
fn resolved<'a>(
	resolver: SchemaResolver<'a>,
	schema: &'a ValueSchema,
) -> Option<&'a ValueSchema> {
	match schema {
		ValueSchema::Optional(inner) => resolved(resolver, inner),
		ValueSchema::Ref(schema_ref) => {
			resolved(resolver, resolver.lookup(schema_ref).found()?)
		}
		schema => Some(schema),
	}
}

/// A list of non-struct items: one value line per item, cloned from the
/// line's [`Prefab`], its own [`FieldRef`] empty so it reads the item itself
/// within the row's scope.
fn value_list(field: FieldRef) -> Snippet {
	rsx! {
		<div {ReactiveChildren::default().over(field)}>
			<div {Prefab}>{(Value::default(), FieldRef::default())}</div>
		</div>
	}
}

/// A list of structs: a table whose columns are the item's own fields.
///
/// The reactive binding sits on the `<tbody>` itself, so each item's row is a
/// direct child of it; [`Table`]'s slots cannot express that, which is why this
/// builds its own `<table>` rather than composing the widget.
fn item_table(cx: ViewCx<'_>, item: &StructSchema, field: FieldRef) -> Snippet {
	let columns = item
		.fields
		.iter()
		.map(|named| Column {
			key: named.key.clone(),
			label: column_label(named).into(),
		})
		.collect::<Vec<_>>();
	let headers = columns
		.iter()
		.map(|column| {
			rsx! { <th>{column.label.to_string()}</th> }.any_snippet()
		})
		.collect::<Vec<_>>();
	let mut class_set = Classes::new([classes::TABLE]);
	if cx.vertical_lines {
		class_set.insert_class(classes::TABLE_VERTICAL_BORDERS);
	}
	// the empty note is a sibling of the table rather than a row in it, so it
	// needs no colspan and cannot be mistaken for data. It rides its own
	// `ValueRebuild` keyed on emptiness alone, so it is built once per
	// transition rather than once per appended item.
	let empty = ValueRebuild::new(
		|value| match is_empty_list(value) {
			true => vec![RebuildKey::Empty],
			false => vec![],
		},
		|_resolver, _value, _key| empty_note("No items yet"),
	);
	rsx! {
		<div {Classes::new([classes::TABLE_SCROLL])}>
			<table {class_set}>
				<thead><tr>{headers}</tr></thead>
				<tbody {ReactiveChildren::default().over(field.clone())}>
					{row(&columns)}
				</tbody>
			</table>
		</div>
		<div {(field, empty)}/>
	}
}

/// Whether a value is a list with nothing in it, which is also how a field the
/// document has yet to answer reads.
fn is_empty_list(value: &Value) -> bool {
	value.as_list().map(Vec::is_empty).unwrap_or(true)
}

/// One generated column: the item field its cells bind, and the header text
/// above them.
#[derive(Clone)]
struct Column {
	/// The item field this column shows.
	key: SmolStr,
	/// The header text.
	label: SmolStr,
}

/// The row template, a [`Prefab`] `<tr>` of cells each bound to one item
/// field.
///
/// The [`ReactiveChildren`] scopes each row it clones to `items[index]`, so a
/// cell's path is relative to its own item.
fn row(columns: &[Column]) -> Snippet {
	let cells = columns
		.iter()
		.map(|column| {
			let field = FieldRef::new(FieldPath::new([column.key.clone()]));
			rsx! { <td>{(Value::default(), field)}</td> }.any_snippet()
		})
		.collect::<Vec<_>>();
	rsx! { <tr {Prefab}>{cells}</tr> }
}

/// Head `content` with the name of the field it reads, or pass it through
/// unlabelled (the view's own top level, which is already the group).
fn titled<M>(label: Option<String>, content: impl IntoSnippet<M>) -> Snippet {
	match label {
		Some(label) => rsx! {
			<div><div><strong>{label}</strong></div>{content}</div>
		}
		.any_snippet(),
		None => flatten(content),
	}
}

/// Lift rows into a [`Snippet`] with no wrapper of their own: a tag-less node is
/// transparent to both renderers, so the rows lay out as siblings of whatever
/// they land beside.
fn flatten<M>(rows: impl IntoSnippet<M>) -> Snippet {
	Snippet::from_bundle(rows.into_snippet())
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::widgets::schema_ui::test_ext;
	use beet_core::prelude::*;

	#[derive(Reflect)]
	struct TodoItem {
		label: String,
		done: bool,
	}

	#[derive(Reflect)]
	struct Settings {
		is_enabled: bool,
		retries: i64,
	}

	#[derive(Reflect)]
	struct Account {
		name: String,
		settings: Settings,
	}

	/// Build a view of `schema` over `document`, settled.
	fn build(
		schema: ValueSchema,
		field: FieldRef,
		document: Value,
	) -> (World, Entity) {
		let mut world = world_ext::ui_world();
		let root = world
			.spawn_template(rsx! {
				<div><DynamicView schema={schema} field={field}/></div>
			})
			.unwrap()
			.id();
		world.entity_mut(root).insert(Record::inline(document));
		world.update_local();
		(world, root)
	}

	/// [`build`], rendered to HTML.
	fn view(schema: ValueSchema, field: FieldRef, document: Value) -> String {
		let (mut world, root) = build(schema, field, document);
		test_ext::render_world(&mut world, root)
	}

	/// The document every scalar test reads.
	fn settings() -> Value { value!({ "is_enabled": true, "retries": 3 }) }

	/// A scalar reads as a `key: value` line, the key being the field's own name.
	#[beet_core::test]
	fn a_scalar_reads_as_a_key_value_line() {
		view(
			ValueSchema::of::<Settings>(),
			FieldRef::default(),
			settings(),
		)
		.xpect_contains("Is enabled: ")
		.xpect_contains("true")
		.xpect_contains("Retries: ")
		.xpect_contains("3");
	}

	/// The view's own top level is the group, so a top-level struct draws no
	/// title and no rules — only a nested one does.
	#[beet_core::test]
	fn the_top_level_struct_draws_no_chrome() {
		view(
			ValueSchema::of::<Settings>(),
			FieldRef::default(),
			settings(),
		)
		.xnot()
		.xpect_contains("<hr");
	}

	/// The document every nested-struct test reads.
	fn account() -> Value {
		value!({ "name": "ada", "settings": { "is_enabled": true, "retries": 3 } })
	}

	/// A nested struct reads as its title between an open and close rule, one
	/// line per field.
	#[beet_core::test]
	fn a_nested_struct_reads_as_a_titled_block() {
		view(ValueSchema::of::<Account>(), FieldRef::default(), account())
			.xpect_contains("Name: ")
			.xpect_contains("<strong>Settings</strong>")
			.xpect_contains("<hr")
			.xpect_contains("Is enabled: ");
	}

	/// Every leaf binds its own path and nothing else, the read half of the
	/// binding contract `controls::form::conformance` fences.
	#[beet_core::test]
	fn each_leaf_binds_its_own_path() {
		bindings(build(
			ValueSchema::of::<Account>(),
			FieldRef::default(),
			account(),
		))
		.xpect_eq(vec![
			("name".to_string(), "ada".to_string()),
			("settings.is_enabled".to_string(), "true".to_string()),
			("settings.retries".to_string(), "3".to_string()),
		]);
	}

	/// Every resolved binding in the world as `(path, value)`, sorted (a query
	/// iterates archetypes, not document order).
	fn bindings((mut world, _): (World, Entity)) -> Vec<(String, String)> {
		world
			.query_once::<(&ResolvedFieldPath, &Value)>()
			.into_iter()
			.map(|(resolved, value)| {
				(resolved.field_path.to_string(), value.to_string())
			})
			.collect::<Vec<_>>()
			.xtap(|bindings| bindings.sort())
	}

	/// The document every list test reads.
	fn todos() -> Value {
		value!({ "items": [
			{ "label": "buy milk", "done": false },
			{ "label": "walk dog", "done": true }
		] })
	}

	/// A list of structs reads as a table: the columns come from the item schema
	/// and the rows from the document, so nothing list-specific is authored.
	#[beet_core::test]
	fn a_struct_list_reads_as_a_table() {
		view(
			ValueSchema::of::<Vec<TodoItem>>(),
			FieldRef::new("items"),
			todos(),
		)
		.xpect_contains("<th>Label</th>")
		.xpect_contains("<th>Done</th>")
		.xpect_contains("buy milk")
		.xpect_contains("walk dog")
		.xpect_contains("true");
	}

	/// Each table cell binds its own row's field.
	#[beet_core::test]
	fn each_cell_binds_its_own_row() {
		bindings(build(
			ValueSchema::of::<Vec<TodoItem>>(),
			FieldRef::new("items"),
			todos(),
		))
		.into_iter()
		// the list field itself binds too; the cells are its leaves
		.filter(|(path, _)| path.contains('['))
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			("items.[0].done".to_string(), "false".to_string()),
			("items.[0].label".to_string(), "buy milk".to_string()),
			("items.[1].done".to_string(), "true".to_string()),
			("items.[1].label".to_string(), "walk dog".to_string()),
		]);
	}

	/// A list of scalars reads as one value line per item, not a one-column
	/// table: the table earns its columns from an item's fields, and a scalar
	/// has none.
	#[beet_core::test]
	fn a_scalar_list_reads_as_lines() {
		view(
			ValueSchema::of::<Vec<String>>(),
			FieldRef::new("tags"),
			value!({ "tags": ["red", "green"] }),
		)
		.xpect_contains("red")
		.xpect_contains("green")
		.xnot()
		.xpect_contains("<table");
	}

	/// Appending to a list appends a row: the view rides the document, so
	/// nothing has to tell it the list changed.
	#[beet_core::test]
	fn an_appended_item_appends_a_row() {
		let (mut world, root) = build(
			ValueSchema::of::<Vec<TodoItem>>(),
			FieldRef::new("items"),
			value!({ "items": [{ "label": "buy milk", "done": false }] }),
		);
		let rows = |world: &mut World| {
			world
				.query_once::<&Element>()
				.into_iter()
				.filter(|element| element.tag() == "tr")
				.count()
		};
		// the header row plus one item row
		rows(&mut world).xpect_eq(2);

		world
			.entity_mut(root)
			.get_mut::<Record>()
			.unwrap()
			.value
			.get_mut("items")
			.unwrap()
			.as_list_mut()
			.unwrap()
			.push(value!({ "label": "walk dog", "done": true }));
		world.update_local();

		rows(&mut world).xpect_eq(3);
		test_ext::render_world(&mut world, root).xpect_contains("walk dog");
	}

	/// A reference resolves against the registry and lays out the schema it
	/// names, which is what lets a seed composing
	/// a list of `com.example.todo#item` still generate a real table.
	#[beet_core::test]
	fn a_reference_resolves_through_the_registry() {
		let mut world = world_ext::ui_world();
		world.get_resource_or_init::<SchemaRegistry>().insert(
			def_id!("com.example.todo#item"),
			ValueSchema::of::<TodoItem>(),
		);
		let root = world
			.spawn_template(rsx! {
				<div>
					<DynamicView
						schema={ValueSchema::List(ListSchema {
							item: Box::new(ValueSchema::reference(def_id!("com.example.todo#item"))),
							..default()
						})}
						field={FieldRef::new("items")}
					/>
				</div>
			})
			.unwrap()
			.id();
		world.entity_mut(root).insert(Record::inline(
			value!({ "items": [{ "label": "buy milk", "done": false }] }),
		));
		world.update_local();
		test_ext::render_world(&mut world, root)
			.xpect_contains("<th>Label</th>")
			.xpect_contains("buy milk");
	}

	/// The view paints on the terminal, the surface it ships on first: a scalar
	/// line, a nested struct's rule, and its fields.
	#[beet_core::test]
	fn renders_on_the_terminal() {
		test_ext::render_charcell(
			40,
			Record::inline(account()),
			rsx! { <DynamicView schema={ValueSchema::of::<Account>()}/> },
		)
		.xpect_contains("Name: ada")
		.xpect_contains("Settings")
		.xpect_contains("─")
		.xpect_contains("Is enabled: true");
	}
}
