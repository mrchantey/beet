//! [`TemplateSource`], what a component naming a document or a rust template
//! names, and [`LoadedTemplate`], what it builds per request.
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use std::sync::Arc;

/// A document or a registered rust template, as a component building either
/// names one, ie a [`Layout`](crate::prelude::Layout)'s chrome:
///
/// ```bsx
/// <Router {Layout(Document("templates/Layout.bsx"))}/>
/// <Router {Layout(Template("PageShell"))}/>
/// ```
#[derive(Debug, Clone, PartialEq, Reflect)]
pub enum TemplateSource {
	/// A document of the package the declaration is in, ie
	/// `templates/Layout.bsx`.
	Document(DocPath),
	/// A rust `#[template]` by its def id, a document writing it short, ie
	/// `PageShell`, registered with `app.install_types::<PageShell>()`.
	/// Either resolves as a scene body's key does ([`DefIds::resolve_key`]).
	Template(ReflectName),
}

impl TemplateSource {
	/// The rust template `T`, by its def id.
	pub fn of<T: BuildTemplate + TypePath>() -> Self {
		Self::template(DefId::of::<T>().as_str())
	}

	/// The rust template named `template`. Prefer [`of`](Self::of), which
	/// derives the name from the type.
	pub fn template(template: impl Into<ReflectName>) -> Self {
		Self::Template(template.into())
	}

	/// The document at `document` of the declaration's package.
	pub fn document(document: impl Into<FwdPath>) -> Self {
		Self::Document(document.into().into())
	}

	/// Load what this names for `entity`, a document bound to its scene
	/// through the package linked above `entity`.
	///
	/// ## Errors
	/// Errors when no package is linked, or the document's set does not load.
	pub async fn load(self, entity: &AsyncEntity) -> Result<LoadedTemplate> {
		match self {
			Self::Document(document) => {
				let (linked, package) = entity
					.with_state::<(LinkedPackageQuery, PackageFilesQuery), _>(
						|entity, (linked, packages)| {
							linked.get(entity).map(|linked| {
								(linked, packages.get(entity).ok())
							})
						},
					)
					.await??;
				let prefab = linked.prefab(&entity.world(), &document).await?;
				LoadedTemplate::Document {
					linked,
					package,
					prefab,
				}
				.xok()
			}
			Self::Template(template) => {
				LoadedTemplate::Template(template).xok()
			}
		}
	}
}

/// A [`TemplateSource`] loaded off the world, then built as many times as its
/// holder likes.
#[derive(Clone)]
pub enum LoadedTemplate {
	/// A document's scene and the package it is of.
	Document {
		/// The package its instances bind to.
		linked: LinkedPackage,
		/// The files its other references name, where it has them.
		package: Option<PackageFiles>,
		/// The scene.
		prefab: Arc<InstancePrefab>,
	},
	/// A rust template by its def id or the name a document wrote.
	Template(ReflectName),
}

impl LoadedTemplate {
	/// The name it was declared by.
	pub fn name(&self) -> &str {
		match self {
			Self::Document { prefab, .. } => prefab.path().as_str(),
			Self::Template(name) => name,
		}
	}

	/// Build under `entity`, which becomes its build root: the document's or
	/// the template's own root is always its child.
	pub fn build(&self, entity: &mut EntityWorldMut) -> Result {
		match self {
			Self::Document {
				linked,
				package,
				prefab,
			} => {
				entity.insert(linked.clone());
				if let Some(package) = package {
					entity.insert(package.clone());
				}
				entity.insert_template(InstanceTemplate::new(prefab.clone()))?
			}
			Self::Template(name) => {
				let body = BsxParser::invoking(entity.world(), name)?;
				entity.insert_template(body)?
			}
		};
		Ok(())
	}
}
