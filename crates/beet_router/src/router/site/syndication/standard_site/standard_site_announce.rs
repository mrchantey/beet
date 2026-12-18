//! `<StandardSiteAnnounce/>`: what a publication announces, on Bluesky.
use super::publishing::*;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The announcement sequence, run after `<StandardSitePublish/>`: every
/// announcement of each publication converged on what it announces, a first
/// announcement posted for each one `--announce` names, each document pointed
/// at its post; then the reposts, converged for every `auto_repost` account
/// credited on an announcement of each publication.
///
/// A publication announces each listed folder index inside it, each listed
/// dated page, and each dated document no route serves ([`Announceable`]),
/// every folder index ahead of the items that may reply to it. An item whose
/// folder's index declares `threaded_announce` replies to the index's
/// announcement, its thread's root the index's own root where that replies
/// in turn; a first reply whose root is not posted refuses the run, naming
/// the index to announce too. `--announce` names a page by its route path,
/// `/` for the root's index, and a document with no page by its package
/// path.
///
/// An announcement is what it announces: its text the description, its
/// links, mentions and hashtags made live, its `createdAt` the `created`, and
/// its embed a link card. A page's card is its canonical url, its title and
/// description, its social card as the thumb (never its raw image, so every
/// preview wears the one frame), and strong refs to the publication and,
/// for a dated page, its standard site document, which Bluesky hydrates the
/// card from; a folder index has no document. A document with no page
/// embeds its `link_url`, `video_url` or `image_url`, the first it declares,
/// with no thumb and no refs. A run rewrites a post differing from what it
/// announces in place (`putRecord`), `createdAt` and its reply included,
/// since the author is in charge; Bluesky's AppView ignores an edit, so the
/// repo is accurate and an AppView may catch up. A text over a Bluesky
/// post's 300 graphemes refuses the run before any write, dry run included,
/// and `beet check` flags such a description beforehand.
///
/// An announcement is identified by the url its card embeds, followed
/// through the site's `<Redirect>`s, so a renamed file or slug edits its
/// announcement rather than posting a second, and a run interrupted after
/// the post resumes by pointing the document at it. The card's refs and the
/// reply's are compared by uri, as Bluesky resolves them, so the document
/// taking up the post, or a root's edit, never rewrites it. A first
/// announcement Bluesky would label archived by accident refuses the run,
/// see [`Publishing::refuse_accidental_archive`].
///
/// A repost is found by its subject, and only reposts of a publication's
/// announcements are ever the run's, an author's own reposts staying theirs.
/// An account never reposts the announcements of a publication nested in
/// one it publishes, so a folder published from its own account is never
/// syndicated by the site around it.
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
	// every named one checked first, so one refused refuses before any write
	let named = announce
		.announce
		.iter()
		.map(|name| {
			site.announcement(name)?;
			site.announceable(name).map(|(_, item)| item.name.clone())
		})
		.collect::<Result<Vec<_>>>()?;
	site.refuse_announcements(&announce, Timestamp::now())
		.await?;
	for publishing in &site.publications {
		let mut records = publishing.records().await?;
		let posts = publishing.pds.list::<FeedPost>().await?;
		// each announcement as it stands, by name, with its reply
		let mut posted =
			HashMap::<FwdPath, (StrongRef, Option<ReplyRef>)>::default();
		// each announcement and the accounts it credits, for the reposts
		let mut credited = Vec::<(StrongRef, Vec<Did>)>::new();
		for item in &publishing.announceables {
			let first = named.contains(&item.name);
			let document = match item.document_page() {
				Some(page) => {
					match publishing.published(&records, page)?.cloned() {
						Some(document) => Some(document),
						None if first => bevybail!(
							"`{}` has no document to announce: publish it \
							 first, `--only={}`",
							page.path,
							page.path
						),
						None => continue,
					}
				}
				None => None,
			};
			let existing = publishing.announced(&records, item, &posts)?;
			if existing.is_none() && !first {
				continue;
			}
			let reply = match &item.thread {
				Some(root) => {
					let (parent, parent_reply) =
						posted.get(root).cloned().ok_or_else(|| {
							let root = Announceable::label_of(root);
							bevyhow!(
								"`{}` replies to the announcement of its \
								 folder's index `{root}`, which is not posted: \
								 announce it too, `--announce={root}`",
								item.label()
							)
						})?;
					Some(ReplyRef {
						root: parent_reply
							.map(|reply| reply.root)
							.unwrap_or_else(|| parent.clone()),
						parent,
					})
				}
				None => None,
			};
			let post = StandardSiteAnnounce::converge(
				publishing,
				&records,
				item,
				document.as_ref(),
				existing.as_ref(),
				reply.clone(),
			)
			.await?;
			posted.insert(item.name.clone(), (post.clone(), reply));
			credited.push((
				post.clone(),
				publishing
					.contributors(&world, &item.name, &item.meta)
					.await?
					.into_iter()
					.map(|contributor| contributor.did)
					.collect(),
			));
			let Some(document) = document else {
				continue;
			};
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
			// a later item reads the document as it now stands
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
			&world,
			publishing,
			&site.enclosing(publishing),
			&credited,
			&mut input,
			dry_run,
		)
		.await?;
	}
	Ok(Pass(input))
}

impl StandardSiteAnnounce {
	/// Converge the announcement of `item`, its standard site `document`
	/// where it has one, on what it announces: `existing` rewritten in place
	/// where it differs, else a post created, replying where `reply` names a
	/// thread. Answers the post as it stands.
	async fn converge(
		publishing: &Publishing,
		records: &StandardSiteRecords,
		item: &Announceable,
		document: Option<&RecordEntry<StandardSiteDocument>>,
		existing: Option<&RecordEntry<FeedPost>>,
		reply: Option<ReplyRef>,
	) -> Result<StrongRef> {
		let url = publishing.url(item)?.ok_or_else(|| {
			bevyhow!(
				"`{}` has no page, and no `link_url`, `video_url` or \
				 `image_url` for its announcement to embed",
				item.label()
			)
		})?;
		let thumb = match &item.page {
			Some(page) => publishing.card(&page.path).await?,
			None => None,
		};
		// a page refs its publication and its document where it has one
		let refs = match &item.page {
			Some(_) => {
				let publication =
					records.publication.as_ref().ok_or_else(|| {
						bevyhow!(
							"the public repo holds no publication at `{}`",
							publishing.url
						)
					})?;
				document
					.map(RecordEntry::strong_ref)
					.into_iter()
					.chain([publication.strong_ref()])
					.collect::<Vec<_>>()
			}
			None => Vec::new(),
		};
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
		// and a reply naming the same posts stands, so a root's edit leaves
		// its replies be
		let reply = reply.map(|wanted| {
			existing
				.and_then(|entry| entry.value.reply.clone())
				.filter(|written| {
					written.root.uri == wanted.root.uri
						&& written.parent.uri == wanted.parent.uri
				})
				.unwrap_or(wanted)
		});
		let card = EmbedExternal::new(External {
			uri: url,
			title: document
				.map(|document| document.value.title.to_string())
				.or_else(|| item.meta.title.clone())
				.unwrap_or_else(|| item.label()),
			description: document
				.map(|document| document.value.description.clone())
				.unwrap_or_else(|| item.meta.description.clone())
				.unwrap_or_default(),
			thumb: thumb.as_ref().map(|thumb| thumb.blob_ref.clone()),
			associated_refs: refs,
		});
		let text =
			RichText::resolve(Publishing::announcement(item)?, &default())
				.await?;
		let wanted = FeedPost {
			embed: Some(card.into_union()?),
			reply,
			..FeedPost::new(text, Publishing::announced_at(item)?)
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
					item.label(),
					wanted.text
				);
				let written = publishing
					.pds
					.put(&Rkeyed::new(entry.rkey().clone(), wanted))
					.await?;
				info!("{}", ConvergeVerb::Updated.line(dry_run, &written.uri));
				Ok(written)
			}
			None => {
				info!("`{}` announces as {:?}", item.label(), wanted.text);
				Publishing::create(
					&publishing.pds,
					Rkeyed::new(Tid::now().into(), wanted),
				)
				.await
			}
		}
	}

	/// Converge the reposts of each of `announced`'s announcements by each
	/// `auto_repost` account it credits, the announcing account and those
	/// publishing an `enclosing` publication aside, each account's public
	/// repo the dry one `request` carries when `dry_run`.
	async fn reposts(
		world: &AsyncWorld,
		publishing: &Publishing,
		enclosing: &[Did],
		announced: &[(StrongRef, Vec<Did>)],
		request: &mut Request,
		dry_run: bool,
	) -> Result {
		let mut excluded = enclosing.to_vec();
		excluded.push(publishing.pds.did().clone());
		let reposters = world
			.with_state::<Query<(Entity, &AtprotoAccount)>, _>(
				move |accounts| {
					accounts
						.iter()
						.filter(|(_, account)| {
							account.auto_repost()
								&& !excluded.contains(account.did())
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
				.filter(|(_, credited)| credited.contains(&did))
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
