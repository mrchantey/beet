//! What a document reads of the request rendering it, derived at compile so a
//! route serving it declares its inputs with no page fetched.
//!
//! An instance carrying [`RequestProps`] outside every `<template>` records
//! itself on its document's scene, among its [`RequestInstances`]. Once the
//! branch is compiled, the package record's [`RequestInputs`] folds each
//! document's own request instances with those of every document it renders,
//! followed through the instance imports outside a template, a dependency's
//! read off that dependency's own record: everything its render resolves
//! against the request, refused at compile where two instances read one
//! param apart. A record a [`RecordParams`] binds records itself among its
//! document's [`RecordParamsSites`] alike, owning its params, so the compile
//! refuses anything else reading one.
//!
//! ```mermaid
//! flowchart TD
//!     instance["an instance carrying RequestProps, outside a template"] --> instances["RequestInstances on its scene"]
//!     instances --> fold["RequestInputs: each document's request instances, and those of each document it renders"]
//!     dep["a dependency's RequestInputs"] --> fold
//!     fold --> route["a route serving the document declares them"]
//! ```
use crate::prelude::*;
#[cfg(feature = "serde")]
use alloc::collections::BTreeMap;
#[cfg(feature = "serde")]
use alloc::collections::BTreeSet;
use beet_core::prelude::*;

/// What a document reads of the request: one param per input and each pinned
/// value, the projection a [`RequestProps`] makes of its document's schema
/// and what a route serving the document declares.
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DocumentInputs {
	/// Each input, optional, since the instance's inline props are its base.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub fields: Vec<NamedFieldSchema>,
	/// Each path fixed to its inline value, which the request cannot set.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub pins: Vec<ParamPin>,
	/// Each param a [`RecordParams`] owns, written back into the url as its
	/// record is edited, so nothing else reads it.
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Vec::is_empty")
	)]
	pub owned: Vec<SmolStr>,
}

impl DocumentInputs {
	/// The inputs `fields` and `pins`, each field made optional.
	///
	/// ## Errors
	/// Errors when a field name is no param name.
	pub fn new(
		fields: impl IntoIterator<Item = NamedFieldSchema>,
		pins: impl IntoIterator<Item = ParamPin>,
	) -> Result<Self> {
		let fields = fields
			.into_iter()
			.map(|mut field| {
				field_name_ext::assert_valid(&field.key)?;
				field.required = false;
				field.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		Self {
			fields,
			pins: pins.into_iter().collect(),
			owned: Vec::new(),
		}
		.xok()
	}

	/// Whether it reads nothing of the request.
	pub fn is_empty(&self) -> bool {
		self.fields.is_empty() && self.pins.is_empty()
	}

	/// These inputs, each field's param owned by a [`RecordParams`].
	pub fn owned(mut self) -> Self {
		self.owned =
			self.fields.iter().map(|field| field.key.clone()).collect();
		self
	}

	/// The contract these inputs are: a param per field and each pin, a named
	/// schema standing for a Rust type read by its parser where `types` is
	/// given ([`ParamContract::with_named_types`]).
	///
	/// ## Errors
	/// Errors when a field name is no param name.
	pub fn contract(
		&self,
		types: Option<&bevy::reflect::TypeRegistry>,
	) -> Result<ParamContract> {
		let contract = self.pins.iter().fold(
			ParamContract::new(
				self.fields
					.iter()
					.cloned()
					.map(ParamField::new)
					.collect::<Result<Vec<_>>>()?,
			),
			|contract, pin| {
				contract.with_pin(pin.path.clone(), pin.value.clone())
			},
		);
		match types {
			Some(types) => contract.with_named_types(types),
			None => contract,
		}
		.xok()
	}

	/// The declaration a route serving the document makes of these inputs,
	/// by the name [`RequestProps`] declares under, a capture supplying each
	/// but one a [`RecordParams`] owns, which writes it back as a flag, and
	/// refused where it names a pin.
	///
	/// ## Errors
	/// Errors as [`contract`](Self::contract) does.
	pub fn declaration(
		&self,
		types: Option<&bevy::reflect::TypeRegistry>,
	) -> Result<ParamsDeclaration> {
		ParamsDeclaration::of_contract(
			RequestProps::NAME,
			self.contract(types)?,
		)
		.with_capturable(
			self.fields
				.iter()
				.map(|field| &field.key)
				.filter(|key| !self.owned.contains(key))
				.chain(self.pins.iter().filter_map(|pin| pin.path.first()))
				.cloned(),
		)
		.xok()
	}

	/// These inputs and `other`'s: two instances reading one param read it
	/// alike, once, what one pins the other neither takes nor pins apart, and
	/// what a [`RecordParams`] owns nothing else reads.
	///
	/// ## Errors
	/// Errors when two instances read one param as different fields, pin one
	/// path to different values, one pins what the other takes, or one reads
	/// a param a `RecordParams` of the other owns.
	pub fn with(mut self, other: Self) -> Result<Self> {
		for (owned, theirs) in [(&self.owned, &other), (&other.owned, &self)] {
			let read =
				theirs.fields.iter().map(|field| &field.key).chain(
					theirs.pins.iter().filter_map(|pin| pin.path.first()),
				);
			for key in read.filter(|key| owned.contains(key)) {
				bevybail!(
					"`--{}` is owned by a `RecordParams`, written back into the url as its record is edited, so nothing else reads it",
					field_name_ext::flag(key)
				);
			}
		}
		self.owned.extend(other.owned.iter().cloned());
		for (pins, theirs, fields) in [
			(&self.pins, &other.pins, &other.fields),
			(&other.pins, &self.pins, &self.fields),
		] {
			for pin in pins.iter().filter(|pin| !theirs.contains(pin)) {
				if fields.iter().any(|field| field.key == pin.path[0]) {
					bevybail!(
						"`--{}` is pinned by one instance and read by another",
						field_name_ext::flag_path(
							pin.path.iter().map(SmolStr::as_str)
						)
					);
				}
			}
		}
		for field in other.fields {
			match self.fields.iter().find(|own| own.key == field.key) {
				Some(own) if *own == field => {}
				Some(own) => bevybail!(
					"two instances read `--{}`, one as {} and one as {}",
					field_name_ext::flag(&field.key),
					own.schema,
					field.schema
				),
				None => self.fields.push(field),
			}
		}
		for pin in other.pins {
			match self.pins.iter().find(|own| own.path == pin.path) {
				Some(own) if *own == pin => {}
				Some(_) => bevybail!(
					"two instances pin `--{}` to different values",
					field_name_ext::flag_path(
						pin.path.iter().map(SmolStr::as_str)
					)
				),
				None => self.pins.push(pin),
			}
		}
		self.xok()
	}
}

/// `org.beet.net#requestInstances`, on scene meta: each instance in a
/// document carrying [`RequestProps`] outside every `<template>`, recorded by
/// the adapter itself. An instance inside a template renders as a clone per
/// copy of the template, so it is declared where the template is held.
#[cfg(feature = "serde")]
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct RequestInstances(pub Vec<RequestInstance>);

/// One instance carrying [`RequestProps`]: where it sits, the document it
/// instances, what it passes and the adapter.
#[cfg(feature = "serde")]
#[derive(
	Debug, Clone, PartialEq, Reflect, serde::Serialize, serde::Deserialize,
)]
pub struct RequestInstance {
	/// The instance's entity in its document.
	pub key: EntityKey,
	/// The document it instances, package absolute.
	pub document: FwdPath,
	/// The inline props, the base the request resolves over.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub props: Option<Value>,
	/// The adapter, which fields are inputs and which are pinned.
	pub adapter: RequestProps,
}

/// `org.beet.net#recordParamsSites`, on scene meta: each record in a document a
/// [`RecordParams`] binds outside every `<template>`, recorded by the `RecordParams`
/// itself, and the open row of each list naming it in the url, recorded by
/// the list, so a route showing the document declares the params it owns.
#[cfg(feature = "serde")]
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct RecordParamsSites(pub Vec<RecordParamsSite>);

/// One record a [`RecordParams`] binds, or the open row of a list: where it
/// sits, what shapes it and the adapter.
#[cfg(feature = "serde")]
#[derive(
	Debug, Clone, PartialEq, Reflect, serde::Serialize, serde::Deserialize,
)]
pub struct RecordParamsSite {
	/// The bound entity in its document.
	pub key: EntityKey,
	/// What the record's schema is read from.
	pub shape: RecordParamsShape,
	/// The adapter, which fields the url carries and which are pinned.
	pub adapter: RecordParams,
}

/// What the schema of a record a [`RecordParams`] binds is read from.
#[cfg(feature = "serde")]
#[derive(
	Debug, Clone, PartialEq, Reflect, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum RecordParamsShape {
	/// A record of a collection the package declares, read by its fields.
	Collection(Nsid),
	/// An inline record, shaped by its authored value
	/// ([`ValueSchema::shaped_by`]).
	Value(Value),
	/// A value of the fields the document at this path declares, package
	/// absolute, ie the open row of a list reading its files by them.
	Document(FwdPath),
}

/// `org.beet.net#requestInputs`, on a package record: what each document
/// reads of the request rendering it, by its path, a document reading
/// nothing left out. Read by a route serving a document, which so declares
/// its inputs without fetching it (see the [module](self) docs).
#[cfg(feature = "serde")]
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Component, Default, LexiconDef, PackageMeta, Serialize, Deserialize)]
pub struct RequestInputs(pub BTreeMap<FwdPath, DocumentInputs>);

#[cfg(feature = "serde")]
impl RequestInputs {
	/// What the document at `path` reads, where it reads anything.
	pub fn get(&self, path: &FwdPath) -> Option<&DocumentInputs> {
		self.0.get(path)
	}

	/// What the document at `path` reads by the package record `package`,
	/// where it reads anything: that document's entry alone is read, so a
	/// route declaring its own costs the same however many the package has.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let path = fwd_path!("routes/index.md");
	/// let inputs = DocumentInputs::default();
	/// let package = EntityBodyRecord::new(PackageRecord::COLLECTION)
	/// 	.with(&RequestInputs([(path.clone(), inputs.clone())].into()))
	/// 	.unwrap();
	/// RequestInputs::read(&package, &path).unwrap().xpect_eq(Some(inputs));
	/// RequestInputs::read(&package, &fwd_path!("about.md"))
	/// 	.unwrap()
	/// 	.xpect_none();
	/// ```
	///
	/// ## Errors
	/// Errors where its entry does not read.
	pub fn read(
		package: &EntityBodyRecord,
		path: &FwdPath,
	) -> Result<Option<DocumentInputs>> {
		package
			.get_value(&Self::DEF)
			.and_then(|inputs| inputs.get(path.as_str()))
			.map(|inputs| AtprotoValue::from_wire(inputs.clone())?.into_serde())
			.transpose()
	}
}

#[cfg(feature = "serde")]
impl SceneMeta for RequestProps {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		if Self::binds_a_params_record(cx)? {
			return Err(cx.error(
				"this instance binds its props to a record under a `RecordParams`, so it takes no `RequestProps`: the url is read once, by the `RecordParams`",
			));
		}
		if cx.is_held() {
			return Ok(());
		}
		let adapter = cx.get::<Self>()?.clone();
		let key = cx.key.clone();
		let Some(instance) = cx.body_get::<Instance>(&key)? else {
			return Err(cx.error(
				"`RequestProps` reads a document's fields, so it is spread on an `<Instance>`",
			));
		};
		let document = instance.document.resolve(cx.document)?;
		cx.meta_mut::<RequestInstances>().0.push(RequestInstance {
			key,
			document,
			props: instance.props,
			adapter,
		});
		Ok(())
	}
}

#[cfg(feature = "serde")]
impl RequestProps {
	/// Whether the instance being applied binds a prop to a record under a
	/// [`RecordParams`], which reads the url itself (design item 344).
	fn binds_a_params_record(cx: &SceneMetaContext) -> Result<bool> {
		let mut ancestor = cx.parent();
		let mut under_record_params = false;
		while let Some(entity) = ancestor {
			if cx.world.entity(entity).contains::<RecordParams>() {
				under_record_params = true;
				break;
			}
			ancestor = cx
				.world
				.entity(entity)
				.get::<ChildOf>()
				.map(ChildOf::parent);
		}
		if !under_record_params
			&& !cx.world.entity(cx.entity).contains::<RecordParams>()
		{
			return Ok(false);
		}
		// each prop binding is an attribute of the instance's own
		let owned = |components: &EntityBody| {
			components
				.key_of::<AttributeOf>()
				.and_then(|key| components.get(key).ok())
				.and_then(EntityKey::of_reference)
				.is_some_and(|owner| owner == *cx.key)
		};
		for (key, _) in cx.body.entities.iter().filter(|(_, body)| owned(body))
		{
			if let Some(source) = cx.body_get::<SourceFieldRef>(key)?
				&& source.record == RecordPath::Ancestor
			{
				return Ok(true);
			}
		}
		Ok(false)
	}
}

#[cfg(feature = "serde")]
impl SceneMeta for RecordParams {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		if cx.is_held() {
			return Ok(());
		}
		let adapter = cx.get::<Self>()?.clone();
		let key = cx.key.clone();
		let shape = match cx.body_get::<Record>(&key)? {
			Some(Record {
				id: Some(RecordId::Named { collection, .. }),
				..
			}) => RecordParamsShape::Collection(collection),
			Some(record) if !record.value.is_null() => {
				RecordParamsShape::Value(record.value)
			}
			_ => bevybail!("{}", RecordParams::UNSHAPED),
		};
		cx.meta_mut::<RecordParamsSites>().0.push(RecordParamsSite {
			key,
			shape,
			adapter,
		});
		Ok(())
	}
}

#[cfg(feature = "serde")]
impl PackageMeta for RequestInputs {
	fn apply(cx: &mut PackageMetaContext) -> Result {
		let mut inputs = InputsFold::new(cx)?.fold_documents(cx)?;
		inputs.retain(|_, read| !read.is_empty());
		if !inputs.is_empty() {
			cx.meta_mut::<Self>().0 = inputs;
		}
		Ok(())
	}

	fn leave_out(
		record: &mut EntityBodyRecord,
		documents: &BTreeSet<FwdPath>,
	) -> Result {
		if let Some(mut kept) = record.try_get::<Self>()? {
			kept.0.retain(|path, _| !documents.contains(path));
			record.insert(&kept)?;
		}
		OK
	}
}

/// The [`RenderFold`] of [`RequestInputs`], and what a document's own part is
/// read with.
#[cfg(feature = "serde")]
struct InputsFold {
	types: AppTypeRegistry,
	/// The shape of every document and def id in reach.
	schemas: SchemaRegistry,
	/// The collections the package declares and the entry declaring them.
	collections: Option<(FwdPath, Collections)>,
}

#[cfg(feature = "serde")]
impl InputsFold {
	fn new(cx: &PackageMetaContext) -> Result<Self> {
		let mut schemas = SchemaRegistry::default();
		cx.schema_defs.register(&mut schemas);
		for (path, scene) in cx.scenes {
			if let Some(schema) = scene.try_get::<DocumentSchema>()? {
				schemas.insert_located(path.clone(), schema.schema);
			}
		}
		Self {
			types: cx.world.resource::<AppTypeRegistry>().clone(),
			schemas,
			collections: cx
				.carrying::<Collections>()?
				.into_iter()
				.next()
				.map(|(entry, collections)| (entry.clone(), collections)),
		}
		.xok()
	}
}

#[cfg(feature = "serde")]
impl RenderFold for InputsFold {
	type Part = DocumentInputs;

	/// The document's own request instances' and record params' inputs.
	fn own_part(
		&self,
		cx: &PackageMetaContext,
		path: &FwdPath,
		scene: &EntityBodyRecord,
	) -> Result<DocumentInputs> {
		let types = self.types.read();
		let part = OwnInputs {
			cx,
			resolver: SchemaResolver::new(&self.schemas, &types),
			collections: self.collections.as_ref(),
		};
		let mut inputs = DocumentInputs::default();
		let instances =
			scene.try_get::<RequestInstances>()?.unwrap_or_default();
		for instance in instances.0 {
			let label = format!(
				"{path} at `{}`: <Instance document=\"{}\" {{RequestProps}}>",
				instance.key, instance.document
			);
			inputs = part
				.instance_inputs(&instance)
				.and_then(|read| inputs.with(read))
				.map_err(|err| bevyhow!("{label}: {err}"))?;
		}
		let sites = scene.try_get::<RecordParamsSites>()?.unwrap_or_default();
		for site in sites.0 {
			let label = format!("{path} at `{}`: {{RecordParams}}", site.key);
			inputs = part
				.site_inputs(&site)
				.and_then(|read| inputs.with(read))
				.map_err(|err| bevyhow!("{label}: {err}"))?;
		}
		inputs.xok()
	}

	fn dependency_part(
		&self,
		dependency: &DependencyDocument,
		_path: &FwdPath,
	) -> Result<DocumentInputs> {
		dependency
			.meta::<RequestInputs>()?
			.and_then(|inputs| inputs.get(&dependency.file).cloned())
			.unwrap_or_default()
			.xok()
	}

	fn merge(
		&self,
		part: DocumentInputs,
		rendered: DocumentInputs,
	) -> Result<DocumentInputs> {
		part.with(rendered)
	}
}

/// What one document reads of the request itself.
#[cfg(feature = "serde")]
struct OwnInputs<'a, 'w> {
	cx: &'a PackageMetaContext<'w>,
	resolver: SchemaResolver<'a>,
	collections: Option<&'a (FwdPath, Collections)>,
}

#[cfg(feature = "serde")]
impl OwnInputs<'_, '_> {
	/// What one instance reads: its adapter's projection of the schema of the
	/// document it instances.
	fn instance_inputs(
		&self,
		instance: &RequestInstance,
	) -> Result<DocumentInputs> {
		let schema = self
			.cx
			.scenes
			.get(&instance.document)
			.map(|scene| scene.try_get::<DocumentSchema>())
			.transpose()?
			.flatten()
			.ok_or_else(|| {
				bevyhow!(
					"{} declares no field, so `RequestProps` has nothing to read",
					instance.document
				)
			})?;
		instance.adapter.inputs(
			self.resolver,
			&schema.schema,
			instance.props.as_ref(),
		)
	}

	/// What one `RecordParams` owns: its adapter's projection of its record's
	/// schema, a collection's fields or an inline record's authored shape,
	/// nothing for a collection another package defined, whose fields are
	/// only read at runtime.
	fn site_inputs(&self, site: &RecordParamsSite) -> Result<DocumentInputs> {
		let (schema, base) = match &site.shape {
			RecordParamsShape::Value(value) => {
				(ValueSchema::shaped_by(value), Some(value.clone()))
			}
			RecordParamsShape::Collection(name) => {
				let (entry, decl) = self
					.collections
					.and_then(|(entry, collections)| {
						collections.get(name).map(|decl| (entry, decl))
					})
					.ok_or_else(|| {
						bevyhow!("the package declares no collection `{name}`")
					})?;
				let fields = match (&decl.fields, &decl.fields_document) {
					(Some(fields), _) => fields.clone(),
					(None, Some(document)) => {
						let path = document.resolve(entry)?;
						self.fields_of(&path)?.ok_or_else(|| {
							bevyhow!(
								"the collection `{name}` takes its fields from `{path}`, which declares none"
							)
						})?
					}
					(None, None) => return DocumentInputs::default().xok(),
				};
				let base = fields.default_value_in(self.resolver);
				(fields, Some(base))
			}
			RecordParamsShape::Document(path) => {
				let fields = self.fields_of(path)?.ok_or_else(|| {
					bevyhow!(
						"its rows take their fields from `{path}`, which declares none"
					)
				})?;
				let base = fields.default_value_in(self.resolver);
				(fields, Some(base))
			}
		};
		site.adapter.declared(self.resolver, &schema, base.as_ref())
	}

	/// The fields this package's document at `path` declares.
	fn fields_of(&self, path: &FwdPath) -> Result<Option<ValueSchema>> {
		self.cx
			.scenes
			.get(path)
			.map(|scene| scene.try_get::<DocumentSchema>())
			.transpose()?
			.flatten()
			.map(|declared| declared.schema)
			.xok()
	}
}
