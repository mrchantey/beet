//! `<StandardSitePublish/>`: the publication and its documents converged.
use super::publishing::*;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// The first step of a publish sequence: converge each publication record of
/// the site, then one standard site document per listed dated page it claims.
///
/// ```html
/// <Route path="publish" {(ExchangeSequence, StandardSiteRef($entity:standard_site))}>
/// 	<StandardSitePublish/>
/// 	<StandardSiteAnnounce/>
/// 	<StandardSiteIndexWrite/>
/// </Route>
/// ```
///
/// Each publication is written from its folder's declaration and index, the
/// theme its index is served under and the site's icon (the `<IconSet>`'s
/// 512, uploaded when its cid differs). The documents publish on purpose,
/// one page at a time, so a back catalogue drips out rather than landing at
/// once: every document already in a public repo is updated, a document is
/// created only for a page `--only` names or for every page under `--all`,
/// and the rest are left alone. A page renamed behind a `<Redirect>` updates
/// the record it was published as.
///
/// Each page in scope renders once inside [`LivePage::scoped`] with
/// [`FolderPublication::request`], its document rendered off the tree and,
/// when it differs from the record, the blobs it references uploaded before
/// the tree is released. Its contributors are its authors matched to the
/// declared accounts, and its announcement is the one the record already
/// carries. Every record is then converged at the rkey the public repo holds it at,
/// or a freshly minted TID. A document whose page is gone or became a draft
/// is an orphan, reported, and deleted under `--prune`; one merely outside
/// `--only` never is.
///
/// A publication moving to a folder above its own, ie a blog's folded into
/// the site's, is edited in place by `--adopt=<its old url>`: the record
/// keeps its rkey and takes the new url, name and description, and each
/// document keeps its rkey, its `path` rebased onto the new url, so its
/// canonical page, and so its announcement, is unchanged. Without it a run
/// refuses to create a publication beneath which the public repo already
/// holds one no folder declares, rather than leaving the old beside the new.
///
/// A run refuses before it reads a public repo, let alone writes to it, when
/// a page it names is a draft or missing, or when the text of an
/// announcement `--announce` names would be refused, and before it writes
/// when a first announcement would be archived by accident or would reply to
/// a folder index's announcement neither posted nor named (see
/// `<StandardSiteAnnounce/>`).
///
/// The public repo itself is the memory: every record carries its natural key, so
/// the step finds what an earlier run wrote by listing, and a run
/// interrupted anywhere resumes without writing anything twice.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn StandardSitePublish(
	publish: Params<StandardSiteWriteParams>,
	announce: Params<StandardSiteAnnounceParams>,
	/// Delete the documents whose page is gone or became a draft, rather
	/// than only reporting them.
	#[param]
	prune: bool,
	/// Publish the page at this route path, ie `blog/full-stack-bevy`,
	/// beside updating every document already published. Repeatable.
	#[param]
	only: Vec<String>,
	/// Publish every listed dated page.
	#[param]
	all: bool,
	/// Edit the publication record at this url, ie `https://beet.org/blog`,
	/// into the publication nearest above it, keeping its rkey and its
	/// documents'. Repeatable, once per moved publication.
	#[param]
	adopt: Vec<String>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let ActionContext { caller, mut input } = cx;
	let world = caller.world().clone();
	let site = PublishingSite::resolve(&caller)
		.await?
		.in_run(&mut input, publish.0.dry_run);
	// the named pages first, so a draft or a typo refuses the whole run
	// before a public repo is even read
	let named = only
		.iter()
		.map(|slug| site.page(slug).map(|(_, page)| page.route))
		.collect::<Result<Vec<_>>>()?;
	// and the announcements after it, so one too long to post refuses before
	// any document is written
	for slug in &announce.0.announce {
		site.announcement(slug)?;
	}
	// and an accidental archive or a reply with no root, reading the public
	// repos but writing nothing
	site.refuse_announcements(&announce.0, Timestamp::now())
		.await?;
	let adopted = StandardSitePublish::adopted(&site, &adopt)?;
	for publishing in &site.publications {
		let records = match adopted.get(&publishing.publication.path) {
			Some(from) => publishing.adopt(from).await?,
			None => {
				let records = publishing.records().await?;
				if records.publication.is_none() {
					StandardSitePublish::refuse_orphaned(&site, publishing)
						.await?;
				}
				records
			}
		};
		let uri =
			StandardSitePublish::publication(&caller, publishing, &records)
				.await?;
		let mut wanted = Vec::new();
		for page in &publishing.pages {
			let published = publishing.published(&records, page)?;
			if !(all || named.contains(&page.route) || published.is_some()) {
				continue;
			}
			wanted.push(
				StandardSitePublish::document(
					&world, publishing, &uri, page, published,
				)
				.await?,
			);
		}
		let scope = uri.clone();
		publishing
			.pds
			.converge(
				wanted,
				&Converge::default().with_prune(prune).with_scope(
					move |document: &StandardSiteDocument| {
						document.site.at_uri().as_ref() == Some(&scope)
					},
				),
			)
			.await?
			.xref()
			.xmap(Publishing::log);
	}
	Ok(Pass(input))
}

impl StandardSitePublish {
	/// Each url `adopt` names as the path of the publication adopting it, its
	/// nearest declared one above.
	///
	/// # Errors
	/// Errors on a url that does not parse, is beneath no publication of the
	/// site or is one's own, or when two name one publication.
	fn adopted(
		site: &PublishingSite,
		adopt: &[String],
	) -> Result<HashMap<FwdPath, Uri>> {
		let mut adopted = HashMap::<FwdPath, Uri>::default();
		for url in adopt {
			let from = Uri::parse(url.trim_end_matches('/'))?;
			let publishing = site.claiming(&from).ok_or_else(|| {
				bevyhow!(
					"`--adopt={url}` is beneath no publication of the site, \
					 which are at: {}",
					site.publications
						.iter()
						.map(|publishing| publishing.url.to_string())
						.collect::<Vec<_>>()
						.join(", ")
				)
			})?;
			if publishing.url == from {
				bevybail!(
					"`--adopt={url}` names the publication's own url: adopt \
					 the url it moved from"
				);
			}
			if let Some(earlier) =
				adopted.insert(publishing.publication.path.clone(), from)
			{
				bevybail!(
					"`--adopt` names both `{earlier}` and `{url}` for the \
					 publication at `{}`: one record becomes it",
					publishing.url
				);
			}
		}
		adopted.xok()
	}

	/// Refuse to create `publishing`'s record while its public repo holds a
	/// publication beneath it that no folder of `site` declares, which
	/// `--adopt` edits into it instead.
	async fn refuse_orphaned(
		site: &PublishingSite,
		publishing: &Publishing,
	) -> Result {
		let declared = site
			.publications
			.iter()
			.map(|publishing| publishing.url.clone())
			.collect::<Vec<_>>();
		let beneath = publishing
			.pds
			.list::<StandardSitePublication>()
			.await?
			.into_iter()
			.map(|entry| entry.value.url)
			.filter(|url| {
				!declared.contains(url)
					&& site.claiming(url).is_some_and(|claiming| {
						claiming.publication.path == publishing.publication.path
					})
			})
			.collect::<Vec<_>>();
		match beneath.first() {
			None => Ok(()),
			Some(url) => bevybail!(
				"{} holds the publication at `{url}`, beneath `{}` and \
				 declared by no folder: `--adopt={url}` edits it into this \
				 one, keeping its rkey and its documents'",
				publishing.pds.describe(),
				publishing.url
			),
		}
	}

	/// Converge `publishing`'s record, the one `records` hold or a new one,
	/// answering the address it lives at.
	async fn publication(
		caller: &AsyncEntity,
		publishing: &Publishing,
		records: &StandardSiteRecords,
	) -> Result<AtUri> {
		let existing = records.publication.as_ref();
		let rkey = existing
			.map(|entry| entry.rkey().clone())
			.unwrap_or_else(|| Tid::now().into());
		let icon = publishing.icon().await?;
		if let Some(icon) = &icon
			&& existing.and_then(|entry| entry.value.icon.as_ref())
				!= Some(&icon.blob_ref)
		{
			icon.upload(&publishing.pds).await?;
		}
		// the tones of the theme covering the folder's index, the one its
		// pages are served under, never the publishing verb's, which may sit
		// outside the served router
		let route = publishing.route;
		let tones = caller
			.world()
			.with(move |world: &mut World| {
				ThemeTones::of(world, route).cloned()
			})
			.await?;
		let record = StandardSitePublication::from_declaration(
			&publishing.publication,
			&publishing.package,
			&tones,
			icon.map(|icon| icon.blob_ref),
		)?;
		let url = publishing.url.clone();
		// an adopted record is wanted at its own rkey, so its old url leaves
		// it outside the scope's orphans
		publishing
			.pds
			.converge(
				[Rkeyed::new(rkey.clone(), record)],
				&Converge::default().with_scope(
					move |publication: &StandardSitePublication| {
						publication.url == url
					},
				),
			)
			.await?
			.xref()
			.xmap(Publishing::log);
		publishing
			.pds
			.uri(&StandardSitePublication::COLLECTION, &rkey)
			.xok()
	}

	/// The document the listed page `page` publishes as within the
	/// publication at `site`, at the rkey of the record it was `published`
	/// as, its referenced blobs uploaded when it differs from that record.
	async fn document(
		world: &AsyncWorld,
		publishing: &Publishing,
		site: &AtUri,
		page: &SyndicationPage,
		published: Option<&RecordEntry<StandardSiteDocument>>,
	) -> Result<Rkeyed<StandardSiteDocument>> {
		let rkey = published
			.map(|entry| entry.rkey().clone())
			.unwrap_or_else(|| Tid::now().into());
		let existing = published.map(|entry| entry.value.clone());
		let contributors = publishing
			.contributors(world, &page.path, &page.meta)
			.await?;
		let (publication, pds, site, page) = (
			publishing.publication.clone(),
			publishing.pds.clone(),
			site.clone(),
			page.clone(),
		);
		LivePage::scoped(
			&world.entity(publishing.router),
			publication.request(&page.path),
			async move |live| {
				let rendered = StandardSiteDocument::render(
					&publication,
					site,
					&page,
					&live,
				)
				.await?;
				let document = StandardSiteDocument {
					contributors,
					bsky_post_ref: existing
						.as_ref()
						.and_then(|existing| existing.bsky_post_ref.clone()),
					..rendered
				};
				// an unchanged document references blobs the public repo holds
				if existing.as_ref() != Some(&document) {
					let record = AtprotoValue::from_serde(&document)?
						.into_record(&StandardSiteDocument::COLLECTION)?;
					live.upload_blob_refs(&pds, &record).await?;
				}
				Rkeyed::new(rkey, document).xok()
			},
		)
		.await
	}
}
