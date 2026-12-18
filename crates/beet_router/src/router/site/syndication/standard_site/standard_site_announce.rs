//! `<StandardSiteAnnounce/>`: a published post announced on Bluesky.
use super::publishing::*;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The announcement sequence, run after `<StandardSitePublish/>`: every
/// announced page's Bluesky post converged on what the page says, a first
/// announcement posted for each page `--announce` names, each document
/// pointed at its post; then the reposts, converged for every `auto_repost`
/// account credited on an announced document of each publication.
///
/// An announcement is what its page says: its text the page's description,
/// its links, mentions and hashtags made live, its `createdAt` the page's
/// `created`, and its embed a link card of the canonical url, the title and
/// description, the page's social card as its thumb (never its raw image, so
/// every preview wears the one frame), and strong refs to the document and
/// the publication, which Bluesky hydrates the card from. A run rewrites a
/// post differing from its page in place (`putRecord`), `createdAt` included,
/// since the author is in charge; Bluesky's AppView ignores an edit, so the
/// repo is accurate and an AppView may catch up. A text over a Bluesky
/// post's 300 graphemes refuses the run before any write, dry run included,
/// and `beet check` flags such a description beforehand.
///
/// An announcement is identified by the url its card embeds, followed
/// through the site's `<Redirect>`s, so a renamed file or slug edits its
/// announcement rather than posting a second, and a run interrupted after
/// the post resumes by pointing the document at it. The card's refs are
/// compared by uri, as Bluesky resolves them, so the document taking up the
/// post never rewrites it. A first announcement Bluesky would label archived
/// by accident refuses the run, see
/// [`Publishing::refuse_accidental_archive`]. A repost is found by its
/// subject, and only reposts of a publication's announcements are ever the
/// run's, an author's own reposts staying theirs.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn StandardSiteAnnounce(
	publish: Params<StandardSiteWriteParams>,
	announce: Params<StandardSiteAnnounceParams>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let ActionContext { caller, mut input } = cx;
	let world = caller.world().clone();
	let dry_run = publish.0.dry_run;
	let announce = announce.0;
	let site = PublishingSite::resolve(&caller)
		.await?
		.in_run(&mut input, dry_run);
	// every named page checked first, so one refused refuses before any write
	let named = announce
		.announce
		.iter()
		.map(|slug| {
			site.announcement(slug)?;
			site.page(slug).map(|(_, page)| page.path.clone())
		})
		.collect::<Result<Vec<_>>>()?;
	site.refuse_accidental_archives(&announce, Timestamp::now())
		.await?;
	for publishing in &site.publications {
		let mut records = publishing.records().await?;
		let posts = publishing.pds.list::<FeedPost>().await?;
		for page in &publishing.pages {
			let first = named.contains(&page.path);
			let Some(document) = publishing.published(&records, page)?.cloned()
			else {
				if first {
					bevybail!(
						"`{}` has no document to announce: publish it first, \
						 `--only={}`",
						page.path,
						page.path
					);
				}
				continue;
			};
			let existing = publishing.announced(&records, page, &posts)?;
			if existing.is_none() && !first {
				continue;
			}
			let post = StandardSiteAnnounce::converge(
				publishing,
				&records,
				page,
				&document,
				existing.as_ref(),
			)
			.await?;
			if document.value.bsky_post_ref.as_ref() == Some(&post) {
				continue;
			}
			let announced = StandardSiteDocument {
				bsky_post_ref: Some(post),
				..document.value.clone()
			};
			let written = publishing
				.pds
				.put(&Rkeyed::new(document.rkey().clone(), announced.clone()))
				.await?;
			info!("{}", ConvergeVerb::Updated.line(dry_run, &written.uri));
			// the reposts below read the document as it now stands
			if let Some(entry) = records
				.documents
				.iter_mut()
				.find(|entry| entry.uri == document.uri)
			{
				*entry = RecordEntry {
					uri: written.uri,
					cid: written.cid,
					value: announced,
				};
			}
		}
		StandardSiteAnnounce::reposts(
			&world, publishing, &records, &mut input, dry_run,
		)
		.await?;
	}
	Ok(Pass(input))
}

impl StandardSiteAnnounce {
	/// Converge the announcement of `document`, published off the listed
	/// page `page`, on what the page says: `existing` rewritten in place
	/// where it differs, else a post created. Answers the post as it stands.
	async fn converge(
		publishing: &Publishing,
		records: &StandardSiteRecords,
		page: &SyndicationPage,
		document: &RecordEntry<StandardSiteDocument>,
		existing: Option<&RecordEntry<FeedPost>>,
	) -> Result<StrongRef> {
		let publication = records.publication.as_ref().ok_or_else(|| {
			bevyhow!(
				"the public repo holds no publication at `{}`",
				publishing.url
			)
		})?;
		let canonical = publishing.canonical(&publishing.document_path(page)?);
		let thumb = publishing.card(&page.path).await?;
		let refs = vec![document.strong_ref(), publication.strong_ref()];
		// Bluesky resolves the refs by uri, so refs naming the same records
		// stand as written, else the post and its document would chase each
		// other's cids
		let refs = existing
			.and_then(|entry| entry.value.external())
			.map(|card| card.external.associated_refs)
			.filter(|written| {
				written
					.iter()
					.map(|r#ref| &r#ref.uri)
					.eq(refs.iter().map(|r#ref| &r#ref.uri))
			})
			.unwrap_or(refs);
		let card = EmbedExternal::new(External {
			uri: canonical,
			title: document.value.title.clone(),
			description: document.value.description.clone().unwrap_or_default(),
			thumb: thumb.as_ref().map(|thumb| thumb.blob_ref.clone()),
			associated_refs: refs,
		});
		let text =
			RichText::resolve(Publishing::announcement(page)?, &default())
				.await?;
		let wanted = FeedPost {
			embed: Some(card.into_union()?),
			..FeedPost::new(text, Publishing::announced_at(page)?)
		};
		let dry_run = publishing.pds.is_dry_run();
		if let Some(entry) = existing
			&& entry.value == wanted
		{
			info!("{}", ConvergeVerb::Unchanged.line(dry_run, &entry.uri));
			return Ok(entry.strong_ref());
		}
		if let Some(thumb) = &thumb {
			thumb.upload(&publishing.pds).await?;
		}
		match existing {
			Some(entry) => {
				info!(
					"`{}` announcement edited to {:?}",
					page.path, wanted.text
				);
				let written = publishing
					.pds
					.put(&Rkeyed::new(entry.rkey().clone(), wanted))
					.await?;
				info!("{}", ConvergeVerb::Updated.line(dry_run, &written.uri));
				Ok(written)
			}
			None => {
				info!("`{}` announces as {:?}", page.path, wanted.text);
				Publishing::create(
					&publishing.pds,
					Rkeyed::new(Tid::now().into(), wanted),
				)
				.await
			}
		}
	}

	/// Converge the reposts of every announced document by each
	/// `auto_repost` account it credits, the announcing account aside, each
	/// account's public repo the dry one `request` carries when `dry_run`.
	async fn reposts(
		world: &AsyncWorld,
		publishing: &Publishing,
		records: &StandardSiteRecords,
		request: &mut Request,
		dry_run: bool,
	) -> Result {
		let announced = records
			.documents
			.iter()
			.filter_map(|entry| {
				entry
					.value
					.bsky_post_ref
					.clone()
					.map(|post| (post, entry.value.contributors.clone()))
			})
			.collect::<Vec<_>>();
		let announcing = publishing.pds.did().clone();
		let reposters = world
			.with_state::<Query<(Entity, &AtprotoAccount)>, _>(
				move |accounts| {
					accounts
						.iter()
						.filter(|(_, account)| {
							account.auto_repost()
								&& account.did() != &announcing
						})
						.map(|(entity, account)| {
							(entity, account.did().clone())
						})
						.collect::<Vec<_>>()
				},
			)
			.await;
		let announcements = announced
			.iter()
			.map(|(post, _)| post.uri.clone())
			.collect::<HashSet<_>>();
		for (account, did) in reposters {
			let subjects = announced
				.iter()
				.filter(|(_, contributors)| {
					contributors
						.iter()
						.any(|contributor| contributor.did == did)
				})
				.map(|(post, _)| post.clone())
				.collect::<Vec<_>>();
			if subjects.is_empty() {
				continue;
			}
			let pds = world
				.with(move |world: &mut World| {
					PdsQuery::resolve(world, account)
				})
				.await?
				.xmap(|pds| DryRunRepos::resolve(request, pds, dry_run));
			// an existing repost is kept as it is, since its time is its own
			let existing = pds.list::<FeedRepost>().await?;
			let wanted = subjects.into_iter().map(|subject| {
				existing
					.iter()
					.find(|entry| entry.value.subject.uri == subject.uri)
					.map(|entry| entry.clone().into_rkeyed())
					.unwrap_or_else(|| {
						Rkeyed::new(
							Tid::now().into(),
							FeedRepost::new(subject, Timestamp::now()),
						)
					})
			});
			let scope = announcements.clone();
			pds.converge(
				wanted.collect::<Vec<_>>(),
				&Converge::default().with_scope(move |repost: &FeedRepost| {
					scope.contains(&repost.subject.uri)
				}),
			)
			.await?
			.xref()
			.xmap(Publishing::log);
		}
		Ok(())
	}
}
