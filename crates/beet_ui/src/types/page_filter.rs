//! [`PageFilter`]: which pages a process serves and lists, by its stage and
//! what its package asks of drafts ([`DraftPolicy`]).
use crate::prelude::*;
use beet_core::prelude::*;

/// Whether a production process shows [`draft`](DocMeta::draft) documents,
/// which it hides by default. A package whose readers are its writers, ie a
/// board of what is being worked on, asks for them in its entry:
///
/// ```bsx
/// <DraftPolicy in_production=true/>
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Resource, Reflect)]
#[reflect(Resource, Default)]
pub struct DraftPolicy {
	/// Whether drafts are served, and listed where a reader browses.
	pub in_production: bool,
}

/// Which pages this process shows: every one outside production, so whoever
/// works on a site finds what they are working on. A production process hides
/// drafts, unless its [`DraftPolicy`] asks for them, and lists no
/// [`Unlisted`](RouteVisibility::Unlisted) page.
///
/// A syndicated listing, ie a sitemap or a feed, reads
/// [`RouteMeta::is_listed`] instead, which is the same in every process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageFilter {
	is_prod: bool,
	drafts: DraftPolicy,
}

impl PageFilter {
	/// The filter of a process that is in production or not, its package
	/// asking `drafts` of it.
	pub fn new(is_prod: bool, drafts: DraftPolicy) -> Self {
		Self { is_prod, drafts }
	}

	/// The filter of this process ([`BootstrapConfig::is_prod`]).
	pub fn of_process(drafts: DraftPolicy) -> Self {
		Self::new(BootstrapConfig::get().is_prod(), drafts)
	}

	/// The filter of this process over the package `world` runs.
	pub fn of(world: &World) -> Self {
		Self::of_process(world.get_resource().copied().unwrap_or_default())
	}

	/// Whether a document declaring `doc` is served: anything but a draft this
	/// process hides, which is answered as no document at all.
	pub fn serves(&self, doc: Option<&DocMeta>) -> bool {
		!self.is_prod
			|| self.drafts.in_production
			|| !doc.is_some_and(|doc| doc.draft)
	}

	/// Whether a reader browsing finds the page, ie it appears in a sidebar or
	/// a folder index: one this process [serves](Self::serves) and, in
	/// production, its route [`Public`](RouteVisibility::Public).
	pub fn browses(
		&self,
		route: Option<&RouteMeta>,
		doc: Option<&DocMeta>,
	) -> bool {
		self.serves(doc)
			&& (!self.is_prod
				|| route.is_none_or(|route| {
					route.visibility == RouteVisibility::Public
				}))
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Production hides a draft until its package asks for them, and an
	/// unlisted page from its listings alone. No syndicated listing names
	/// either.
	#[beet_core::test]
	fn hides_drafts_until_asked() {
		let draft = DocMeta {
			draft: true,
			..default()
		};
		let unlisted = RouteMeta {
			visibility: RouteVisibility::Unlisted,
			..default()
		};
		let asked = DraftPolicy {
			in_production: true,
		};
		for (filter, serves_draft, browses_unlisted) in [
			(PageFilter::new(false, default()), true, true),
			(PageFilter::new(true, default()), false, false),
			(PageFilter::new(true, asked), true, false),
		] {
			filter.serves(None).xpect_true();
			filter.browses(None, None).xpect_true();
			filter.serves(Some(&draft)).xpect_eq(serves_draft);
			filter.browses(None, Some(&draft)).xpect_eq(serves_draft);
			filter
				.browses(Some(&unlisted), None)
				.xpect_eq(browses_unlisted);
		}
		RouteMeta::is_listed(None, None).xpect_true();
		RouteMeta::is_listed(None, Some(&draft)).xpect_false();
		RouteMeta::is_listed(Some(&unlisted), None).xpect_false();
	}
}
