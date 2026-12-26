//! `<StandardSiteAnnounce/>`: what a publication announces, on Bluesky.
use super::publishing::*;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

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
/// links, mentions and hashtags made live, its `createdAt` the `created`, or
/// when it was posted where its folder says so ([`AnnounceDate`]), and
/// its embed a link card. A page's card is its canonical url, its title and
/// description, its social card as the thumb (never its raw image, so every
/// preview wears the one frame), and strong refs to the publication and,
/// for a dated page, its standard site document, which Bluesky hydrates the
/// card from; a folder index has no document. A document with no page
/// embeds its `link_url`, `video_url` or `image_url`, the first it declares,
/// with no thumb and no refs. A run rewrites a post differing from what it
/// announces in place (`putRecord`), `createdAt` and its reply included,
/// since the author is in charge; Bluesky's AppView ignores an edit, so
/// `--reannounce` deletes an announcement and posts it afresh, its posted
/// replies with it, where the app must show the change. An account's
/// announcements dated the same instant are a second apart in announcement
/// order ([`Announceable::offset`]), an AppView listing one post an author
/// dates an instant, and each new post takes a millisecond of its own in
/// that second, as an AppView keeps the instant of a deleted post. A text over a Bluesky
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
/// A backfill, an announcement dated more than
/// [`ARCHIVE_AFTER`](Publishing::ARCHIVE_AFTER) before the run, gains none.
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
	let reannounced = announce
		.reannounce
		.iter()
		.map(|name| site.announceable(name).map(|(_, item)| item.name.clone()))
		.collect::<Result<Vec<_>>>()?;
	let now = Timestamp::now();
	site.refuse_announcements(&announce, now).await?;
	for publishing in &site.publications {
		let mut records = publishing.records().await?;
		let posts = publishing.pds.list::<FeedPost>().await?;
		// each announcement as it stands, by name, with its reply
		let mut posted =
			HashMap::<FwdPath, (StrongRef, Option<ReplyRef>)>::default();
		// each announcement, the accounts it credits and its date, for the
		// reposts
		let mut credited = Vec::<Credited>::new();
		// the posts deleted to be posted afresh, whose reposts go with them
		let mut replaced = Vec::<AtUri>::new();
		for item in &publishing.announceables {
			// a posted reply to a reannounced post is reannounced with it
			let renewed = reannounced.contains(&item.name)
				|| item
					.thread
					.as_ref()
					.is_some_and(|root| reannounced.contains(root));
			let mut first = named.contains(&item.name);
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
			let mut existing = publishing.announced(&records, item, &posts)?;
			// the instant a deleted predecessor held, which an AppView keeps
			let mut predecessor = None;
			if renewed && let Some(entry) = existing.take() {
				predecessor = Timestamp::parse_iso8601(&entry.value.created_at);
				publishing
					.pds
					.delete_record(&FeedPost::COLLECTION, entry.rkey())
					.await?;
				info!("{}", ConvergeVerb::Removed.line(dry_run, &entry.uri));
				replaced.push(entry.uri.clone());
				first = true;
			}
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
			// its key says when it was posted, minted now for a new one
			let tid = match &existing {
				Some(entry) => Tid::parse(entry.rkey().as_str())?,
				None => Tid::now(),
			};
			let announced = Publishing::announced_at(item, tid)?;
			let post = StandardSiteAnnounce::converge(
				publishing,
				&records,
				item,
				document.as_ref(),
				existing.as_ref(),
				tid,
				announced,
				predecessor,
				reply.clone(),
			)
			.await?;
			posted.insert(item.name.clone(), (post.clone(), reply));
			credited.push(Credited {
				post: post.clone(),
				accounts: publishing
					.contributors(&world, &item.name, &item.meta)
					.await?
					.into_iter()
					.map(|contributor| contributor.did)
					.collect(),
				announced,
			});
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
			&replaced,
			now,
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
	/// where it differs, else a post created at the key `tid`, dated
	/// `announced` and replying where `reply` names a thread, never at the
	/// instant a deleted `predecessor` held. Answers the post as it stands.
	async fn converge(
		publishing: &Publishing,
		records: &StandardSiteRecords,
		item: &Announceable,
		document: Option<&RecordEntry<StandardSiteDocument>>,
		existing: Option<&RecordEntry<FeedPost>>,
		tid: Tid,
		announced: Timestamp,
		predecessor: Option<Timestamp>,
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
		let created_at = match item.date {
			AnnounceDate::Created => Self::created_at(
				announced,
				existing.and_then(|entry| {
					Timestamp::parse_iso8601(&entry.value.created_at)
				}),
				predecessor,
			),
			// an instant of its own already, never one a deleted post held
			AnnounceDate::Posted => announced,
		};
		let wanted = FeedPost {
			embed: Some(card.into_union()?),
			reply,
			..FeedPost::new(text, created_at)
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
					Rkeyed::new(tid.into(), wanted),
				)
				.await
			}
		}
	}

	/// The `createdAt` of an announcement dated when its item was written,
	/// `at`: the second is the content's, the millisecond the post's own. An AppView lists one post
	/// an author dates an instant, and keeps the instant a deleted post held,
	/// so a new post takes a millisecond that is never 0, as a date's start
	/// is, nor its deleted `predecessor`'s, and a `posted` one in `at`'s
	/// second stands as written.
	fn created_at(
		at: Timestamp,
		posted: Option<Timestamp>,
		predecessor: Option<Timestamp>,
	) -> Timestamp {
		let second = at.millis().div_euclid(1000) * 1000;
		if let Some(posted) = posted
			&& posted.millis().div_euclid(1000) * 1000 == second
		{
			return posted;
		}
		let taken = predecessor
			.map(|predecessor| predecessor.millis().rem_euclid(1000));
		let mut millis = Timestamp::now().millis().rem_euclid(999) + 1;
		if Some(millis) == taken {
			millis = millis % 999 + 1;
		}
		Timestamp::from_millis(second + millis)
	}

	/// Converge the reposts of each of `announced`'s announcements by each
	/// `auto_repost` account it credits, the announcing account and those
	/// publishing an `enclosing` publication aside, each account's public
	/// repo the dry one `request` carries when `dry_run`. A backfill, an
	/// announcement dated more than [`Publishing::ARCHIVE_AFTER`] before
	/// `now`, gains no repost, a repost being dated when made and so
	/// surfacing it in followers' feeds as news; one it has stays. A repost
	/// of a `replaced` post is removed.
	async fn reposts(
		world: &AsyncWorld,
		publishing: &Publishing,
		enclosing: &[Did],
		announced: &[Credited],
		replaced: &[AtUri],
		now: Timestamp,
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
			.map(|credited| credited.post.uri.clone())
			.collect::<HashSet<_>>();
		let backfill = |credited: &Credited| {
			now.millis() - credited.announced.millis()
				> Publishing::ARCHIVE_AFTER.as_millis() as i64
		};
		for (account, did) in reposters {
			let subjects = announced
				.iter()
				.filter(|credited| credited.accounts.contains(&did))
				.collect::<Vec<_>>();
			if subjects.is_empty() && replaced.is_empty() {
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
			// a repost of a post just deleted goes with it, never only
			// reported as an orphan
			for entry in existing
				.iter()
				.filter(|entry| replaced.contains(&entry.value.subject.uri))
			{
				pds.delete_record(&FeedRepost::COLLECTION, entry.rkey())
					.await?;
				info!("{}", ConvergeVerb::Removed.line(dry_run, &entry.uri));
			}
			let wanted = subjects.into_iter().filter_map(|credited| {
				let subject = &credited.post;
				match existing
					.iter()
					.find(|entry| entry.value.subject.uri == subject.uri)
				{
					Some(entry) => entry.clone().into_rkeyed().xsome(),
					None if backfill(credited) => None,
					None => Rkeyed::new(
						Tid::now().into(),
						FeedRepost::new(subject.clone(), Timestamp::now()),
					)
					.xsome(),
				}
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

/// An announcement as the reposts read it: the post, the accounts it credits
/// and the instant it is dated.
struct Credited {
	post: StrongRef,
	accounts: Vec<Did>,
	announced: Timestamp,
}

#[cfg(test)]
mod test {
	use super::*;

	/// A post in its second keeps its instant; a new one takes a millisecond
	/// of that second that is never 0 nor its deleted predecessor's.
	#[beet_core::test]
	fn a_new_post_takes_a_millisecond_of_its_own() {
		let at = Timestamp::from_millis(10_000);
		let posted = Timestamp::from_millis(10_123);
		StandardSiteAnnounce::created_at(at, Some(posted), None)
			.xpect_eq(posted);
		for taken in 0..1000 {
			let predecessor = Timestamp::from_millis(10_000 + taken);
			let created = StandardSiteAnnounce::created_at(
				at,
				Some(Timestamp::from_millis(11_000)),
				Some(predecessor),
			)
			.millis();
			(created / 1000).xpect_eq(10);
			(created % 1000 != 0 && created != predecessor.millis())
				.xpect_true();
		}
	}
}
