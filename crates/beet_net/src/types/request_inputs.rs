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
//! param apart.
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
		}
		.xok()
	}

	/// Whether it reads nothing of the request.
	pub fn is_empty(&self) -> bool {
		self.fields.is_empty() && self.pins.is_empty()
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
	/// by the name [`RequestProps`] declares under.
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
		.xok()
	}

	/// These inputs and `other`'s: two instances reading one param read it
	/// alike, once, and what one pins the other neither takes nor pins apart.
	///
	/// ## Errors
	/// Errors when two instances read one param as different fields, pin one
	/// path to different values, or one pins what the other takes.
	pub fn with(mut self, other: Self) -> Result<Self> {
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
}

#[cfg(feature = "serde")]
impl SceneMeta for RequestProps {
	fn apply(cx: &mut SceneMetaContext) -> Result {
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
impl PackageMeta for RequestInputs {
	fn apply(cx: &mut PackageMetaContext) -> Result {
		let types = cx.world.resource::<AppTypeRegistry>().clone();
		let types = types.read();
		let mut schemas = SchemaRegistry::default();
		for (path, scene) in cx.scenes {
			if let Some(schema) = scene.try_get::<DocumentSchema>()? {
				schemas.insert_located(path.clone(), schema.schema);
			}
		}
		let mut fold = InputsFold {
			cx,
			resolver: SchemaResolver::new(&schemas, &types),
			folded: default(),
			visiting: default(),
		};
		let mut inputs = BTreeMap::new();
		for document in fold.cx.documents {
			let read = fold.of(document)?;
			if !read.is_empty() {
				inputs.insert(document.clone(), read);
			}
		}
		if !inputs.is_empty() {
			fold.cx.meta_mut::<Self>().0 = inputs;
		}
		Ok(())
	}
}

/// Each document's inputs, folded once through what it renders.
#[cfg(feature = "serde")]
struct InputsFold<'a, 'w> {
	cx: &'a mut PackageMetaContext<'w>,
	resolver: SchemaResolver<'a>,
	/// Each document folded so far.
	folded: BTreeMap<FwdPath, DocumentInputs>,
	/// The documents being folded, so a cycle ends.
	visiting: BTreeSet<FwdPath>,
}

#[cfg(feature = "serde")]
impl InputsFold<'_, '_> {
	/// What the document at `path` reads as it renders: a dependency's as its
	/// own record says, any other's its own request instances' and each
	/// rendered document's.
	fn of(&mut self, path: &FwdPath) -> Result<DocumentInputs> {
		if let Some(folded) = self.folded.get(path) {
			return folded.clone().xok();
		}
		if !self.visiting.insert(path.clone()) {
			return DocumentInputs::default().xok();
		}
		let folded = match self.cx.dependency(path) {
			Some(dependency) => dependency
				.meta::<RequestInputs>()?
				.and_then(|inputs| inputs.get(&dependency.file).cloned())
				.unwrap_or_default(),
			None => self.own(path)?,
		};
		self.visiting.remove(path);
		self.folded.insert(path.clone(), folded.clone());
		folded.xok()
	}

	/// The inputs of this package's document at `path`: its own request
	/// instances', then each document it renders.
	fn own(&mut self, path: &FwdPath) -> Result<DocumentInputs> {
		let Some(scene) = self.cx.scenes.get(path) else {
			return DocumentInputs::default().xok();
		};
		let instances =
			scene.try_get::<RequestInstances>()?.unwrap_or_default();
		let rendered = scene
			.try_get::<Imports>()?
			.unwrap_or_default()
			.0
			.into_iter()
			.filter(|(_, edge)| edge.instance && edge.rendered)
			.map(|(target, _)| target)
			.collect::<Vec<_>>();
		let mut inputs = DocumentInputs::default();
		for instance in instances.0 {
			let label = format!(
				"{path} at `{}`: <Instance document=\"{}\" {{RequestProps}}>",
				instance.key, instance.document
			);
			let read = self
				.instance_inputs(&instance)
				.map_err(|err| bevyhow!("{label}: {err}"))?;
			inputs = inputs
				.with(read)
				.map_err(|err| bevyhow!("{label}: {err}"))?;
		}
		for target in rendered {
			let read = self.of(&target)?;
			inputs = inputs.with(read).map_err(|err| {
				bevyhow!("{path}, rendering `{target}`: {err}")
			})?;
		}
		inputs.xok()
	}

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
}
