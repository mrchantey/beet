//! [`Collection`]: named state a package declares in its entry, hoisted as
//! [`Collections`] onto its scene, branch, package and release records.
use super::field_fold::FieldFold;
use crate::prelude::*;
use alloc::collections::BTreeMap;

/// A collection the package declares, in its entry and nowhere else: a
/// record of it is addressed by the collection and a record key alone,
/// `org.beet.beetmania.todo/3lf2kq7abcd2x`, so any scene reaches the same record
/// by naming the same two things. Its field children are the record's
/// schema, a struct of named fields, and a record is bound with
/// `{Record{id:"org.beet.beetmania.todo/self"}}` and its fields with
/// `$record:field`, or the collection listed with `bx:for`, each row its own
/// record.
///
/// ```html
/// <Collection name="org.beet.beetmania.todo" key="tid" seed="seeds/todos.json">
/// 	<StringField name="title"/>
/// 	<BoolField name="done"/>
/// </Collection>
/// <Collection name="org.beet.beetmania.visits" owner="package" read="anyone">
/// 	<CounterField name="count" increment="anyone"/>
/// </Collection>
/// <Collection name="app.bsky.actor.profile" from="public"/>
/// <Collection name="org.beet.profile" from="home" permissions=["space:org.beet.space.home?collection=org.beet.profile&action=read&action=update"]/>
/// ```
///
/// - `name` is under the package's authority, the handle of its
///   `<AtprotoAccount/>` reversed, unless `from` is given.
/// - `owner` is `user` by default, each user keeping their own records, or
///   `package`, one shared copy its server writes.
/// - `from`, `home` or `public`, names a collection of the user's another
///   package or app defined, its fields read from its published lexicon, so
///   it takes no field children. The package reads or writes it only as the
///   user's [`AuthorizationRecord`] allows, the user prompted at first use,
///   a public record read by anyone.
/// - `kept`, `space` by default or `runtime`, is where each user's records of
///   it have their one true copy ([`RecordsKept`]): their space on their PDS,
///   where another program reads them, or their package's runtime, for rows
///   that only make sense together or arrive faster than a PDS takes them. The
///   same page works over either.
/// - `permissions`, on a `from` collection alone, the [`Permission`]s it
///   requests of the user, atproto permission strings naming the
///   collection: a home collection requests `read` where it names none.
/// - A collection named for a registered component type's def id, ie
///   `org.beet.ui.theme` for [`Theme`](https://docs.rs/beet_ui), takes the
///   type's fields where it declares none, defaulting as the type does, each
///   record one of the type's values, ie a user's named palettes:
///   `<Collection name="org.beet.ui.theme"/>`.
/// - `fields` names a document of the package whose own fields are the
///   record's ([`DocumentSchema`]), so a shape a page edits is written once:
///   `<Collection name="org.beet.beetmania.logo" key="tid" fields="design/Logo.bsx"/>`.
///   It takes no field children and no `from`, and the compile fills the
///   declaration's fields from the document as it hoists [`Collections`],
///   refusing a document whose value is no object, since a record holds
///   named fields. Each is granted what `set` says, or what it writes itself
///   there ([`DocumentGrants`]).
///   Each choice of words and each number says what an entry leaving it out
///   holds, `required` or a `default`
///   ([`CollectionDecl::check_answered`]).
/// - `key` is the lexicon's record key kind, `any` by default, `tid` or
///   `literal:self`.
/// - `seed` is a file of the package holding the collection's first records
///   ([`CollectionDecl::seed`]).
/// - A record reads its fields' defaults under what is stored, checked as it
///   is read and never rewritten by a read, a value they refuse failing the
///   whole record ([`RecordFailure`]); the fields change only by a release,
///   which refuses a change stranding stored records or the readers of its
///   lexicon ([`ValueSchema::record_breaks_from`]), and a package served from
///   its source files has no release, so its server says what a change left
///   behind (`EntriesLeft`).
/// - `read`, `create`, `delete` and `set` grant the collection's verbs, and a
///   field's `set` or a [`CounterField`]'s `increment` and `decrement` its
///   own, each a comma separated list of [`Grantee`]s; a verb nobody grants
///   is `nobody`'s, and a `user` collection takes none. `role:moderator`
///   grants whoever holds that role in the package's account, a group's own
///   roles ([`RoleRecord`]) and a person's `admin` and `member`, so
///   `delete="author, role:moderator"` lets a moderator delete what another
///   wrote.
/// - `labels` names another collection the package keeps itself, whose rows
///   its moderators label in this one ([`LabelRow`]), declaring who may as
///   its `create` and `delete` and nothing more:
///   `<Collection name="org.beet.beetmania.messageLabel" labels="org.beet.beetmania.message" create="role:moderator" delete="role:moderator"/>`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, SceneMeta)]
pub struct Collection {
	/// The collection name.
	pub name: SmolStr,
	/// Whose records they are.
	#[reflect(default)]
	pub owner: Owner,
	/// Where a collection another package or app defined lives.
	pub from: Option<CollectionSource>,
	/// Where each user's records of it have their one true copy.
	#[reflect(default)]
	pub kept: RecordsKept,
	/// The record key kind, `any` where unwritten.
	pub key: Option<SmolStr>,
	/// A file of the package holding the first records.
	pub seed: Option<DocPath>,
	/// A document of the package whose fields are the record's.
	pub fields: Option<DocPath>,
	/// Who may read its records.
	pub read: Option<SmolStr>,
	/// Who may create one.
	pub create: Option<SmolStr>,
	/// Who may delete one.
	pub delete: Option<SmolStr>,
	/// Who may set a field, each field's own `set` where it writes one.
	pub set: Option<SmolStr>,
	/// The permissions a `from` collection requests of the user.
	pub permissions: Vec<Permission>,
	/// The collection of the package's whose rows its records label.
	pub labels: Option<SmolStr>,
}

impl SceneMeta for Collection {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		if cx.is_held() {
			return Err(cx.error(
				"a `<Collection>` is declared in the entry, never in a \
				 `<template>`",
			));
		}
		let declared = cx.get::<Self>()?.clone();
		let component =
			match (&declared.from, &declared.fields, &declared.labels) {
				(None, None, None) => Nsid::parse(&declared.name)
					.ok()
					.map(|name| Self::component_fields(cx.world, &name))
					.transpose()?
					.flatten(),
				_ => None,
			};
		let decl = Self::decl(cx, declared, component)?;
		Collections::hoist(cx, decl)
	}
}

impl Collection {
	/// The declaration `declared` hoists as, its fields folded from the
	/// entity being applied, else `component`'s, the fields of the component
	/// type whose collection it names.
	fn decl(
		cx: &SceneMetaContext,
		declared: Collection,
		component: Option<ValueSchema>,
	) -> Result<CollectionDecl> {
		let error = |message: String| cx.error(message);
		let name = Nsid::parse(&declared.name).map_err(|err| {
			error(format!("the collection name `{}` {err}", declared.name))
		})?;
		if let Some(subject) = &declared.labels {
			return Self::label_decl(cx, &declared, name, subject);
		}
		let key = declared
			.key
			.as_deref()
			.map(RecordKeyKind::parse)
			.transpose()
			.map_err(|err| error(err.to_string()))?
			.unwrap_or_default();
		let fields = FieldFold::collection(cx, cx.entity)?;
		let is_component = component.is_some();
		let fields = match (fields, component) {
			(Some(_), Some(_)) => {
				return Err(error(format!(
					"the collection `{name}` is a component type's, its \
					 fields the type's own, so it declares none"
				)));
			}
			(fields, component) => fields.or(component),
		};
		match (&declared.from, &declared.fields, &fields) {
			(Some(from), _, Some(_)) => {
				return Err(error(format!(
					"the collection `{name}` is `from=\"{from}\"`, its fields \
					 its published lexicon's, so it declares none"
				)));
			}
			(Some(from), Some(_), None) => {
				return Err(error(format!(
					"the collection `{name}` is `from=\"{from}\"`, its fields \
					 its published lexicon's, so it takes no `fields`"
				)));
			}
			(None, Some(document), Some(_)) => {
				return Err(error(format!(
					"the collection `{name}` takes its fields from \
					 `{document}`, so it declares none of its own"
				)));
			}
			(None, None, None) => {
				return Err(error(format!(
					"the collection `{name}` declares no fields: add field \
					 children, `fields` naming a document, `from` for one \
					 another package defined, or name a registered \
					 component type's collection"
				)));
			}
			_ => {}
		}
		if declared.seed.is_some() && declared.from.is_some() {
			return Err(error(format!(
				"the collection `{name}` is another's, and seeds nothing"
			)));
		}
		if declared.kept == RecordsKept::Runtime {
			let whose = match (&declared.from, declared.owner) {
				(Some(from), _) => {
					Some(format!("kept in {}", from.described()))
				}
				(None, Owner::Package) => {
					Some("kept in the package's own tables".to_string())
				}
				(None, Owner::User) => None,
			};
			if let Some(whose) = whose {
				return Err(error(format!(
					"the collection `{name}` is {whose}, so it takes no \
					 `kept`, which says where each user's own records are"
				)));
			}
		}
		let permissions = Self::permissions(&declared, &name).map_err(error)?;
		let mut grants = Grants::declared(cx, &declared)?;
		if declared.owner == Owner::User && !grants.is_empty() {
			return Err(error(match declared.from {
				Some(_) => format!(
					"the collection `{name}` is its user's, who authorizes \
					 the package's `permissions`, so it takes no grant"
				),
				None => format!(
					"the collection `{name}` is its user's, who holds every \
					 verb with no one else's data touched, so it takes no \
					 grant"
				),
			}));
		}
		let mut grants = grants.closed();
		if declared.fields.is_none()
			&& grants.fields.is_empty()
			&& let Some(component) = &fields
		{
			grants.fill_fields(component, &default());
		}
		CollectionDecl {
			name,
			owner: declared.owner,
			from: declared.from,
			kept: declared.kept,
			permissions,
			key,
			grants,
			fields,
			fields_document: declared.fields,
			seed: declared.seed,
			typed: false,
			component: is_component,
			labels: None,
		}
		.xok()
	}

	/// The declaration of `name`, whose records label the rows of `subject`:
	/// the package's own and [`LabelRow`]s, `read` the subject's once
	/// [filled](Collections::fill_labels).
	fn label_decl(
		cx: &SceneMetaContext,
		declared: &Collection,
		name: Nsid,
		subject: &str,
	) -> Result<CollectionDecl> {
		let subject = Nsid::parse(subject).map_err(|err| {
			cx.error(format!("`{name}` labels `{subject}`, which {err}"))
		})?;
		let written = [
			("from", declared.from.is_some()),
			("key", declared.key.is_some()),
			("seed", declared.seed.is_some()),
			("read", declared.read.is_some()),
			("set", declared.set.is_some()),
			("permissions", !declared.permissions.is_empty()),
			(
				"fields",
				declared.fields.is_some()
					|| FieldFold::collection(cx, cx.entity)?.is_some(),
			),
		];
		if let Some((written, _)) = written.iter().find(|(_, is)| *is) {
			return Err(cx.error(format!(
				"the collection `{name}` labels `{subject}`, so declares no \
				 `{written}`: a label is read by whoever reads what it \
				 labels, and holds what every label does"
			)));
		}
		let grants = Grants::declared(cx, declared)?.closed();
		CollectionDecl::labeling(name, subject)
			.with_grant(RecordVerb::Create, grants.create)
			.with_grant(RecordVerb::Delete, grants.delete)
			.xok()
	}

	/// The fields of the registered component type whose collection is
	/// `name`, ie `Theme`'s for `org.beet.ui.theme`, so a record of it is one
	/// of the type's values, `None` where no component type is stored in it.
	///
	/// ## Errors
	/// Errors when the registry is malformed, a type's def id no def id.
	fn component_fields(
		world: &mut World,
		name: &Nsid,
	) -> Result<Option<ValueSchema>> {
		let def_ids = DefIds::of_world(world);
		let registry = world.resource::<AppTypeRegistry>().read();
		for registration in registry.iter().filter(|registration| {
			registration.data::<ReflectComponent>().is_some()
		}) {
			if def_ids
				.def_of(registration)?
				.is_some_and(|def| def.collection() == *name)
			{
				let mut schema =
					ValueSchema::from_type_info(registration.type_info());
				Self::default_fields(&mut schema, registration, &registry);
				return Some(schema).xok();
			}
		}
		None.xok()
	}

	/// Give each field of a component type's `schema` the type's own default,
	/// ie a theme's `scheme`, where the schema alone would zero it.
	fn default_fields(
		schema: &mut ValueSchema,
		registration: &bevy::reflect::TypeRegistration,
		registry: &bevy::reflect::TypeRegistry,
	) {
		use bevy::reflect::std_traits::ReflectDefault;
		let ValueSchema::Struct(fields) = schema else {
			return;
		};
		let Some(Value::Map(default)) =
			registration.data::<ReflectDefault>().and_then(|default| {
				reflect_value_ext::reflect_to_value(
					default.default().as_partial_reflect(),
					registry,
				)
			})
		else {
			return;
		};
		for field in &mut fields.fields {
			if let Ok(value) = default.get(&field.key) {
				field.on_missing = Some(OnMissing::Default(value.clone()));
			}
		}
	}

	/// The permissions `declared` requests of its user, `read` of a home
	/// collection where it names none, empty for a collection of the
	/// package's own.
	fn permissions(
		declared: &Collection,
		name: &Nsid,
	) -> Result<Vec<Permission>, String> {
		let Some(from) = declared.from else {
			return match declared.permissions.is_empty() {
				true => Ok(Vec::new()),
				false => Err(format!(
					"the collection `{name}` is the package's own, and \
					 requests no `permissions`: they are for one `from` the \
					 user's home or public repo"
				)),
			};
		};
		if declared.owner == Owner::Package {
			return Err(format!(
				"the collection `{name}` is `from=\"{from}\"`, the user's, so \
				 it is never `owner=\"package\"`"
			));
		}
		if *name == AuthorizationRecord::COLLECTION {
			return Err(format!(
				"the collection `{name}` holds the user's authorizations, \
				 written by the user alone and never requested"
			));
		}
		for permission in &declared.permissions {
			if permission.collection() != *name || permission.source() != from {
				return Err(format!(
					"the permission `{permission}` is not for `{name}` in {}: \
					 each names its collection where it lives, ie `{}`",
					from.described(),
					Permission::new(name, from, &PermissionAction::ALL)
						.map(|permission| permission.to_string())
						.unwrap_or_default()
				));
			}
		}
		match (from, declared.permissions.is_empty()) {
			(CollectionSource::Home, true) => vec![
				Permission::new(name, from, &[PermissionAction::Read])
					.map_err(|err| err.to_string())?,
			],
			_ => declared.permissions.clone(),
		}
		.xok()
	}
}

/// `org.beet.core#collections`, the collections a package declares, hoisted
/// from its entry onto the branch and package records and frozen in each
/// release, so what a package can ever read or write is known from its
/// record before any of its code runs. Every table the package keeps is one:
/// a `<Collection>` of its markup, or a typed row table a component of it
/// keeps, declared by its type ([`CollectionDecl::table`]) and hoisted by
/// that component ([`hoist`](Self::hoist)).
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct Collections(pub Vec<CollectionDecl>);

impl Collections {
	/// The declaration of `name`.
	pub fn get(&self, name: &Nsid) -> Option<&CollectionDecl> {
		self.0.iter().find(|decl| decl.name == *name)
	}

	/// Whether the package keeps the list of its members itself
	/// ([`PackageMember`]), so nobody is one by being in its space.
	pub fn list_members(&self) -> bool {
		self.get(&PackageMember::COLLECTION)
			.is_some_and(CollectionDecl::is_package_kept)
	}

	/// The collection whose records label the rows of `subject`.
	pub fn labels_of(&self, subject: &Nsid) -> Option<&CollectionDecl> {
		self.0
			.iter()
			.find(|decl| decl.labels.as_ref() == Some(subject))
	}

	/// Give each collection of labels its subject's `read`, so a label is
	/// read by exactly who reads the row it is of.
	///
	/// ## Errors
	/// Errors where one labels a collection the package does not declare or
	/// does not keep itself, or that holds labels, and where two label one.
	pub fn fill_labels(&mut self) -> Result {
		for index in 0..self.0.len() {
			let Some(subject) = self.0[index].labels.clone() else {
				continue;
			};
			let name = &self.0[index].name;
			if let Some(other) =
				self.labels_of(&subject).filter(|decl| decl.name != *name)
			{
				bevybail!(
					"the collections `{}` and `{name}` both label `{subject}`, \
					 which one alone does",
					other.name
				);
			}
			let read = match self.get(&subject) {
				None => bevybail!(
					"the collection `{name}` labels `{subject}`, which the \
					 package does not declare"
				),
				Some(decl) if !decl.is_package_kept() => bevybail!(
					"the collection `{name}` labels `{subject}`, whose \
					 records are its user's: a package labels what it keeps \
					 itself, and what a member wrote in its space is labeled \
					 there"
				),
				Some(decl) if decl.labels.is_some() => bevybail!(
					"the collection `{name}` labels `{subject}`, which holds \
					 labels itself"
				),
				Some(decl) => decl.grants.read.clone(),
			};
			self.0[index].grants.read = read;
		}
		OK
	}

	/// The collections whose records, each user's own, the package's runtime
	/// keeps ([`CollectionDecl::is_runtime_kept`]).
	pub fn runtime_kept(&self) -> Self {
		self.0
			.iter()
			.filter(|decl| decl.is_runtime_kept())
			.cloned()
			.collect::<Vec<_>>()
			.xmap(Self)
	}

	/// Add `decl`, a typed declaration equal to one held already adding
	/// nothing, so every component keeping one typed row table hoists it
	/// alike.
	///
	/// ## Errors
	/// Errors when another declaration holds its name, or the markup
	/// declares one name twice.
	pub fn declare(&mut self, decl: CollectionDecl) -> Result {
		match self.get(&decl.name) {
			None => {
				self.0.push(decl);
				OK
			}
			Some(held) if held.typed && *held == decl => OK,
			Some(_) => {
				bevybail!("the collection `{}` is declared twice", decl.name)
			}
		}
	}

	/// Hoist `decl` onto the scene being compiled, an error placed at the
	/// entity applying it.
	///
	/// ## Errors
	/// Errors when another declaration holds its name.
	pub fn hoist(cx: &mut SceneMetaContext, decl: CollectionDecl) -> Result {
		let name = decl.name.clone();
		match cx.meta_mut::<Self>().declare(decl) {
			Ok(()) => OK,
			Err(_) => Err(
				cx.error(format!("the collection `{name}` is declared twice"))
			),
		}
	}

	/// Each lexicon the package publishes: one per declared collection,
	/// generated from its fields, and each shape of `schema_defs` a document
	/// of the package declares, under its own def id. Those another package, a
	/// crate's typed row table or a component type defined are left to their
	/// own publisher.
	///
	/// ## Errors
	/// Errors when a field has no lexicon form.
	pub fn lexicons(&self, schema_defs: &SchemaDefs) -> Result<LexiconSet> {
		let mut set = LexiconSet::default();
		for (def, schema) in schema_defs.offered() {
			set.insert_value_schema(def, schema)?;
		}
		for decl in self.0.iter().filter(|decl| decl.is_package_defined()) {
			decl.insert_lexicon(&mut set)?;
		}
		// a def a field refers to by its id is its own publisher's
		set.retain(|id| {
			self.0.iter().any(|decl| decl.name == *id)
				|| schema_defs.offered().any(|(def, _)| def.lexicon() == *id)
		})
		.xok()
	}
}

/// One declared collection, as its package record holds it.
#[derive(Debug, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct CollectionDecl {
	/// The collection name, never a fragment.
	pub name: Nsid,
	/// Whose its records are.
	pub owner: Owner,
	/// Where a collection another package or app defined lives.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub from: Option<CollectionSource>,
	/// Where each user's records of it have their one true copy.
	#[serde(default, skip_serializing_if = "RecordsKept::is_space")]
	#[reflect(@OnMissing::Zero)]
	pub kept: RecordsKept,
	/// The permissions a `from` collection requests of its user, what their
	/// [`AuthorizationRecord`] must allow before the package reads or writes
	/// it: empty for the package's own, and for a public collection it only
	/// reads.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(@OnMissing::Zero)]
	pub permissions: Vec<Permission>,
	/// The record key kind.
	pub key: RecordKeyKind,
	/// Who holds each verb, which the package's server checks each change
	/// of a record against.
	pub grants: Grants,
	/// The record's schema, `None` where `from` names its lexicon.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub fields: Option<ValueSchema>,
	/// The document whose fields are the record's, which the compile reads
	/// into [`fields`](Self::fields).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub fields_document: Option<DocPath>,
	/// A file of the package holding the collection's first records, a map
	/// of record key to record, each checked against the fields at compile:
	/// read through while a layer holds no record of the collection and no
	/// mark that it was seeded, copied with the mark on the first write in
	/// one apply, and never read there again.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub seed: Option<DocPath>,
	/// Declared by a typed row table rather than the entry
	/// ([`table`](Self::table)): its name and fields its row type's, defined
	/// by the crate declaring the type, so the package's authority bounds
	/// neither and its lexicon is that crate's to publish.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	#[reflect(@OnMissing::Zero)]
	pub typed: bool,
	/// Declared by the entry for a registered component type, ie
	/// `org.beet.ui.theme`: its name and fields are the type's, so as with
	/// [`typed`](Self::typed) the package's authority bounds neither and its
	/// lexicon is the defining crate's to publish.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	#[reflect(@OnMissing::Zero)]
	pub component: bool,
	/// The collection whose rows its records label, each a [`LabelRow`],
	/// `None` for any other.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub labels: Option<Nsid>,
}

impl CollectionDecl {
	/// Whether the package itself names the collection and its fields, rather
	/// than another package, a typed row table's crate or a component type's,
	/// so its name is under the package's authority and its lexicon the
	/// package's to publish.
	pub fn is_package_defined(&self) -> bool {
		self.from.is_none() && !self.typed && !self.component
	}

	/// Whether the package keeps the collection's records itself, so each
	/// verb on one is held by who its grants admit, never a user's own.
	pub fn is_package_kept(&self) -> bool {
		self.owner == Owner::Package && self.from.is_none()
	}

	/// Whether each user's records of it are kept by the package's runtime
	/// rather than in their space ([`RecordsKept::Runtime`]).
	pub fn is_runtime_kept(&self) -> bool {
		self.kept == RecordsKept::Runtime
			&& self.owner == Owner::User
			&& self.from.is_none()
	}

	/// The collection a typed row table is, its rows the package's own: every
	/// verb held by the package's own process alone until
	/// [`with_grant`](Self::with_grant) extends one, and each top level field
	/// of `fields` set by whoever holds the collection's `set`.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let decl = CollectionDecl::table(
	/// 	nsid!("org.beet.test.score"),
	/// 	RecordKeyKind::Tid,
	/// 	ValueSchema::of::<Provenance>(),
	/// )
	/// .with_grant(RecordVerb::Create, [Grantee::Action(fwd_path!("scores/submit"))]);
	/// decl.grants.create.xpect_eq(vec![Grantee::Action(fwd_path!("scores/submit"))]);
	/// decl.grants.delete.xpect_eq(vec![Grantee::Nobody]);
	/// ```
	pub fn table(name: Nsid, key: RecordKeyKind, fields: ValueSchema) -> Self {
		let nobody = || vec![Grantee::Nobody];
		let field_grants = match &fields {
			ValueSchema::Struct(schema) => schema
				.fields
				.iter()
				.map(|field| {
					(field.key.clone(), FieldGrants {
						set: Some(nobody()),
						..default()
					})
				})
				.collect(),
			_ => default(),
		};
		Self {
			name,
			owner: Owner::Package,
			from: None,
			kept: RecordsKept::Space,
			permissions: Vec::new(),
			key,
			grants: Grants {
				read: nobody(),
				create: nobody(),
				delete: nobody(),
				set: None,
				fields: field_grants,
			},
			fields: Some(fields),
			fields_document: None,
			seed: None,
			typed: true,
			component: false,
			labels: None,
		}
	}

	/// The collection `name` of the package's own whose records, each a
	/// [`LabelRow`], label the rows of `subject`: every verb held by the
	/// package's own process alone until [`with_grant`](Self::with_grant)
	/// extends one, `read` as its subject's is read
	/// ([`Collections::fill_labels`]).
	pub fn labeling(name: Nsid, subject: Nsid) -> Self {
		Self {
			typed: false,
			labels: Some(subject),
			..Self::table(name, RecordKeyKind::Any, LabelRow::fields())
		}
	}

	/// Grant `verb` to `grantees` in place of the package's own process
	/// alone, a field verb on every field taking it.
	pub fn with_grant(
		mut self,
		verb: RecordVerb,
		grantees: impl IntoIterator<Item = Grantee>,
	) -> Self {
		let grantees = grantees.into_iter().collect::<Vec<_>>();
		match verb {
			RecordVerb::Read => self.grants.read = grantees,
			RecordVerb::Create => self.grants.create = grantees,
			RecordVerb::Delete => self.grants.delete = grantees,
			RecordVerb::Set | RecordVerb::Increment | RecordVerb::Decrement => {
				for field in self.grants.fields.values_mut() {
					let held = match verb {
						RecordVerb::Set => &mut field.set,
						RecordVerb::Increment => &mut field.increment,
						_ => &mut field.decrement,
					};
					if let Some(held) = held {
						*held = grantees.clone();
					}
				}
			}
		}
		self
	}

	/// Declare this collection's lexicon in `set`, generated from its
	/// fields, nothing where another defined them.
	///
	/// ## Errors
	/// Errors when a field has no lexicon form.
	pub fn insert_lexicon(&self, set: &mut LexiconSet) -> Result {
		match &self.fields {
			Some(fields) => {
				set.insert_collection(&self.name, &self.key.to_string(), fields)
			}
			None => OK,
		}
	}

	/// The value a record of it holds before anything is written, each
	/// field's default, `None` for a collection another defined until its
	/// lexicon is read.
	pub fn default_value(&self) -> Option<Value> {
		self.fields.as_ref().map(ValueSchema::default_value)
	}

	/// `stored` with each field it omits holding its default, so a record
	/// written before a field was declared reads as one written since. One of a
	/// Rust type's, or whose fields are unread, is as it was stored.
	pub fn complete(&self, stored: Value) -> Value {
		match self.default_value().filter(|_| !self.typed) {
			Some(mut value) => {
				value.merge(stored);
				value
			}
			None => stored,
		}
	}

	/// Refuse a created `value` omitting one of the `fields` a record of it
	/// requires, a group's own among them: a required field is never stored as
	/// its kind's zero.
	///
	/// ## Errors
	/// Errors naming the field.
	pub fn check_required(
		&self,
		fields: &ValueSchema,
		value: &Value,
	) -> Result {
		let ValueSchema::Struct(fields) = fields else {
			return OK;
		};
		match Self::omitted(fields, Some(value), "") {
			Some(field) => bevybail!(
				"a record of `{}` is created without its required field \
				 `{field}`",
				self.name,
			),
			None => OK,
		}
	}

	/// The first field of `schema` that is required and not in `value`, its
	/// path below `prefix`.
	fn omitted(
		schema: &StructSchema,
		value: Option<&Value>,
		prefix: &str,
	) -> Option<SmolStr> {
		schema.fields.iter().find_map(|field| {
			let path = Self::below(prefix, &field.key);
			match value.and_then(|value| value.get(&field.key)) {
				None if field.required => Some(path),
				held => Self::group(&field.schema)
					.and_then(|group| Self::omitted(group, held, &path)),
			}
		})
	}

	/// The fields of `schema` where it is a group, an object naming no type
	/// and no document, whose own answer for what they leave out.
	fn group(schema: &ValueSchema) -> Option<&StructSchema> {
		match schema {
			ValueSchema::Struct(schema) if schema.name.is_none() => {
				Some(schema)
			}
			_ => None,
		}
	}

	/// The path of the field `key` below `prefix`.
	fn below(prefix: &str, key: &str) -> SmolStr {
		match prefix {
			"" => key.into(),
			prefix => format!("{prefix}.{key}").into(),
		}
	}

	/// Refuse a choice of words or a number of the collection's `fields`
	/// that says nothing of a record leaving it out, which would be saved as
	/// the first word or 0 and read as an answer somebody gave. Any other
	/// kind's zero, ie no text, reads as no answer, and a counter's 0 is one.
	///
	/// ## Errors
	/// Errors naming the field and what to write.
	pub fn check_answered(&self, fields: &ValueSchema) -> Result {
		let ValueSchema::Struct(fields) = fields else {
			return OK;
		};
		let Some((field, schema)) = self.unanswered(fields, "") else {
			return OK;
		};
		let (saved, example) = match &schema {
			ValueSchema::Enum(words) => {
				let word = words
					.variants
					.first()
					.map(|variant| variant.name.clone())
					.unwrap_or_default();
				(format!("its first word, `{word}`"), format!("\"{word}\""))
			}
			schema => {
				let zero = schema.default_value();
				(format!("`{zero}`"), zero.to_string())
			}
		};
		bevybail!(
			"the field `{field}` of the collection `{}` doesn't say what an \
			 entry holds where nobody fills it in, which would be saved as \
			 {saved} and read as their answer. Write `required` on it, so an \
			 entry without it is refused, or the value to save as its \
			 `default`, ie `default={example}`",
			self.name
		)
	}

	/// The first field of `schema` [`check_answered`](Self::check_answered)
	/// refuses, its path below `prefix`.
	fn unanswered(
		&self,
		schema: &StructSchema,
		prefix: &str,
	) -> Option<(SmolStr, ValueSchema)> {
		schema
			.fields
			.iter()
			.filter(|field| !field.required && !field.has_default())
			.find_map(|field| {
				let path = Self::below(prefix, &field.key);
				match &field.schema {
					ValueSchema::Enum(_)
					| ValueSchema::I64(_)
					| ValueSchema::U64(_)
					| ValueSchema::F64(_) => {
						let counts =
							self.grants.fields.get(&path).is_some_and(
								|grants| grants.increment.is_some(),
							);
						(!counts).then(|| (path, field.schema.clone()))
					}
					schema => Self::group(schema)
						.and_then(|group| self.unanswered(group, &path)),
				}
			})
	}

	/// The key a created record takes: `self` where the kind is literal,
	/// else a TID minted on the device.
	#[cfg(feature = "rand")]
	pub fn mint_key(&self) -> Rkey {
		match &self.key {
			RecordKeyKind::Literal(key) => key.clone(),
			RecordKeyKind::Any | RecordKeyKind::Tid => Tid::now().into(),
		}
	}

	/// Refuse `key` where the collection's key kind does not admit it.
	///
	/// ## Errors
	/// Errors naming the kind.
	pub fn check_key(&self, key: &Rkey) -> Result {
		let admitted = match &self.key {
			RecordKeyKind::Any => true,
			RecordKeyKind::Tid => Tid::parse(key.as_str()).is_ok(),
			RecordKeyKind::Literal(literal) => key == literal,
		};
		match admitted {
			true => OK,
			false => bevybail!(
				"`{key}` is no key of `{}`, whose records are keyed `{}`",
				self.name,
				self.key
			),
		}
	}
}

/// Where the one true copy of each user's records of a collection is, every
/// other copy one that can be thrown away ([`Collection`]'s `kept`).
///
/// A record another program would want belongs in the space. Rows that make
/// sense only together, or that arrive faster than about a thousand an hour,
/// belong in the runtime, whose tables change several at once and take as many
/// writes as they are sent.
#[derive(
	Debug,
	Default,
	Clone,
	Copy,
	PartialEq,
	Eq,
	Hash,
	Reflect,
	Serialize,
	Deserialize,
)]
#[serde(rename_all = "snake_case")]
#[reflect(
	Default,
	Serialize,
	Deserialize,
	@ValueSchema::unit_enum("RecordsKept", ["space", "runtime"])
)]
pub enum RecordsKept {
	/// The user's space for the package on their PDS.
	#[default]
	Space,
	/// The user's own partition of the tables the package's runtime
	/// designates for them.
	Runtime,
}

impl RecordsKept {
	/// Whether it is the default, which a record leaves unwritten.
	pub fn is_space(&self) -> bool { *self == Self::Space }
}

/// Where a collection another package or app defined lives.
#[derive(
	Debug,
	Clone,
	Copy,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Reflect,
	Serialize,
	Deserialize,
)]
#[reflect(
	Serialize,
	Deserialize,
	@ValueSchema::unit_enum("CollectionSource", ["home", "public"])
)]
#[serde(rename_all = "snake_case")]
pub enum CollectionSource {
	/// The user's home, read and written by permission
	/// (`space:org.beet.space.home`).
	Home,
	/// The user's public repo, read by anyone and written by permission
	/// (`repo:`).
	Public,
}

impl CollectionSource {
	/// Where it is, as an error or a doc speaks of it: `the user's home`
	/// or `the user's public repo`.
	pub fn described(&self) -> &'static str {
		match self {
			Self::Home => "the user's home",
			Self::Public => "the user's public repo",
		}
	}

	/// Where it is, as copy addressed to the user reads it: `your home` or
	/// `your public repo`.
	pub fn described_second_person(&self) -> &'static str {
		match self {
			Self::Home => "your home",
			Self::Public => "your public repo",
		}
	}
}

impl core::fmt::Display for CollectionSource {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Home => write!(f, "home"),
			Self::Public => write!(f, "public"),
		}
	}
}

/// A lexicon's record key kinds, spelled as a lexicon spells them.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Serialize, Deserialize, @ValueSchema::String(default()))]
#[serde(try_from = "SmolStr", into = "SmolStr")]
pub enum RecordKeyKind {
	/// Any legal record key.
	#[default]
	Any,
	/// A TID, minted on the device.
	Tid,
	/// The one key, ie `self`.
	Literal(Rkey),
}

impl RecordKeyKind {
	/// `any`, `tid` or `literal:<key>`.
	///
	/// ## Errors
	/// Errors on any other spelling.
	pub fn parse(text: &str) -> Result<Self> {
		match text {
			"any" => Self::Any.xok(),
			"tid" => Self::Tid.xok(),
			text => match text.strip_prefix("literal:") {
				Some(key) => Self::Literal(Rkey::parse(key)?).xok(),
				None => bevybail!(
					"`{text}` is no record key kind: `any`, `tid` or \
					 `literal:self`"
				),
			},
		}
	}
}

impl core::fmt::Display for RecordKeyKind {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Any => write!(f, "any"),
			Self::Tid => write!(f, "tid"),
			Self::Literal(key) => write!(f, "literal:{key}"),
		}
	}
}

impl TryFrom<SmolStr> for RecordKeyKind {
	type Error = BevyError;
	fn try_from(text: SmolStr) -> Result<Self> { Self::parse(&text) }
}

impl From<RecordKeyKind> for SmolStr {
	fn from(kind: RecordKeyKind) -> Self { kind.to_string().into() }
}

/// Each verb's grantees, stored and enforced by the package's server. A verb
/// nobody granted is [`Grantee::Nobody`]'s, so a forgotten attribute is closed
/// rather than open: the package's own process holds every verb, as the
/// collection's single writer, and a grant extends that to others.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Serialize, Deserialize)]
pub struct Grants {
	/// Who may read a record.
	pub read: Vec<Grantee>,
	/// Who may create one.
	pub create: Vec<Grantee>,
	/// Who may delete one.
	pub delete: Vec<Grantee>,
	/// Who may set a field writing no grant of its own, where the fields are
	/// not known yet, ie another document's: the compile takes it as it
	/// gives each its verbs ([`fill_fields`](Self::fill_fields)).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub set: Option<Vec<Grantee>>,
	/// The field verbs by field path, a field inheriting the collection's
	/// `set` unless it says otherwise.
	pub fields: BTreeMap<SmolStr, FieldGrants>,
}

/// One field's verbs.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(Serialize, Deserialize)]
pub struct FieldGrants {
	/// Who may set it, `None` for a counter, which takes no `set`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub set: Option<Vec<Grantee>>,
	/// Who may add to a counter.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub increment: Option<Vec<Grantee>>,
	/// Who may take from a counter.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub decrement: Option<Vec<Grantee>>,
}

impl FieldGrants {
	/// The grants the field at `field` writes, a counter's unwritten verbs
	/// empty, `None` for any other field writing none.
	fn declared(cx: &SceneMetaContext, field: Entity) -> Result<Option<Self>> {
		let Some(decl) = FieldDecl::read(cx.world.entity(field)) else {
			return Ok(None);
		};
		let parse = |text| Grantee::parse_at(cx, field, text);
		match &decl.common.counter {
			Some(counter) => Some(Self {
				set: None,
				increment: parse(&counter.increment)?
					.unwrap_or_default()
					.xsome(),
				decrement: parse(&counter.decrement)?
					.unwrap_or_default()
					.xsome(),
			}),
			None => parse(&decl.common.set)?.map(|set| Self {
				set: Some(set),
				..default()
			}),
		}
		.xok()
	}

	/// Every verb the field takes.
	fn verbs_mut(&mut self) -> impl Iterator<Item = &mut Vec<Grantee>> {
		[&mut self.set, &mut self.increment, &mut self.decrement]
			.into_iter()
			.flatten()
	}
}

/// `org.beet.core#documentGrants`: the grants a document's own fields write, by
/// field path, hoisted beside its [`DocumentSchema`] for the collection taking
/// its fields, each counter among them whether or not it is granted.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct DocumentGrants(pub BTreeMap<SmolStr, FieldGrants>);

impl DocumentGrants {
	/// The grants the document's top level `fields`, and those of each group
	/// among them, write.
	pub(super) fn declared(
		cx: &SceneMetaContext,
		fields: Vec<Entity>,
	) -> Result<Self> {
		let mut grants = Self::default();
		for (field, path) in FieldFold::named_fields(cx, fields, "") {
			if let Some(written) = FieldGrants::declared(cx, field)? {
				grants.0.insert(path, written);
			}
		}
		grants.xok()
	}

	/// A field granting a verb, `None` where they are all ungranted
	/// counters: what a document no collection takes its fields from never
	/// writes.
	pub fn granted(&self) -> Option<&SmolStr> {
		self.0
			.iter()
			.find(|(_, grants)| {
				[&grants.set, &grants.increment, &grants.decrement]
					.into_iter()
					.flatten()
					.any(|holders| !holders.is_empty())
			})
			.map(|(field, _)| field)
	}
}

impl Grants {
	/// The grants `declared` and its field children write, unwritten verbs
	/// empty.
	fn declared(cx: &SceneMetaContext, declared: &Collection) -> Result<Self> {
		let entity = cx.entity;
		let parse = |text| Grantee::parse_at(cx, entity, text);
		let mut grants = Self {
			read: parse(&declared.read)?.unwrap_or_default(),
			create: parse(&declared.create)?.unwrap_or_default(),
			delete: parse(&declared.delete)?.unwrap_or_default(),
			set: parse(&declared.set)?,
			fields: default(),
		};
		let fields = FieldFold::children(cx, entity);
		if fields.is_empty() {
			// its fields are elsewhere, so given their verbs once read
			return grants.xok();
		}
		let set = grants.set.take().unwrap_or_default();
		for (field, path) in FieldFold::named_fields(cx, fields, "") {
			let written =
				FieldGrants::declared(cx, field)?.unwrap_or_else(|| {
					FieldGrants {
						set: Some(set.clone()),
						..default()
					}
				});
			grants.fields.insert(path, written);
		}
		grants.xok()
	}

	/// Give each field of `schema`, and of each group among them, its verbs:
	/// those `written` holds, else its `set` as [`set`](Self::set) says,
	/// every ungranted one `nobody`'s.
	pub fn fill_fields(
		&mut self,
		schema: &ValueSchema,
		written: &DocumentGrants,
	) {
		let set = self.set.take().unwrap_or_default();
		self.fields = Self::field_paths(schema, "")
			.into_iter()
			.map(|path| {
				let mut grants =
					written.0.get(&path).cloned().unwrap_or_else(|| {
						FieldGrants {
							set: Some(set.clone()),
							..default()
						}
					});
				Self::close(grants.verbs_mut());
				(path, grants)
			})
			.collect();
	}

	/// Each named field of `schema` by path, a group's own fields after it: a
	/// group is an object naming no type and no document.
	fn field_paths(schema: &ValueSchema, prefix: &str) -> Vec<SmolStr> {
		let ValueSchema::Struct(fields) = schema.through_optional() else {
			return Vec::new();
		};
		let mut paths = Vec::new();
		for field in &fields.fields {
			let path: SmolStr = match prefix {
				"" => field.key.clone(),
				prefix => format!("{prefix}.{}", field.key).into(),
			};
			paths.push(path.clone());
			if let ValueSchema::Struct(inner) = field.schema.through_optional()
				&& inner.name.is_none()
			{
				paths.extend(Self::field_paths(&field.schema, &path));
			}
		}
		paths
	}

	/// Every verb, the collection's and each field's.
	fn verbs_mut(&mut self) -> impl Iterator<Item = &mut Vec<Grantee>> {
		[&mut self.read, &mut self.create, &mut self.delete]
			.into_iter()
			.chain(&mut self.set)
			.chain(self.fields.values_mut().flat_map(FieldGrants::verbs_mut))
	}

	/// Whether no verb is granted to anyone.
	fn is_empty(&mut self) -> bool {
		self.verbs_mut().all(|verb| verb.is_empty())
	}

	/// These grants with every ungranted verb `nobody`'s.
	fn closed(mut self) -> Self {
		Self::close(self.verbs_mut());
		self
	}

	/// Each verb changing a record that anyone with an account holds, by the
	/// attribute granting it, a counter's its own to give anybody.
	pub fn signed_in_writes(&self) -> Vec<SmolStr> {
		let is_set = self.fields.values().any(|field| {
			field
				.set
				.as_ref()
				.is_some_and(|set| set.contains(&Grantee::SignedIn))
		});
		[
			("create", self.create.contains(&Grantee::SignedIn)),
			("set", is_set),
			("delete", self.delete.contains(&Grantee::SignedIn)),
		]
		.into_iter()
		.filter(|(_, is_granted)| *is_granted)
		.map(|(verb, _)| verb.into())
		.collect()
	}

	/// Give each of `verbs` nobody holds to `nobody`.
	fn close<'a>(verbs: impl Iterator<Item = &'a mut Vec<Grantee>>) {
		for verb in verbs.filter(|verb| verb.is_empty()) {
			verb.push(Grantee::Nobody);
		}
	}
}

/// One holder of a verb, written comma separated in markup: `anyone`,
/// `signed-in`, `members`, `author`, `role:<name>`, `nobody` or
/// `action:<route path>`.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize, @ValueSchema::String(default()))]
#[serde(try_from = "SmolStr", into = "SmolStr")]
pub enum Grantee {
	/// Anyone at all.
	Anyone,
	/// Anyone signed in, which is anybody, since anybody can make an account:
	/// who a package's own people are is [`Members`](Self::Members).
	SignedIn,
	/// An account let in to read the package's space: listed there, or
	/// holding a role that reads it.
	Members,
	/// The record's creator, stamped by the package's server at create.
	Author,
	/// Whoever holds the role in the package's group
	/// ([`MembershipRecord`]); on a package of a person's own account the
	/// account is `admin` and `member`, and each it shares it with `member`.
	Role(RoleId),
	/// No one but the package's own process.
	Nobody,
	/// A route of the entry, by path, whose handler alone holds the verb.
	Action(FwdPath),
}

impl Grantee {
	/// The list `text`, an attribute of the entity at `entity`, writes, `None`
	/// where it is unwritten.
	fn parse_at(
		cx: &SceneMetaContext,
		entity: Entity,
		text: &Option<SmolStr>,
	) -> Result<Option<Vec<Self>>> {
		text.as_deref()
			.map(Self::parse_list)
			.transpose()
			.map_err(|err| cx.error_at(entity, err))
	}

	/// A comma separated list of grantees, each spelled as [`Self::parse`]
	/// reads it.
	///
	/// ## Errors
	/// Errors on an empty list or a grantee that does not parse.
	pub fn parse_list(text: &str) -> Result<Vec<Self>> {
		let grantees = text
			.split(',')
			.map(str::trim)
			.filter(|grantee| !grantee.is_empty())
			.map(Self::parse)
			.collect::<Result<Vec<_>>>()?;
		match grantees.is_empty() {
			true => bevybail!("`{text}` grants no one: write `nobody`"),
			false => grantees.xok(),
		}
	}

	/// One grantee.
	///
	/// ## Errors
	/// Errors on a spelling no grantee has.
	pub fn parse(text: &str) -> Result<Self> {
		match text {
			"anyone" => Self::Anyone,
			"signed-in" => Self::SignedIn,
			"members" => Self::Members,
			"author" => Self::Author,
			"nobody" => Self::Nobody,
			text => match text.split_once(':') {
				Some(("role", role)) => Self::Role(RoleId::parse(role)?),
				Some(("action", path)) => Self::Action(FwdPath::new(path)?),
				_ => bevybail!(
					"`{text}` is no grantee: `anyone`, `signed-in`, \
					 `members`, `author`, `role:<name>`, `nobody` or \
					 `action:<route path>`"
				),
			},
		}
		.xok()
	}
}

impl core::fmt::Display for Grantee {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Anyone => write!(f, "anyone"),
			Self::SignedIn => write!(f, "signed-in"),
			Self::Members => write!(f, "members"),
			Self::Author => write!(f, "author"),
			Self::Role(role) => write!(f, "role:{role}"),
			Self::Nobody => write!(f, "nobody"),
			Self::Action(path) => write!(f, "action:{path}"),
		}
	}
}

impl TryFrom<SmolStr> for Grantee {
	type Error = BevyError;
	fn try_from(text: SmolStr) -> Result<Self> { Self::parse(&text) }
}

impl From<Grantee> for SmolStr {
	fn from(grantee: Grantee) -> Self { grantee.to_string().into() }
}

/// `org.beet.core.seeded`, a seed's mark in a layer or a folder's store, keyed
/// by the seeded collection's name: once written, the seed is never read there again, so
/// a collection whose every record was deleted stays empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeededMark {
	/// The content id of the seed file copied, or for a folder of documents
	/// of the list of them.
	pub seed: SmolStr,
}

impl SeededMark {
	/// The collection every mark is a record of.
	pub const COLLECTION: Nsid = nsid!("org.beet.core.seeded");
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn parses_grantees() {
		Grantee::parse_list("members, role:mod, action:scores/submit")
			.unwrap()
			.xpect_eq(vec![
				Grantee::Members,
				Grantee::Role(RoleId::parse("mod").unwrap()),
				Grantee::Action(fwd_path!("scores/submit")),
			]);
		Grantee::parse("everyone")
			.unwrap_err()
			.to_string()
			.xpect_contains("no grantee");
		Grantee::parse_list(" , ")
			.unwrap_err()
			.to_string()
			.xpect_contains("grants no one");
	}

	#[crate::test]
	fn parses_key_kinds() {
		for text in ["any", "tid", "literal:self"] {
			RecordKeyKind::parse(text)
				.unwrap()
				.to_string()
				.xpect_eq(text);
		}
		RecordKeyKind::parse("uuid").unwrap_err();
	}

	/// A label is read by exactly who reads what it is of, whatever the
	/// order the two are declared in.
	#[crate::test]
	fn labels_are_read_as_their_subject_is() {
		let message = CollectionDecl::table(
			nsid!("com.example.message"),
			RecordKeyKind::Tid,
			ValueSchema::of::<String>(),
		)
		.with_grant(RecordVerb::Read, [Grantee::Members]);
		let labels = CollectionDecl::labeling;
		let label =
			labels(nsid!("com.example.messageLabel"), message.name.clone());
		let mut collections = Collections(vec![label.clone(), message.clone()]);
		collections.fill_labels().unwrap();
		collections
			.labels_of(&message.name)
			.unwrap()
			.grants
			.read
			.clone()
			.xpect_eq(vec![Grantee::Members]);

		let refused = |collections: Vec<CollectionDecl>, why: &str| {
			Collections(collections)
				.fill_labels()
				.unwrap_err()
				.to_string()
				.xpect_contains(why);
		};
		refused(vec![label.clone()], "does not declare");
		refused(
			vec![label.clone(), CollectionDecl {
				owner: Owner::User,
				..message.clone()
			}],
			"its user's",
		);
		let of_label = labels(nsid!("com.example.other"), label.name.clone());
		refused(
			vec![message.clone(), label.clone(), of_label],
			"holds labels itself",
		);
		let second = labels(nsid!("com.example.other"), message.name.clone());
		refused(vec![message, label, second], "both label");
	}

	#[crate::test]
	fn a_typed_table_declares_once_per_keeper() {
		let typed = || {
			CollectionDecl::table(
				nsid!("org.beet.core.rows"),
				RecordKeyKind::Tid,
				ValueSchema::of::<String>(),
			)
		};
		let mut collections = Collections::default();
		collections.declare(typed()).unwrap();
		// a second keeper of the same table adds nothing
		collections.declare(typed()).unwrap();
		collections.0.len().xpect_eq(1);
		// a different declaration of its name is refused
		collections
			.declare(
				typed().with_grant(RecordVerb::Read, vec![Grantee::Anyone]),
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("declared twice");
		// the markup's declarations are never merged
		let markup = CollectionDecl {
			typed: false,
			..typed()
		};
		let mut collections = Collections::default();
		collections.declare(markup.clone()).unwrap();
		collections
			.declare(markup)
			.unwrap_err()
			.to_string()
			.xpect_contains("declared twice");
	}
}
