use beet::exports::bevy::reflect::TypeRegistration;
use beet::exports::bevy::reflect::TypeRegistry;
use beet::exports::bevy::reflect::std_traits::ReflectDefault;
use beet::prelude::*;
use serde::Serialize;

/// Prints a type's schema by the name markup writes it under, a tag or a
/// spread (`Theme`), or by its def id (`org.beet.ui#theme`): its fields, the
/// kind each holds, which are required and the default each takes, read from
/// the same reflection a scene body and beet's lexicons are
/// ([`ValueSchema`]). A name nothing registers is refused with the closest
/// one that is.
///
/// Answered in the format the request accepts ([`DataPage`]): a table piped,
/// and with `--accept=application/json` the [`TypeDescription`], the whole
/// [`ValueSchema`] among it.
///
/// ```sh
/// beet schema Theme
/// beet schema "org.beet.ui#theme" --accept=application/json
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Schema(
	/// The type, by its name in markup or its def id.
	#[param(path)]
	name: SmolStr,
	cx: ActionContext<RequestParts>,
) -> Result<DataPage<TypeDescription>> {
	let description = cx
		.world()
		.with(move |world: &mut World| {
			let def_ids = world.get_resource_or_init::<DefIds>().clone();
			let registry = world.resource::<AppTypeRegistry>().read();
			TypeDescription::find(&registry, &def_ids, &name)
		})
		.await?;
	let scene = description.scene();
	DataPage::new(&cx.caller, scene, description).await
}

/// A type as `beet schema` describes it: the name markup writes it under,
/// its def id when it is stored, its docs, a row per field and the whole
/// [`ValueSchema`].
#[derive(Debug, Clone, Serialize)]
pub struct TypeDescription {
	/// Its short type path, the tag or spread markup names it by.
	pub name: SmolStr,
	/// Its def id, `None` for a type no scene body stores, ie a template.
	pub def: Option<DefId>,
	/// Its own documentation.
	pub description: Option<SmolStr>,
	/// Each named field, in declaration order.
	pub fields: Vec<FieldDescription>,
	/// The schema the rows are read from.
	pub schema: ValueSchema,
}

/// One field of a [`TypeDescription`].
#[derive(Debug, Clone, Serialize)]
pub struct FieldDescription {
	/// The key a document writes it under.
	pub key: SmolStr,
	/// What it holds, in an author's words ([`ValueSchema::describe`]).
	pub kind: SmolStr,
	/// Whether a document must write it.
	pub required: bool,
	/// The value it takes when unwritten, where the type has a default.
	pub default: Option<Value>,
	/// What it means.
	pub description: Option<SmolStr>,
}

impl TypeDescription {
	/// The type `name` names in `registry`: a def id through `def_ids`, else
	/// a component's, resource's or template's short type path.
	///
	/// ## Errors
	/// Errors with a `404` naming the closest registered name when nothing
	/// registered is named `name`.
	fn find(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		name: &str,
	) -> Result<Self> {
		let registration = def_ids
			.resolve_key(registry, name)?
			.or_else(|| ReflectTemplate::registration_named(registry, name))
			.ok_or_else(|| Self::not_found(registry, def_ids, name))?;
		Self::of(registry, def_ids, registration).xok()
	}

	/// The description of `registration`, a template by its props.
	fn of(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		registration: &TypeRegistration,
	) -> Self {
		let info = registration.type_info();
		let schema = registration
			.data::<ReflectTemplateSchema>()
			.map(|template| template.schema.clone())
			.unwrap_or_else(|| ValueSchema::from_type_info(info));
		// a field's default is the type's default's field
		let defaults = registration
			.data::<ReflectDefault>()
			.and_then(|default| {
				reflect_value_ext::reflect_to_value(
					default.default().as_partial_reflect(),
					registry,
				)
			})
			.and_then(|value| value.as_map().ok().cloned());
		let fields = match &schema {
			ValueSchema::Struct(schema) => schema
				.fields
				.iter()
				.map(|field| FieldDescription {
					key: field.key.clone(),
					kind: field.schema.describe(),
					required: field.required,
					default: defaults
						.as_ref()
						.and_then(|defaults| defaults.get(&field.key).ok())
						.cloned(),
					description: field
						.description
						.as_deref()
						.map(|docs| str_ext::doc_comment(docs).into()),
				})
				.collect(),
			_ => Vec::new(),
		};
		Self {
			name: info.type_path_table().short_path().into(),
			def: def_ids.of(registry, registration.type_id()).ok(),
			description: info
				.docs()
				.map(|docs| str_ext::doc_comment(docs).into()),
			fields,
			schema,
		}
	}

	/// The refusal of `name`: a `404` naming the closest component,
	/// resource, template or def id registered.
	fn not_found(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		name: &str,
	) -> BevyError {
		let defs = def_ids.all(registry).unwrap_or_default();
		let names = registry
			.iter()
			.filter(|registration| {
				registration.data::<ReflectComponent>().is_some()
					|| registration.data::<ReflectResource>().is_some()
					|| registration.data::<ReflectTemplate>().is_some()
			})
			.map(|registration| {
				registration.type_info().type_path_table().short_path()
			})
			.chain(defs.iter().map(DefId::as_str));
		let message = match str_ext::closest(name, names) {
			Some(closest) => {
				format!("no type is named `{name}`, did you mean `{closest}`?")
			}
			None => format!("no type is named `{name}`"),
		};
		HttpError::new(StatusCode::NOT_FOUND, message).into()
	}

	/// The description as a person reads it: the name, the def id and docs,
	/// then a row per field.
	fn scene(&self) -> impl Bundle + use<> {
		let heading = self.name.to_string();
		let def = self
			.def
			.as_ref()
			.map(|def| rsx! { <p>"def id "<code>{def.to_string()}</code></p> });
		let description = self
			.description
			.clone()
			.map(|docs| rsx! { <p>{docs.to_string()}</p> });
		let rows = self
			.fields
			.iter()
			.map(|field| {
				let default = field
					.default
					.as_ref()
					.map(Value::to_json_string)
					.unwrap_or_default();
				let required = match field.required {
					true => "required",
					false => "optional",
				};
				rsx! {
					<tr>
						<td>{field.key.to_string()}</td>
						<td>{field.kind.to_string()}</td>
						<td>{required}</td>
						<td>{default}</td>
						<td>{field.description.clone().unwrap_or_default().to_string()}</td>
					</tr>
				}
			})
			.collect::<Vec<_>>();
		rsx! {
			<>
				<h1>{heading}</h1>
				{def}
				{description}
				<table>
					<thead><tr><th>"field"</th><th>"kind"</th><th>"required"</th><th>"default"</th><th>"description"</th></tr></thead>
					<tbody>{rows}</tbody>
				</table>
			</>
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// `schema <name>` answered as `accept`.
	async fn run(name: &str, accept: MediaType) -> Response {
		let mut world = crate::commands::render_world();
		let host = world
			.spawn((Router, children![route::new("schema", Schema)]))
			.id();
		world
			.entity_mut(host)
			.call::<Request, Response>(
				Request::from_cli_args(CliArgs::parse(&format!(
					"schema {name}"
				)))
				.with_header::<header::Accept>(vec![accept]),
			)
			.await
			.unwrap()
	}

	/// A tag's schema lists its fields, by name and by def id alike.
	#[beet::test]
	async fn lists_a_types_fields() {
		run("Theme", MediaType::Markdown)
			.await
			.unwrap_str()
			.await
			.xpect_contains("color")
			.xpect_contains("secondary");
		let json = run("Theme", MediaType::Json).await.unwrap_str().await;
		let described = Value::parse_json(&json).unwrap();
		let def = described.as_map().unwrap().get("def").unwrap().clone();
		run(def.as_str().unwrap(), MediaType::Json)
			.await
			.unwrap_str()
			.await
			.xpect_eq(json);
	}

	/// A misspelt name is refused with the closest registered one.
	#[beet::test]
	async fn suggests_the_closest_name() {
		let response = run("Thmee", MediaType::Markdown).await;
		response.status().xpect_eq(StatusCode::NOT_FOUND);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("did you mean `Theme`?");
	}
}
