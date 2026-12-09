//! [`VisitRecorder`]: the control recording each page load of a site.
use crate::prelude::*;
use beet_core::prelude::*;

/// The hidden control recording each page load, mounted once in a site's
/// layout so it is on every content page: a `<beet-visit>` that posts to
/// [`RecordVisit`] on [`IslandControl::PAGE_LOAD`], dispatched once as a
/// served document loads and once per navigation a booted tab commits,
/// never for an adoption, a repaint or a move through history.
///
/// Its answer lands in the page's `visits` island ([`Self::ISLAND`]) where
/// the page holds one, so a home page shows the count its own load
/// committed, and where it holds none the request asks for no fragment and
/// swaps nothing. One request per load either way.
///
/// ```html
/// <PageShell flow=ShellFlow::Document>
/// 	<main><slot/></main>
/// 	<VisitRecorder/>
/// </PageShell>
/// ```
///
/// Browser only: a terminal records at its navigator instead
/// ([`RecordVisit`]), and the element renders nothing.
#[template]
pub fn VisitRecorder() -> impl Bundle {
	rsx! {
		<beet-visit hidden {OnSpawn::new(|entity: &mut EntityWorldMut| {
			VisitRecorder::control().insert(entity, None);
		})}/>
	}
}

impl VisitRecorder {
	/// The name of the island a page shows its committed count in.
	pub const ISLAND: &'static str = "visits";

	/// The recorder's fixi options.
	pub fn control() -> IslandControl {
		IslandControl {
			action: Some(RecordVisit::PATH.into()),
			method: IslandMethod::Post,
			trigger: Some(IslandControl::PAGE_LOAD.into()),
			target: Some(format!("beet-island[name={}]", Self::ISLAND).into()),
			optional_target: true,
			swap: IslandSwap::InnerHtml,
			..default()
		}
	}
}
