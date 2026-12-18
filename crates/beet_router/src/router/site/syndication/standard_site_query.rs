//! Which standard.site publication a page belongs to, and what its index
//! remembers of the page.
#[cfg(feature = "dag_cbor")]
use crate::prelude::*;
use beet_core::prelude::*;

/// A page's standard.site records as the site's [`StandardSiteIndex`]
/// remembers them: the nearest publication at or above the page, the page's
/// document, and the `<link>`s naming both in its head (see [`RouteHead`]).
/// Nothing without an index, or without the data model the records ride.
#[derive(SystemParam)]
pub(crate) struct StandardSiteQuery<'w, 's> {
	#[cfg(feature = "dag_cbor")]
	indexes: Query<'w, 's, &'static StandardSiteIndex>,
	// a build without the data model has no publication to find
	#[cfg(not(feature = "dag_cbor"))]
	_indexes: Query<'w, 's, ()>,
}

#[cfg(feature = "dag_cbor")]
impl StandardSiteQuery<'_, '_> {
	/// The publication claiming the page at route `page`, the nearest where
	/// two nest.
	pub fn publication(
		&self,
		page: &FwdPath,
	) -> Option<&StandardSiteIndexPublication> {
		self.indexes
			.iter()
			.filter_map(|index| index.publication(page))
			.max_by_key(|publication| publication.path.as_str().len())
	}

	/// The document the index remembers for the page at route `page`.
	pub fn document(
		&self,
		page: &FwdPath,
	) -> Option<&StandardSiteIndexDocument> {
		let publication = self.publication(page)?;
		publication.document(&publication.document_path(page)?)
	}
}

impl StandardSiteQuery<'_, '_> {
	/// The `(rel, href)` of each link the page at route `page` carries: its
	/// publication's on every page it claims, the document's on a page its
	/// index knows.
	pub fn links(&self, page: &FwdPath) -> Vec<(&'static str, String)> {
		cfg_if! {
			if #[cfg(feature = "dag_cbor")] {
				let Some(publication) = self.publication(page) else {
					return Vec::new();
				};
				core::iter::once((
					"site.standard.publication",
					publication.publication.uri.to_string(),
				))
				.chain(self.document(page).map(|document| {
					("site.standard.document", document.uri.to_string())
				}))
				.collect()
			} else {
				let _ = page;
				Vec::new()
			}
		}
	}
}
