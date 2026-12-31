//! What every publish step resolves before it acts.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::exports::bytes::Bytes;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;

/// The `--dry-run` every step writing to a public repo or the index takes.
#[derive(Reflect)]
pub(crate) struct StandardSiteWriteParams {
	/// Run against a dry repo per account ([`DryRunPds`]), writing and
	/// uploading nothing: each step reads what the steps before it would have
	/// written, so every line is the one a run would log, worded as what it
	/// would do, ie `would create`.
	pub dry_run: bool,
}

/// The `--announce` the announce step acts on and the publish step checks
/// before it writes, so an announcement that would be refused refuses the
/// whole run.
#[derive(Reflect)]
pub(crate) struct StandardSiteAnnounceParams {
	/// Give what the publication announces at this name its first
	/// announcement: a page by its route path, ie `blog/full-stack-bevy` or
	/// `presentations` for a folder's index (`/` for the root's), a document
	/// with no page by its package path, ie `routes/talks/1-intro.md`.
	/// Repeatable; an announced one converges whether named or not.
	pub announce: Vec<String>,
	/// Delete the announcement at this name and post it afresh, its replies
	/// with it, named as `--announce` names: the AppView ignores an edited
	/// `createdAt`, so a post it collapsed or dated wrongly shows anew only
	/// as a new record. Repeatable.
	pub reannounce: Vec<String>,
	/// Create an announcement Bluesky would label archived, its page's
	/// `created` more than 23 and less than 48 hours ago, rather than
	/// refusing it as a stale day written by accident.
	pub allow_recent_archive: bool,
}

/// A site's publications as its publish steps see them: the [`StandardSite`]
/// a step's [`StandardSiteRef`] names, the store its index lives in, and each
/// publication its folders declare.
#[derive(Clone)]
pub(super) struct PublishingSite {
	/// The declaration's entity.
	pub entity: Entity,
	/// The declaration.
	pub declaration: StandardSite,
	/// The store the declaration resolves by ancestry, where its index lives.
	pub store: BlobStore,
	/// Each publication, ordered by path.
	pub publications: Vec<Publishing>,
}

/// One publication as its publish steps see it: the folder declaring it, the
/// account's public repo, and the listed dated pages it claims, each a
/// document.
#[derive(Clone)]
pub(super) struct Publishing {
	/// The route serving the folder's index, which declares the publication.
	pub route: Entity,
	/// The entity owning the url space the pages render in.
	pub router: Entity,
	/// The publication.
	pub publication: FolderPublication,
	/// The public repo the publication and its documents live in.
	pub pds: Pds,
	/// The site identity every url resolves against.
	pub package: RuntimeConfig,
	/// The publication's url, its natural key.
	pub url: Uri,
	/// The listed dated pages the publication claims, those beneath its
	/// folder and no nearer publication's, in route-tree order, each a
	/// document. A folder's index is none, whatever its `created`.
	pub pages: Vec<SyndicationPage>,
	/// Everything the publication announces, each folder index ahead of the
	/// items that may reply to it, see [`Announceable`].
	pub announceables: Vec<Announceable>,
	/// The route paths of the drafts the publication would claim, which a
	/// run refuses to name.
	pub drafts: Vec<FwdPath>,
	/// Each page renamed within the publication, as the document path a
	/// `<Redirect>` sends to and the one it was renamed from.
	renames: Vec<(SmolStr, SmolStr)>,
	/// The world's `<IconSet>`, as the store it resolves and its 512's path.
	icon: Option<(BlobStore, FwdPath)>,
	/// The store the world's `<SocialCards>` set is derived in.
	cards: Option<BlobStore>,
}

/// One thing a publication announces on Bluesky, each its own post: a listed
/// folder index, a listed dated page, or a dated document with no page.
///
/// A folder index's announcement embeds its page and refs the publication
/// alone, having no standard site document; a dated page's refs its
/// document too; a document with no page embeds its `href` as a plain link
/// card ([`FolderEntry::link`]). Where its folder's index declares
/// `threaded_announce` ([`FolderMeta`]), an item's announcement replies to
/// the index's.
#[derive(Debug, Clone)]
pub(super) struct Announceable {
	/// What `--announce` names it by: its page's route path, ie
	/// `blog/full-stack-bevy`, empty for the root's index, else its package
	/// path, ie `routes/talks/1-intro.md`.
	pub name: FwdPath,
	/// Its metadata: its announcement's text is the `description`, its date
	/// the `created`.
	pub meta: DocMeta,
	/// Who it credits.
	pub credits: Credits,
	/// Its page, `None` for a document no route serves.
	pub page: Option<SyndicationPage>,
	/// The package document, `None` for a page serving none.
	pub document: Option<FwdPath>,
	/// The name of the folder index whose announcement this one replies to,
	/// its folder's where that threads and is announced beside it.
	pub thread: Option<FwdPath>,
	/// What dates its announcement, as its folder's index declares.
	pub date: AnnounceDate,
	/// How far past the instant its `created` begins its announcement is
	/// dated, setting it apart from its account's others dated that instant
	/// ([`Publishing::announced_at`]). Zero where it is dated as posted.
	pub offset: Duration,
}

impl Announceable {
	/// Whether this is a folder's index ([`FolderMeta::is_index`]).
	pub fn is_folder_index(&self) -> bool {
		self.document.as_ref().is_some_and(FolderMeta::is_index)
	}

	/// The page this is published from as a standard site document, `None`
	/// for a folder index or a document with no page.
	pub fn document_page(&self) -> Option<&SyndicationPage> {
		self.page.as_ref().filter(|_| !self.is_folder_index())
	}

	/// The name as a line of the log reads it, `/` for the root's index.
	pub fn label(&self) -> String { Self::label_of(&self.name) }

	/// `name` as a line of the log reads it, `/` for the root's index.
	pub fn label_of(name: &FwdPath) -> String {
		match name.is_empty() {
			true => "/".into(),
			false => name.to_string(),
		}
	}
}

/// A derived image a record embeds: its bytes and the blob they upload as.
pub(super) struct DerivedImage {
	/// Its path in the package.
	path: FwdPath,
	/// The image.
	pub bytes: Bytes,
	/// What uploading it answers, computed locally.
	pub blob_ref: BlobRef,
}

impl DerivedImage {
	/// The image at `path` in `store`, an error naming the step that derives
	/// it when absent.
	async fn read(store: &BlobStore, path: &FwdPath) -> Result<Self> {
		let Some(bytes) = store.try_get(path).await? else {
			bevybail!(
				"`{path}` is not derived yet: the `assets` verb's `<Derive/>` \
				 writes it"
			);
		};
		let media_type = path.media_type().ok_or_else(|| {
			bevyhow!("`{path}` has no extension naming its format")
		})?;
		Self {
			path: path.clone(),
			blob_ref: BlobRef::of(&bytes, media_type),
			bytes,
		}
		.xok()
	}

	/// Upload the image to `pds`.
	pub async fn upload(&self, pds: &Pds) -> Result {
		pds.upload_file(
			&self.path,
			self.bytes.clone(),
			self.blob_ref.mime_type.clone(),
		)
		.await?;
		Ok(())
	}
}

impl PublishingSite {
	/// The site the publish step `caller` acts on, named by the
	/// [`StandardSiteRef`] on the step or an ancestor, each publication's
	/// public repo its account's.
	pub async fn resolve(caller: &AsyncEntity) -> Result<Self> {
		caller
			.with_world(|world: &mut World, step: Entity| {
				let entity = world
					.with_state::<AncestorQuery<&StandardSiteRef>, _>(|refs| {
						refs.get(step).map(|reference| reference.0)
					})
					.map_err(|_| {
						bevyhow!(
							"publish step {step} names no standard site: \
							 spread `{{StandardSiteRef($entity:standard_site)}}` \
							 on it or an ancestor"
						)
					})?;
				let publications = world
					.with_state::<FolderPublicationQuery, _>(|query| {
						query.all(entity)
					})?
					.into_iter()
					.map(|(route, publication)| {
						let pds =
							StandardSite::account_pds(world, &publication)?;
						(route, publication, pds).xok()
					})
					.collect::<Result<Vec<_>>>()?;
				world.with_state::<PublishingQuery, _>(|query| {
					query.site(entity, publications)
				})
			})
			.await?
	}

	/// This site as the run `request` is writes it: each public repo the
	/// dry one the request carries when `dry_run` ([`DryRunRepos`]).
	pub fn in_run(mut self, request: &mut Request, dry_run: bool) -> Self {
		for publishing in &mut self.publications {
			publishing.pds =
				DryRunRepos::resolve(request, publishing.pds.clone(), dry_run);
		}
		self
	}

	/// The listed dated page at route `slug`, ie `blog/full-stack-bevy`, and
	/// the publication claiming it.
	///
	/// # Errors
	/// Errors naming a draft, which is never published, or naming no listed
	/// dated page of any publication, listing the pages that are.
	pub fn page(&self, slug: &str) -> Result<(&Publishing, &SyndicationPage)> {
		let route = FwdPath::new(slug.trim_matches('/'))?;
		for publishing in &self.publications {
			if let Some(page) =
				publishing.pages.iter().find(|page| page.path == route)
			{
				return Ok((publishing, page));
			}
		}
		if self
			.publications
			.iter()
			.any(|publishing| publishing.drafts.contains(&route))
		{
			bevybail!("`{route}` is a draft, and a draft is never published");
		}
		bevybail!(
			"`{route}` names no listed dated page of a publication, the pages \
			 are: {}",
			self.publications
				.iter()
				.flat_map(|publishing| &publishing.pages)
				.map(|page| page.path.to_string())
				.collect::<Vec<_>>()
				.join(", ")
		)
	}

	/// What a publication announces at `name`, ie `blog/full-stack-bevy`,
	/// `presentations`, `/` for the root's index, or a package path for a
	/// document with no page, and the publication announcing it.
	///
	/// # Errors
	/// Errors naming a draft, or naming nothing announced, listing what is.
	pub fn announceable(
		&self,
		name: &str,
	) -> Result<(&Publishing, &Announceable)> {
		let name = FwdPath::new(name.trim_matches('/'))?;
		for publishing in &self.publications {
			if let Some(item) = publishing
				.announceables
				.iter()
				.find(|item| item.name == name)
			{
				return Ok((publishing, item));
			}
		}
		if self
			.publications
			.iter()
			.any(|publishing| publishing.drafts.contains(&name))
		{
			bevybail!("`{name}` is a draft, and a draft is never announced");
		}
		bevybail!(
			"`{name}` names nothing a publication announces, which are: {}",
			self.publications
				.iter()
				.flat_map(|publishing| &publishing.announceables)
				.map(Announceable::label)
				.collect::<Vec<_>>()
				.join(", ")
		)
	}

	/// The text announcing what a publication announces at `name`, its
	/// description.
	///
	/// # Errors
	/// Errors as [`announceable`](Self::announceable) and
	/// [`Publishing::announcement`] do.
	pub fn announcement(&self, name: &str) -> Result<String> {
		let (_, item) = self.announceable(name)?;
		Publishing::announcement(item)
	}

	/// Refuse a first announcement `--announce` names that would be created
	/// archived by accident ([`Publishing::refuse_accidental_archive`]), or
	/// that would reply to its folder index's announcement where that is
	/// neither posted nor named. One already announced is exempt, an edit's
	/// `createdAt` being ignored by the AppView. Refuse a `--reannounce`
	/// naming one not yet announced, or one it would post archived by
	/// accident. Reads each public repo, writing nothing.
	pub async fn refuse_announcements(
		&self,
		announce: &StandardSiteAnnounceParams,
		now: Timestamp,
	) -> Result {
		let named = announce
			.announce
			.iter()
			.map(|name| FwdPath::new(name.trim_matches('/')))
			.collect::<Result<Vec<_>>>()?;
		for name in &announce.announce {
			let (publishing, item) = self.announceable(name)?;
			let archived = !announce.allow_recent_archive
				&& Publishing::refuse_accidental_archive(item, now).is_err();
			let orphaned = item
				.thread
				.as_ref()
				.filter(|root| !named.contains(root))
				.and_then(|root| {
					publishing
						.announceables
						.iter()
						.find(|other| &other.name == root)
				});
			if !archived && orphaned.is_none() {
				continue;
			}
			let records = publishing.records().await?;
			let posts = publishing.pds.list::<FeedPost>().await?;
			if publishing.announced(&records, item, &posts)?.is_some() {
				continue;
			}
			if archived {
				Publishing::refuse_accidental_archive(item, now)?;
			}
			if let Some(root) = orphaned
				&& publishing.announced(&records, root, &posts)?.is_none()
			{
				bevybail!(
					"`{}` replies to the announcement of its folder's index \
					 `{}`, which is not posted: announce it too, \
					 `--announce={}`",
					item.label(),
					root.label(),
					root.label()
				);
			}
		}
		for name in &announce.reannounce {
			let (publishing, item) = self.announceable(name)?;
			let records = publishing.records().await?;
			let posts = publishing.pds.list::<FeedPost>().await?;
			if publishing.announced(&records, item, &posts)?.is_none() {
				bevybail!(
					"`{}` has no announcement to post afresh: announce it, \
					 `--announce={}`",
					item.label(),
					item.label()
				);
			}
			if !announce.allow_recent_archive {
				Publishing::refuse_accidental_archive(item, now)?;
			}
		}
		Ok(())
	}

	/// The index of the site's publications as their public repos hold them,
	/// each document's former routes carried over from the committed index.
	pub async fn index(&self) -> Result<StandardSiteIndex> {
		let previous =
			StandardSite::previous(&self.declaration.derivation(), &self.store)
				.await?;
		let mut index = StandardSiteIndex::default();
		for publishing in &self.publications {
			let posts = publishing.pds.list::<FeedPost>().await?;
			let folders = publishing
				.announceables
				.iter()
				.filter(|item| item.is_folder_index())
				.filter_map(|item| item.page.as_ref())
				.map(|page| publishing.document_path(page))
				.collect::<Result<Vec<_>>>()?;
			if let Some(entry) = publishing.records().await?.index(
				publishing.publication.path.clone(),
				&previous,
				StandardSiteIndexFolder::announced(
					&posts,
					&publishing.url,
					&folders,
				),
			)? {
				index.publications.push(entry);
			}
		}
		index.xok()
	}

	/// The account of each publication whose folder encloses `publishing`'s,
	/// which never reposts its announcements: a folder published from its
	/// own account is never syndicated by the site around it.
	pub fn enclosing(&self, publishing: &Publishing) -> Vec<Did> {
		let path = &publishing.publication.path;
		self.publications
			.iter()
			.filter(|outer| {
				&outer.publication.path != path
					&& path.strip_prefix(&outer.publication.path).is_some()
			})
			.map(|outer| outer.pds.did().clone())
			.collect()
	}

	/// The publication `url` is beneath, its nearest declared one: what an
	/// earlier publication record at `url` becomes when adopted.
	pub fn claiming(&self, url: &Uri) -> Option<&Publishing> {
		self.publications
			.iter()
			.filter(|publishing| publishing.claims(url))
			.max_by_key(|publishing| publishing.url.as_str().len())
	}
}

impl Publishing {
	/// The publication's records as the public repo holds them.
	pub async fn records(&self) -> Result<StandardSiteRecords> {
		StandardSiteRecords::read(&self.pds, &self.url).await
	}

	/// The age past which Bluesky's app labels a post archived: its
	/// `createdAt` more than a day before it was indexed
	/// ([social-app](Self::ARCHIVE_BADGE)), less a margin for the run.
	pub const ARCHIVE_AFTER: Duration = Duration::from_secs(23 * 60 * 60);
	/// The age past which an archived announcement is meant.
	pub const ARCHIVE_INTENDED: Duration = Duration::from_secs(48 * 60 * 60);
	/// The line of Bluesky's app deciding the archived label.
	pub const ARCHIVE_BADGE: &'static str = "https://github.com/bluesky-social/social-app/blob/6471e809aa28f0319bde4aa1f362679e3723d298/src/view/com/post-thread/PostThreadItem.tsx#L779-L781";

	/// The text announcing `item`, its description.
	///
	/// # Errors
	/// Errors for an item with no description, and for a text over
	/// [`TextLimit::BSKY_POST_TEXT`], naming the post and its length.
	pub fn announcement(item: &Announceable) -> Result<String> {
		let text = item.meta.description.clone().ok_or_else(|| {
			bevyhow!(
				"page '{}' has no description, which its announcement's text is",
				item.label()
			)
		})?;
		let limit = TextLimit::BSKY_POST_TEXT;
		if let Some(length) = limit.exceeded_by(&text) {
			bevybail!(
				"the announcement of page '{}' is {} graphemes and {} bytes, \
				 over a Bluesky post's limit of {} graphemes and {} bytes: \
				 shorten its description",
				item.label(),
				length.graphemes,
				length.bytes,
				limit.graphemes,
				limit.bytes
			);
		}
		Ok(text)
	}

	/// The instant the announcement of `item` at the key `post` is dated,
	/// as its folder declares ([`AnnounceDate`]): when it was posted, which
	/// its key says, or [when it was written](Self::written_at).
	///
	/// # Errors
	/// Errors as [`written_at`](Self::written_at).
	pub fn announced_at(item: &Announceable, post: Tid) -> Result<Timestamp> {
		match item.date {
			AnnounceDate::Created => Self::written_at(item),
			AnnounceDate::Posted => post.timestamp().xok(),
		}
	}

	/// The instant `item` was written: the instant its `created` unit
	/// begins, past it by the item's [`offset`](Announceable::offset).
	///
	/// # Errors
	/// Errors for an item with no `created`.
	fn written_at(item: &Announceable) -> Result<Timestamp> {
		let start = item
			.meta
			.created
			.ok_or_else(|| {
				bevyhow!(
					"page '{}' has no `created` date, which its announcement \
					 is dated",
					item.label()
				)
			})?
			.timestamp()?;
		Ok(start + item.offset)
	}

	/// Refuse a first announcement of `item` Bluesky would label archived by
	/// accident: dated more than [`ARCHIVE_AFTER`](Self::ARCHIVE_AFTER) and
	/// less than [`ARCHIVE_INTENDED`](Self::ARCHIVE_INTENDED) before `now`,
	/// a current page whose `created` is a stale UTC day. Older is an
	/// intended archive, a back catalogue announced as it was written, and
	/// one dated as posted is never archived.
	///
	/// # Errors
	/// Errors naming the UTC day to write instead and the flag allowing it.
	pub fn refuse_accidental_archive(
		item: &Announceable,
		now: Timestamp,
	) -> Result {
		if item.date == AnnounceDate::Posted {
			return Ok(());
		}
		let created = Self::written_at(item)?;
		let age = now.millis() - created.millis();
		let (after, intended) = (
			Self::ARCHIVE_AFTER.as_millis() as i64,
			Self::ARCHIVE_INTENDED.as_millis() as i64,
		);
		if age <= after || age >= intended {
			return Ok(());
		}
		// the day whose start is under the margin, tomorrow in the last hour
		let day = Date::from(now + Duration::from_secs(60 * 60));
		bevybail!(
			"page '{}' would be announced {} hours after its `created` {}, \
			 which Bluesky's app labels archived (a post dated more than a day \
			 before it was indexed, {}): write `created = {day}`, the current \
			 UTC day, or pass `--allow-recent-archive` to mean it",
			item.label(),
			age / (60 * 60 * 1000),
			created.format_iso8601(),
			Self::ARCHIVE_BADGE,
		)
	}

	/// Every document path the page at `path` was renamed from, followed
	/// back through the site's `<Redirect>`s, nearest first.
	pub fn former_paths(&self, path: &str) -> Vec<SmolStr> {
		let mut former = Vec::<SmolStr>::new();
		let mut frontier = vec![SmolStr::from(path)];
		while let Some(to) = frontier.pop() {
			for (_, from) in
				self.renames.iter().filter(|(target, _)| *target == to)
			{
				if from != path && !former.contains(from) {
					former.push(from.clone());
					frontier.push(from.clone());
				}
			}
		}
		former
	}

	/// The announcement of `item` among `posts`, the account's: the post its
	/// document points at, else one whose card embeds one of its
	/// [`urls`](Self::urls), which a run interrupted between the post and the
	/// document leaves. `None` for one never announced.
	pub fn announced(
		&self,
		records: &StandardSiteRecords,
		item: &Announceable,
		posts: &[RecordEntry<FeedPost>],
	) -> Result<Option<RecordEntry<FeedPost>>> {
		if let Some(page) = item.document_page()
			&& let Some(post) = self
				.published(records, page)?
				.and_then(|document| document.value.bsky_post_ref.as_ref())
				.and_then(|post| {
					posts.iter().find(|entry| entry.uri == post.uri)
				}) {
			return Ok(Some(post.clone()));
		}
		let urls = self.urls(item)?;
		posts
			.iter()
			.find(|entry| {
				entry
					.value
					.external()
					.is_some_and(|card| urls.contains(&card.external.uri))
			})
			.cloned()
			.xok()
	}

	/// The url `item`'s announcement embeds: its page's canonical url, else
	/// its `href`, made absolute against the site. `None` for a document
	/// with no page and no url.
	pub fn url(&self, item: &Announceable) -> Result<Option<SmolStr>> {
		if let Some(page) = &item.page {
			return self.canonical(&self.document_path(page)?).xsome().xok();
		}
		match FolderEntry::link(&item.meta) {
			Some(href) if href.is_external() => {
				SmolStr::from(href.to_string()).xsome()
			}
			Some(href) => SmolStr::from(
				self.package.absolute_url(&href.to_string())?.to_string(),
			)
			.xsome(),
			None => None,
		}
		.xok()
	}

	/// Every url an announcement of `item` may embed: its
	/// [`url`](Self::url), and for a page each it was renamed from, followed
	/// back through the site's `<Redirect>`s.
	pub fn urls(&self, item: &Announceable) -> Result<Vec<SmolStr>> {
		let Some(page) = &item.page else {
			return self.url(item)?.into_iter().collect::<Vec<_>>().xok();
		};
		let path = self.document_path(page)?;
		core::iter::once(path.clone())
			.chain(self.former_paths(&path))
			.map(|path| self.canonical(&path))
			.collect::<Vec<_>>()
			.xok()
	}

	/// The records of the earlier publication at `from`, beneath this one,
	/// as this one's: each document's `path` rebased onto this publication's
	/// url, so the run edits each in place under its rkey, and the
	/// publication record written over at its own.
	///
	/// # Errors
	/// Errors when the public repo holds no publication at `from`, or already
	/// holds one at this url, which the adoption would leave beside it.
	pub async fn adopt(&self, from: &Uri) -> Result<StandardSiteRecords> {
		if self.records().await?.publication.is_some() {
			bevybail!(
				"{} already holds a publication at `{}`: adopting `{from}` would \
				 leave two",
				self.pds.describe(),
				self.url
			);
		}
		let mut records = StandardSiteRecords::read(&self.pds, from).await?;
		if records.publication.is_none() {
			bevybail!(
				"{} holds no publication at `{from}` to adopt",
				self.pds.describe()
			);
		}
		for entry in &mut records.documents {
			if let Some(path) = &entry.value.path {
				let canonical = format!("{from}{path}");
				let rebased = canonical
					.strip_prefix(self.url.as_str())
					.filter(|rebased| rebased.starts_with('/'))
					.ok_or_else(|| {
						bevyhow!("`{canonical}` is not beneath `{}`", self.url)
					})?;
				entry.value.path = Some(rebased.into());
			}
		}
		info!("adopting the publication at `{from}` as `{}`", self.url);
		records.xok()
	}

	/// Whether `url` is this publication's or beneath it.
	fn claims(&self, url: &Uri) -> bool {
		let own = self.url.as_str();
		url.as_str()
			.strip_prefix(own)
			.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
	}

	/// The publication's icon, the `<IconSet>`'s 512, `None` for a world
	/// declaring no set.
	pub async fn icon(&self) -> Result<Option<DerivedImage>> {
		match &self.icon {
			Some((store, path)) => {
				DerivedImage::read(store, path).await?.xmap(Some)
			}
			None => None,
		}
		.xok()
	}

	/// The social card the page at route `page` previews with, the root
	/// route's when the set holds no card of its own, `None` for a world
	/// declaring no set.
	pub async fn card(&self, page: &FwdPath) -> Result<Option<DerivedImage>> {
		let Some(store) = &self.cards else {
			return Ok(None);
		};
		let own = SocialCards::card(page);
		let path = match store.exists(&own).await? {
			true => own,
			false => SocialCards::card(&default()),
		};
		DerivedImage::read(store, &path).await?.xmap(Some).xok()
	}

	/// The document `path` the page at route `page` publishes at, ie
	/// `/blog/full-stack-bevy` in a publication of the whole site.
	pub fn document_path(&self, page: &SyndicationPage) -> Result<SmolStr> {
		self.publication.document_path(&page.path).ok_or_else(|| {
			bevyhow!(
				"page '{}' is not beneath the publication at '{}'",
				page.path,
				self.publication.path
			)
		})
	}

	/// The canonical page of the document at `path`.
	pub fn canonical(&self, path: &str) -> SmolStr {
		format!("{}{path}", self.url).into()
	}

	/// The record the page at route `page` was published as: the document at
	/// its path, else one at a path `<Redirect>`s renamed it from.
	pub fn published<'a>(
		&self,
		records: &'a StandardSiteRecords,
		page: &SyndicationPage,
	) -> Result<Option<&'a RecordEntry<StandardSiteDocument>>> {
		let path = self.document_path(page)?;
		records
			.document(&path)
			.or_else(|| {
				self.former_paths(&path)
					.iter()
					.find_map(|from| records.document(from))
			})
			.xok()
	}

	/// Write `record` at its rkey, logging it created, answering the version
	/// written. For a record no listing must look over, the converge's orphan
	/// pass being for a collection a publication owns.
	pub async fn create<T: AtprotoRecord>(
		pds: &Pds,
		record: Rkeyed<T>,
	) -> Result<StrongRef> {
		let strong_ref = pds.put(&record).await?;
		info!(
			"{}",
			ConvergeVerb::Created.line(pds.is_dry_run(), &strong_ref.uri)
		);
		strong_ref.xok()
	}

	/// Log each line of `report`, the lines a run prints whether dry or not.
	pub fn log(report: &ConvergeReport) {
		for line in report.to_string().lines() {
			info!("{line}");
		}
	}
}

/// What [`PublishingSite::resolve`] reads off the world.
#[derive(SystemParam)]
struct PublishingQuery<'w, 's> {
	sites: Query<'w, 's, &'static StandardSite>,
	stores: AncestorQuery<'w, 's, &'static BlobStore>,
	syndication: SyndicationQuery<'w, 's>,
	trees: AncestorQuery<'w, 's, &'static RouteTree>,
	routes: Query<'w, 's, (&'static PathPattern, &'static DocMeta)>,
	icon_sets: Query<'w, 's, (Entity, &'static IconSet)>,
	cards: Query<'w, 's, Entity, With<SocialCards>>,
	redirects: Query<'w, 's, (&'static RedirectTo, &'static PathPattern)>,
	linked: LinkedPackageQuery<'w, 's>,
	documents: DocumentPages<'w, 's>,
	types: Res<'w, AppTypeRegistry>,
}

impl PublishingQuery<'_, '_> {
	/// The site declared on `entity`, its `publications` each with the route
	/// declaring it and its public repo.
	fn site(
		&self,
		entity: Entity,
		publications: Vec<(Entity, FolderPublication, Pds)>,
	) -> Result<PublishingSite> {
		let declaration = self.sites.get(entity).cloned().map_err(|_| {
			bevyhow!(
				"entity {entity} is named as a standard site but has no \
				 `StandardSite`"
			)
		})?;
		let package = self.syndication.package().clone();
		let router = self.trees.get_entity(entity)?;
		let paths = publications
			.iter()
			.map(|(_, publication, _)| publication.path.clone())
			.collect::<Vec<_>>();
		// the publication claiming a route path, its nearest folder that is one
		let claimant = |path: &FwdPath| {
			paths
				.iter()
				.filter(|folder| path.strip_prefix(folder).is_some())
				.max_by_key(|folder| folder.as_str().len())
				.cloned()
		};
		let listed = self.syndication.listed(entity, &default())?;
		// every package document's frontmatter, none where no package is
		// linked, and the documents a route serves
		let mirrors = self.mirrors(entity)?;
		let served = self.documents.pages(router);
		// the package folder each publication's index document is in, which
		// claims the documents beneath it no route serves
		let folders = publications
			.iter()
			.filter_map(|(route, publication, _)| {
				let folder = self.documents.document(*route)?.parent()?;
				(folder, publication.path.clone()).xsome()
			})
			.collect::<Vec<_>>();
		let package_claimant = |document: &FwdPath| {
			folders
				.iter()
				.filter(|(folder, _)| document.strip_prefix(folder).is_some())
				.max_by_key(|(folder, _)| folder.as_str().len())
				.map(|(_, path)| path.clone())
		};
		let icon = self
			.icon_sets
			.iter()
			.next()
			.map(|(icon_entity, icon_set)| {
				self.stores.get(icon_entity).and_then(|store| {
					(store.clone(), icon_set.publication_icon()?).xok()
				})
			})
			.transpose()?;
		let cards = self
			.cards
			.iter()
			.next()
			.map(|cards| self.stores.get(cards).cloned())
			.transpose()?;
		let mut publications = publications
			.into_iter()
			.map(|(route, publication, pds)| {
				let claims = |path: &FwdPath| {
					claimant(path).as_ref() == Some(&publication.path)
				};
				let pages = listed
					.iter()
					.filter(|page| {
						page.meta.created.is_some()
							&& !page.is_folder_index()
							&& claims(&page.path)
					})
					.cloned()
					.collect();
				let announceables = self.announceables(
					entity,
					listed.iter().filter(|page| claims(&page.path)),
					mirrors.iter().filter(|mirror| {
						!served.contains_key(mirror.path())
							&& package_claimant(mirror.path()).as_ref()
								== Some(&publication.path)
					}),
					&mirrors,
				)?;
				let drafts = self
					.routes
					.iter()
					.filter(|(_, meta)| meta.draft)
					.map(|(pattern, _)| pattern.annotated_path().clone())
					.filter(|path| claims(path))
					.collect();
				let renames = self
					.redirects
					.iter()
					.filter_map(|(redirect, pattern)| {
						let location = redirect.location(pattern);
						// a target climbing out of the site names no document
						let to = (!location.is_external())
							.then(|| location.fwd_path().ok())
							.flatten()?;
						(claims(&to) && claims(pattern.annotated_path()))
							.then_some(())?;
						(
							publication.document_path(&to)?,
							publication
								.document_path(pattern.annotated_path())?,
						)
							.xmap(Some)
					})
					.collect();
				Publishing {
					route,
					router,
					url: publication.url(&package)?,
					publication,
					pds,
					package: package.clone(),
					pages,
					announceables,
					drafts,
					renames,
					icon: icon.clone(),
					cards: cards.clone(),
				}
				.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		Self::spread(&mut publications)?;
		PublishingSite {
			entity,
			store: self.stores.get(entity)?.clone(),
			declaration,
			publications,
		}
		.xok()
	}

	/// The frontmatter of each document of the package linked at `entity`,
	/// its entry aside, none where no package is linked.
	fn mirrors(&self, entity: Entity) -> Result<Vec<FrontmatterMirror>> {
		let Ok(linked) = self.linked.get(entity) else {
			return Ok(Vec::new());
		};
		let (package, registry) = (linked.package(), self.types.read());
		package
			.files()
			.scenes()
			.filter(|(document, _)| *document != package.entry())
			.map(|(document, scene)| {
				FrontmatterMirror::new(document.clone(), &scene.meta, &registry)
			})
			.collect()
	}

	/// Set apart the announcements an account dates the same instant, a
	/// second apart in announcement order, the first at the instant itself:
	/// an AppView lists one post an author dates an instant, so a folder and
	/// its items written the same day would otherwise collapse into one entry
	/// of the author's feed. A `created` written with a time is dated as
	/// written, and an item dated as posted shares no instant. Derived from
	/// the content alone, so a second run dates each alike.
	fn spread(publications: &mut [Publishing]) -> Result {
		let mut taken = HashMap::<(Did, i64), u64>::default();
		for publishing in publications {
			let did = publishing.pds.did().clone();
			for item in publishing
				.announceables
				.iter_mut()
				.filter(|item| item.date == AnnounceDate::Created)
			{
				let Some(created) = item.meta.created else {
					continue;
				};
				if created.precision() == DatePrecision::YearMonthDayTime {
					continue;
				}
				let rank = taken
					.entry((did.clone(), created.timestamp()?.millis()))
					.or_default();
				item.offset = Duration::from_secs(*rank);
				*rank += 1;
			}
		}
		Ok(())
	}

	/// What a publication announces: each of its listed `pages` that is a
	/// folder index or dated, and each dated listed document of `pageless`,
	/// which no route serves, each threaded and dated as its folder's index
	/// declares, every folder index ahead, shallowest first.
	///
	/// # Errors
	/// Errors where one credits an author who is no actor of the package
	/// linked at or above `entity`.
	fn announceables<'a>(
		&self,
		entity: Entity,
		pages: impl Iterator<Item = &'a SyndicationPage>,
		pageless: impl Iterator<Item = &'a FrontmatterMirror>,
		mirrors: &[FrontmatterMirror],
	) -> Result<Vec<Announceable>> {
		let mut announceables = pages
			.filter(|page| {
				page.is_folder_index() || page.meta.created.is_some()
			})
			.map(|page| Announceable {
				name: page.path.clone(),
				meta: page.meta.clone(),
				credits: page.credits.clone(),
				document: page.document.clone(),
				page: Some(page.clone()),
				thread: None,
				date: default(),
				offset: Duration::ZERO,
			})
			.map(Ok)
			.chain(pageless.filter_map(|mirror| {
				let meta = mirror.doc()?;
				(meta.created.is_some()
					&& RouteMeta::is_listed(Some(mirror.route()), Some(meta)))
				.then(|| {
					Announceable {
						name: mirror.path().clone(),
						meta: meta.clone(),
						credits: self.syndication.credits(entity, meta)?,
						document: Some(mirror.path().clone()),
						page: None,
						thread: None,
						date: default(),
						offset: Duration::ZERO,
					}
					.xok()
				})
			}))
			.collect::<Result<Vec<_>>>()?;
		// the index of the folder listing `document`, and what it declares
		let listing = |document: &FwdPath| {
			let folder = FolderMeta::listing_folder(document)?;
			let index = mirrors.iter().find(|mirror| {
				FolderMeta::is_index(mirror.path())
					&& mirror.path().parent().unwrap_or_default() == folder
			})?;
			(index.path().clone(), index.get::<FolderMeta>()?).xsome()
		};
		let declared = announceables
			.iter()
			.map(|item| {
				let Some((index, meta)) =
					item.document.as_ref().and_then(listing)
				else {
					return default();
				};
				let thread = announceables
					.iter()
					.filter(|_| meta.threaded_announce)
					.find(|root| root.document.as_ref() == Some(&index))
					.map(|root| root.name.clone());
				(thread, meta.announce_date)
			})
			.collect::<Vec<_>>();
		for (item, (thread, date)) in announceables.iter_mut().zip(declared) {
			item.thread = thread;
			item.date = date;
		}
		// each tier in its folders' order, the order a listing reads them in
		let mut announceables =
			SortOrder::default().sort(announceables, |item, field| {
				let document = item.document.as_ref()?;
				mirrors
					.iter()
					.find(|mirror| mirror.path() == document)?
					.sort_key(field)
			});
		announceables.sort_by_key(|item| {
			let depth = item
				.document
				.as_ref()
				.unwrap_or(&item.name)
				.segments()
				.len();
			(!item.is_folder_index(), depth)
		});
		announceables.xok()
	}
}

/// The fixture site publishing its blog through the publish sequence, a
/// compiled package.
#[cfg(all(test, feature = "compile"))]
pub(super) mod test {
	use super::super::test_fixtures::*;
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::exports::bytes::Bytes;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;
	use std::sync::Arc;
	use std::sync::Mutex;

	/// The fixture site with its accounts' public repos: `beetmania` holds the
	/// publication, `beetlover` authors every post and reposts its announcements.
	pub struct Site {
		pub world: World,
		pub root: Entity,
		/// The site's `<StandardSite/>`.
		pub standard_site: Entity,
		pub store: BlobStore,
		pub beetmania: Pds,
		pub beetlover: Pds,
	}

	/// The social card of the fixture's dated post.
	const CARD: &str = "assets/og/blog/full-stack-bevy.png";

	impl Site {
		/// The fixture site: its blog declared a publication of `beetmania.beet.org`,
		/// pages wearing a head linking their records, an icon set and a
		/// social card derived into its store.
		pub async fn new() -> Self {
			let beetmania = EmulatorPds::new(
				Did::parse("did:plc:7bxw2ljdoqcny4rio7oiqsru").unwrap(),
				BlobStore::temp(),
			);
			Self::with("https://beetmania.beet.org", Pds::new(beetmania)).await
		}

		/// [`Site::new`] at `homepage`, its publication in `publisher`.
		pub async fn with(homepage: &str, publisher: Pds) -> Self {
			let store = BlobStore::temp();
			let icon = IconSet::new(fwd_path!("assets/logo/logo.png"))
				.publication_icon()
				.unwrap();
			store.insert(&icon, png(512, 512)).await.unwrap();
			store
				.insert(&FwdPath::new(CARD).unwrap(), png(1200, 630))
				.await
				.unwrap();
			let mut world = syndication_world(Some(homepage));
			store
				.insert(
					&fwd_path!("HeadLayout.bsx"),
					"<html><RouteHead/><body><slot/></body></html>",
				)
				.await
				.unwrap();
			let (beetlover, document) = BEET_LOVER;
			let beetlover = FwdPath::new(beetlover).unwrap();
			store.insert(&beetlover, document).await.unwrap();
			let linked = test_package::link(&mut world, &store).await;
			let root = spawn_syndication_router_with(
				&mut world,
				(
					store.clone(),
					linked,
					Layout::document(fwd_path!("HeadLayout.bsx")),
				),
				rsx! {
					<StandardSite/>
					{IconSet::new(fwd_path!("assets/logo/logo.png"))}
					<SocialCards font="assets/fonts/Inter.ttf"/>
					<Redirect path="blog/full-stack" redirect="/blog/full-stack-bevy"/>
				},
			);
			// the package holds whom its posts credit
			for mut meta in world
				.query::<&mut DocMeta>()
				.iter_mut(&mut world)
				.filter(|meta| meta.byline.is_some())
			{
				meta.byline = None;
				meta.authors = vec![beetlover.clone().into()];
			}
			Self::with_accounts(world, root, store, publisher).await
		}

		/// A site compiled from the package `files` and [`BEET_LOVER`], its
		/// `main.bsx` serving a router at `https://beetmania.beet.org` beside the fixture's
		/// accounts, its publication in `beetmania`'s emulated public repo.
		#[cfg(feature = "markdown")]
		pub async fn package(files: &[(&str, &str)]) -> Self {
			let mut world =
				syndication_world(Some("https://beetmania.beet.org"));
			let files = [files, &[BEET_LOVER]].concat();
			let store = test_package::store(&files).await;
			test_package::load(&mut world, &store).await;
			let root = world
				.query_filtered::<Entity, With<Router>>()
				.single(&world)
				.unwrap();
			let publisher = Pds::new(EmulatorPds::new(
				Did::parse("did:plc:7bxw2ljdoqcny4rio7oiqsru").unwrap(),
				BlobStore::temp(),
			));
			Self::with_accounts(world, root, store, publisher).await
		}

		/// The site `root` in `world` with its accounts declared: `beetmania`
		/// publishing from `publisher`, `beetlover` reposting what it is
		/// credited on, each in an emulated public repo.
		async fn with_accounts(
			mut world: World,
			root: Entity,
			store: BlobStore,
			publisher: Pds,
		) -> Self {
			let beetmania = world
				.spawn((
					AtprotoAccount::default(),
					AtprotoIdentity::new(
						"beetmania.beet.org",
						publisher.did().clone(),
					),
				))
				.id();
			let beetlover = world
				.spawn((
					AtprotoAccount::default().with_auto_repost(true),
					AtprotoIdentity::new(
						"beetlover.beet.org",
						Did::parse("did:plc:xfhml5eyathkdgloyiresv4d").unwrap(),
					),
				))
				.id();
			// the attach lands a network PDS first, which the fixture's
			// replace
			world.flush();
			let beetlover_pds = Pds::new(EmulatorPds::new(
				world.get::<AtprotoIdentity>(beetlover).unwrap().did.clone(),
				BlobStore::temp(),
			));
			world.entity_mut(beetmania).insert(publisher.clone());
			world.entity_mut(beetlover).insert(beetlover_pds.clone());
			let standard_site = world
				.query_filtered::<Entity, With<StandardSite>>()
				.single(&world)
				.unwrap();
			TemplatePending::settle_owned(&mut world).await;
			Self {
				world,
				root,
				standard_site,
				store,
				beetmania: publisher,
				beetlover: beetlover_pds,
			}
		}

		/// Run the publish sequence with the command line `args`.
		pub async fn publish(&mut self, args: &str) -> Result {
			let standard_site = self.standard_site;
			self.run(
				(StandardSiteRef(standard_site), ExchangeSequence, children![
					StandardSitePublish,
					StandardSiteAnnounce,
					StandardSiteIndexWrite
				]),
				args,
			)
			.await
		}

		/// The index a dry run of the publish sequence with the command line
		/// `args` projects: read off the run's dry repo by a step after the
		/// index's own, `None` when it projects no publication.
		pub async fn dry_index(
			&mut self,
			args: &str,
		) -> Option<StandardSiteIndexPublication> {
			let projected = Arc::new(Mutex::new(None));
			let (stash, pds, url) = (
				projected.clone(),
				self.beetmania.clone(),
				Uri::parse(&self.publishing_url()).unwrap(),
			);
			let probe =
				Action::<Request, Outcome<Request, Response>>::new_async(
					async move |cx: ActionContext<Request>| {
						let mut request = cx.input;
						let dry = DryRunRepos::resolve(&mut request, pds, true);
						*stash.lock().unwrap() =
							StandardSiteRecords::read(&dry, &url)
								.await?
								.index(
									fwd_path!("blog"),
									&default(),
									Vec::new(),
								)?;
						Ok(Pass(request))
					},
				);
			let standard_site = self.standard_site;
			self.run(
				(StandardSiteRef(standard_site), ExchangeSequence, children![
					StandardSitePublish,
					StandardSiteAnnounce,
					StandardSiteIndexWrite,
					probe
				]),
				&format!("{args} --dry-run"),
			)
			.await
			.unwrap();
			projected.lock().unwrap().take()
		}

		/// Run `sequence` with the command line `args`.
		pub async fn run(
			&mut self,
			sequence: impl Bundle,
			args: &str,
		) -> Result {
			let request = Request::from_cli_str(&format!("publish {args}"));
			self.world
				.spawn(sequence)
				.run_async_then(async move |entity| {
					entity.call::<Request, Response>(request).await
				})
				.await?
				.into_result()
				.await?;
			Ok(())
		}

		/// The documents the public repo holds, in rkey order.
		pub async fn documents(
			&self,
		) -> Vec<RecordEntry<StandardSiteDocument>> {
			self.beetmania.list().await.unwrap()
		}

		/// The document at `path`.
		pub async fn document(
			&self,
			path: &str,
		) -> RecordEntry<StandardSiteDocument> {
			self.documents()
				.await
				.into_iter()
				.find(|entry| entry.value.path.as_deref() == Some(path))
				.unwrap()
		}

		/// The address and cid of every record the publication's public repo holds.
		pub async fn versions(&self) -> Vec<StrongRef> {
			let mut versions = Vec::new();
			for collection in [
				StandardSitePublication::COLLECTION,
				StandardSiteDocument::COLLECTION,
				FeedPost::COLLECTION,
			] {
				for entry in
					self.beetmania.list_records(&collection).await.unwrap()
				{
					versions.push(entry.strong_ref());
				}
			}
			versions
		}

		/// The route serving `path` in the fixture site.
		pub fn route(&self, path: &str) -> Entity {
			RouteTree::of(&self.world, self.root)
				.unwrap()
				.find(&FwdPath::new(path).unwrap().segments())
				.unwrap()
				.entity
		}

		/// Edit the frontmatter of the fixture's dated post, Full Stack Bevy.
		pub fn edit_post(&mut self, edit: impl Fn(&mut DocMeta)) {
			self.edit("Full Stack Bevy", edit);
		}

		/// Edit the frontmatter of every page titled `title`.
		pub fn edit(&mut self, title: &str, edit: impl Fn(&mut DocMeta)) {
			for mut meta in self
				.world
				.query::<&mut DocMeta>()
				.iter_mut(&mut self.world)
				.filter(|meta| meta.title.as_deref() == Some(title))
			{
				edit(&mut meta);
			}
		}

		/// The blog's publication declaration.
		pub fn declaration_mut(&mut self) -> Mut<'_, StandardSitePub> {
			let blog = self.route("blog");
			self.world.get_mut::<StandardSitePub>(blog).unwrap()
		}

		/// The blog's publication url.
		pub fn publishing_url(&self) -> String {
			super::super::test_fixtures::harvest()
				.url(self.world.resource::<RuntimeConfig>())
				.unwrap()
				.to_string()
		}

		/// The posts announcing the publication's documents.
		pub async fn posts(&self) -> Vec<RecordEntry<FeedPost>> {
			let url = self.publishing_url();
			self.beetmania
				.list::<FeedPost>()
				.await
				.unwrap()
				.into_iter()
				.filter(|entry| {
					entry.value.external().is_some_and(|card| {
						card.external.uri.starts_with(url.as_str())
					})
				})
				.collect()
		}

		/// Delete every record the publication wrote, so a live account is
		/// left as it was found.
		#[cfg(not(target_arch = "wasm32"))]
		pub async fn clean(&self) {
			let url = Uri::parse(&self.publishing_url()).unwrap();
			for post in self.posts().await {
				self.beetmania
					.delete_record(&FeedPost::COLLECTION, post.rkey())
					.await
					.unwrap();
			}
			let records = StandardSiteRecords::read(&self.beetmania, &url)
				.await
				.unwrap();
			for entry in records.documents {
				self.beetmania
					.delete_record(
						&StandardSiteDocument::COLLECTION,
						entry.rkey(),
					)
					.await
					.unwrap();
			}
			if let Some(entry) = records.publication {
				self.beetmania
					.delete_record(
						&StandardSitePublication::COLLECTION,
						entry.rkey(),
					)
					.await
					.unwrap();
			}
		}

		/// The committed index's bytes, `None` before the first publish.
		pub async fn index(&self) -> Option<Bytes> {
			let path = StandardSite::INDEX;
			match self.store.exists(&path).await.unwrap() {
				true => Some(self.store.get(&path).await.unwrap()),
				false => None,
			}
		}
	}

	/// A run writes the publication and the one page it names, its `content`
	/// the post as a scene, and its index; a second writes nothing and leaves
	/// the index byte for byte.
	#[beet_core::test]
	async fn publishes_once_then_holds() {
		let mut site = Site::new().await;
		site.publish("--only=blog/full-stack-bevy").await.unwrap();
		let publication = site
			.beetmania
			.list::<StandardSitePublication>()
			.await
			.unwrap()
			.pop()
			.unwrap();
		publication
			.value
			.icon
			.xpect_eq(Some(BlobRef::of(&png(512, 512), MediaType::Png)));
		let documents = site.documents().await;
		documents.len().xpect_eq(1);
		let document = &documents[0].value;
		document.path.as_deref().xpect_eq(Some("/full-stack-bevy"));
		document
			.site
			.at_uri()
			.xpect_eq(Some(publication.uri.clone()));
		document.contributors[0]
			.did
			.as_str()
			.xpect_eq("did:plc:xfhml5eyathkdgloyiresv4d");
		// the public repo answers the post as a scene body, read with no registry
		let content = document.content.clone().unwrap();
		content.r#type().clone().xpect_eq(SceneBody::DEF);
		SceneBody::from_value(Value::Map(content.fields().clone()))
			.unwrap()
			.entities
			.is_empty()
			.xpect_false();
		let versions = site.versions().await;
		let index = site.index().await.unwrap();
		str::from_utf8(&index)
			.unwrap()
			.xpect_contains("/full-stack-bevy");
		site.publish("--only=blog/full-stack-bevy").await.unwrap();
		site.versions().await.xpect_eq(versions);
		site.index().await.unwrap().xpect_eq(index);
	}

	/// The publication wears the theme covering its declaration, the one its
	/// pages are served under, though the publish verb runs outside the
	/// served router and so beneath the global theme.
	#[beet_core::test]
	async fn the_publication_wears_its_own_theme() {
		let mut site = Site::new().await;
		let theme = Theme {
			color: Color::srgb_u8(0x9c, 0x1f, 0x4a),
			..default()
		};
		site.world.entity_mut(site.root).insert(theme.clone());
		site.world.flush();
		site.publish("--only=blog/full-stack-bevy").await.unwrap();
		site.beetmania
			.list::<StandardSitePublication>()
			.await
			.unwrap()
			.pop()
			.unwrap()
			.value
			.basic_theme
			.xpect_eq(Some(
				ThemeBasic::from_tones(&ThemeTones::new(&theme)).unwrap(),
			));
	}

	/// A publication naming `pub.leaflet.content` publishes each document's
	/// `content` as Leaflet blocks, its image blobs uploaded, and a second run
	/// writes nothing.
	#[cfg(feature = "standard_site_extra")]
	#[beet_core::test]
	async fn publishes_leaflet_content_once_then_holds() {
		let mut site = Site::new().await;
		site.declaration_mut().content = Some(LeafletContent::DEF);
		site.publish("--only=blog/full-stack-bevy").await.unwrap();
		site.document("/full-stack-bevy")
			.await
			.value
			.content
			.unwrap()
			.r#type()
			.xpect_eq(LeafletContent::DEF);
		let versions = site.versions().await;
		site.publish("--only=blog/full-stack-bevy").await.unwrap();
		site.versions().await.xpect_eq(versions);
	}

	/// A bare run updates what is published and creates nothing.
	#[beet_core::test]
	async fn a_bare_run_creates_nothing() {
		let mut site = Site::new().await;
		site.publish("--only=blog/full-stack-bevy").await.unwrap();
		let published = site.document("/full-stack-bevy").await;
		site.beetmania
			.put(&Rkeyed::new(
				published.rkey().clone(),
				StandardSiteDocument {
					title: "Stale".into(),
					..published.value.clone()
				},
			))
			.await
			.unwrap();
		site.publish("").await.unwrap();
		let documents = site.documents().await;
		documents.len().xpect_eq(1);
		documents[0]
			.value
			.title
			.as_str()
			.xpect_eq("Full Stack Bevy");
		documents[0].uri.clone().xpect_eq(published.uri);
	}

	/// A page renamed behind a `<Redirect>` updates the record it was
	/// published as, rather than orphaning it beside a new one, and the
	/// index remembers the route it left, run after run.
	#[beet_core::test]
	async fn follows_a_rename() {
		let mut site = Site::new().await;
		site.publish("--only=blog/full-stack-bevy").await.unwrap();
		let published = site.document("/full-stack-bevy").await;
		let committed = async |site: &Site| {
			StandardSite::previous(
				&Derivation::new(StandardSite::INDEX),
				&site.store,
			)
			.await
			.unwrap()
		};
		// published before the rename, at its old path, as the index says
		let mut index = committed(&site).await;
		index.publications[0].documents[0].path = "/full-stack".into();
		write_index(&site.store, &index).await;
		site.beetmania
			.put(&Rkeyed::new(
				published.rkey().clone(),
				StandardSiteDocument {
					path: Some("/full-stack".into()),
					..published.value
				},
			))
			.await
			.unwrap();
		site.publish("").await.unwrap();
		let documents = site.documents().await;
		documents.len().xpect_eq(1);
		documents[0].uri.clone().xpect_eq(published.uri);
		documents[0]
			.value
			.path
			.as_deref()
			.xpect_eq(Some("/full-stack-bevy"));
		for _ in 0..2 {
			committed(&site).await.publications[0].documents[0]
				.former_routes
				.clone()
				.xpect_eq(vec![SmolStr::from("blog/full-stack")]);
			site.publish("").await.unwrap();
		}
	}

	/// The fixture's post published and announced, answering its
	/// announcement.
	/// A `createdAt` to the second, its millisecond being the post's own.
	pub fn second(created_at: &str) -> &str { &created_at[..19] }

	/// Publish and announce `blog/full-stack-bevy`, answering its post.
	pub async fn announced(site: &mut Site) -> RecordEntry<FeedPost> {
		site.publish(
			"--only=blog/full-stack-bevy --announce=blog/full-stack-bevy",
		)
		.await
		.unwrap();
		site.posts().await.remove(0)
	}

	/// An edited description edits the announcement in place, its facets
	/// recomputed and the document following its new cid, with no naming;
	/// the run after writes nothing.
	#[beet_core::test]
	async fn an_edited_description_edits_the_post() {
		let mut site = Site::new().await;
		let post = announced(&mut site).await;
		site.edit_post(|meta| {
			meta.description = Some("now at https://beet.org".into())
		});
		site.publish("").await.unwrap();
		let posts = site.posts().await;
		posts.len().xpect_eq(1);
		posts[0].uri.clone().xpect_eq(post.uri);
		posts[0]
			.value
			.text
			.as_str()
			.xpect_eq("now at https://beet.org");
		posts[0].value.facets.len().xpect_eq(1);
		posts[0]
			.value
			.external()
			.unwrap()
			.external
			.description
			.xpect_eq("now at https://beet.org");
		site.document("/full-stack-bevy")
			.await
			.value
			.bsky_post_ref
			.xpect_eq(Some(posts[0].strong_ref()));
		let (versions, index) = (site.versions().await, site.index().await);
		site.publish("").await.unwrap();
		site.versions().await.xpect_eq(versions);
		site.index().await.xpect_eq(index);
	}

	/// An announcement is dated its page's `created`, and an edited
	/// `created` edits its `createdAt`.
	#[beet_core::test]
	async fn an_edited_created_edits_created_at() {
		let mut site = Site::new().await;
		let post = announced(&mut site).await;
		second(&post.value.created_at).xpect_eq("2025-07-11T00:00:00");
		site.edit_post(|meta| {
			meta.created = PrecisionDate::parse("2025-07-12").ok()
		});
		site.publish("").await.unwrap();
		let posts = site.posts().await;
		posts.len().xpect_eq(1);
		posts[0].uri.clone().xpect_eq(post.uri);
		second(&posts[0].value.created_at).xpect_eq("2025-07-12T00:00:00");
	}

	/// An announcement embedding a url a `<Redirect>` now sends on is the
	/// renamed page's: edited to its new url rather than posted again, from
	/// its document or, a run interrupted before the document took it up,
	/// from its card alone.
	#[beet_core::test]
	async fn a_renamed_slug_edits_through_its_redirect() {
		let mut site = Site::new().await;
		let post = announced(&mut site).await;
		let old = format!("{}/full-stack", site.publishing_url());
		let renamed = |post: &RecordEntry<FeedPost>| {
			let mut card = post.value.external().unwrap();
			card.external.uri = old.clone().into();
			Rkeyed::new(post.rkey().clone(), FeedPost {
				embed: Some(card.into_union().unwrap()),
				..post.value.clone()
			})
		};
		for bsky_post_ref in [true, false] {
			// published and announced before the rename, at its old path
			let document = site.document("/full-stack-bevy").await;
			site.beetmania.put(&renamed(&post)).await.unwrap();
			site.beetmania
				.put(&Rkeyed::new(
					document.rkey().clone(),
					StandardSiteDocument {
						path: Some("/full-stack".into()),
						bsky_post_ref: document
							.value
							.bsky_post_ref
							.clone()
							.filter(|_| bsky_post_ref),
						..document.value
					},
				))
				.await
				.unwrap();
			site.publish("--announce=blog/full-stack-bevy")
				.await
				.unwrap();
			let posts = site.posts().await;
			posts.len().xpect_eq(1);
			posts[0].uri.clone().xpect_eq(post.uri.clone());
			posts[0]
				.value
				.external()
				.unwrap()
				.external
				.uri
				.as_str()
				.xpect_eq(format!("{}/full-stack-bevy", site.publishing_url()));
			site.document("/full-stack-bevy")
				.await
				.value
				.bsky_post_ref
				.unwrap()
				.uri
				.xpect_eq(post.uri.clone());
		}
	}

	/// A first announcement dated a stale UTC day, ie yesterday's, refuses
	/// the run before any write, dry run included, naming the day to write.
	#[beet_core::test]
	async fn refuses_an_accidental_archive() {
		let mut site = Site::new().await;
		let created = Timestamp::now() - Duration::from_secs(30 * 60 * 60);
		site.edit_post(|meta| meta.created = Some(created.into()));
		// the day to write, read either side of the run so an hour's turn
		// between the two never decides the case
		let day = || {
			format!(
				"`created = {}`",
				Date::from(Timestamp::now() + Duration::from_secs(60 * 60))
			)
		};
		for args in ["", " --dry-run"] {
			let before = day();
			let err = site
				.publish(&format!(
					"--only=blog/full-stack-bevy --announce=blog/full-stack-bevy{args}"
				))
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("labels archived")
				.xpect_contains("PostThreadItem.tsx")
				.xpect_contains("--allow-recent-archive");
			(err.contains(&before) || err.contains(&day())).xpect_true();
		}
		site.versions().await.xpect_empty();
	}

	/// An announcement dated more than 48 hours ago is an archive on
	/// purpose, a back catalogue announced as written.
	#[beet_core::test]
	async fn allows_an_archive_past_48_hours() {
		let mut site = Site::new().await;
		let created = Timestamp::now() - Duration::from_secs(50 * 60 * 60);
		site.edit_post(|meta| meta.created = Some(created.into()));
		second(&announced(&mut site).await.value.created_at)
			.xpect_eq(second(&created.format_iso8601()));
	}

	/// `--allow-recent-archive` creates the announcement the guard would
	/// refuse.
	#[beet_core::test]
	async fn allow_recent_archive_overrides() {
		let mut site = Site::new().await;
		let created = Timestamp::now() - Duration::from_secs(30 * 60 * 60);
		site.edit_post(|meta| meta.created = Some(created.into()));
		site.publish(
			"--only=blog/full-stack-bevy --announce=blog/full-stack-bevy \
			 --allow-recent-archive",
		)
		.await
		.unwrap();
		site.posts().await.len().xpect_eq(1);
	}

	/// An edit is exempt from the archive guard, the AppView ignoring it,
	/// named or not.
	#[beet_core::test]
	async fn an_edit_is_exempt_from_the_badge_rule() {
		let mut site = Site::new().await;
		let post = announced(&mut site).await;
		let created = Timestamp::now() - Duration::from_secs(30 * 60 * 60);
		site.edit_post(|meta| meta.created = Some(created.into()));
		site.publish("--announce=blog/full-stack-bevy")
			.await
			.unwrap();
		let posts = site.posts().await;
		posts.len().xpect_eq(1);
		posts[0].uri.clone().xpect_eq(post.uri);
		second(&posts[0].value.created_at)
			.xpect_eq(second(&created.format_iso8601()));
	}

	/// A draft is never published, named or not, and a slug naming no page
	/// lists the ones it could.
	#[beet_core::test]
	async fn refuses_a_draft() {
		let mut site = Site::new().await;
		site.publish("--only=blog/wip")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`blog/wip` is a draft");
		site.publish("--only=blog/nope")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("blog/ecs-router, blog/full-stack-bevy");
		site.publish("--all").await.unwrap();
		site.documents()
			.await
			.into_iter()
			.map(|entry| entry.value.path.unwrap())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				SmolStr::new("/ecs-router"),
				SmolStr::new("/full-stack-bevy"),
			]);
	}

	/// A named draft refuses before the public repo is read, so the refusal holds
	/// whether or not the public repo answers.
	#[beet_core::test]
	async fn refuses_before_reading_the_repo() {
		let unreachable = XrpcPds::new(
			Did::parse("did:plc:7bxw2ljdoqcny4rio7oiqsru").unwrap(),
		)
		.with_endpoint("http://127.0.0.1:9");
		let mut site =
			Site::with("https://beetmania.beet.org", Pds::new(unreachable))
				.await;
		site.publish("--only=blog/wip --dry-run")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`blog/wip` is a draft");
	}

	/// `--prune` deletes a document whose page is gone, never one merely
	/// outside `--only`.
	#[beet_core::test]
	async fn prunes_only_the_gone() {
		let mut site = Site::new().await;
		site.publish("--all").await.unwrap();
		let published = site.document("/ecs-router").await;
		site.beetmania
			.put(&Rkeyed::new(Tid::now().into(), StandardSiteDocument {
				path: Some("/gone".into()),
				..published.value
			}))
			.await
			.unwrap();
		site.publish("--prune --only=blog/full-stack-bevy")
			.await
			.unwrap();
		let mut paths = site
			.documents()
			.await
			.into_iter()
			.map(|entry| entry.value.path.unwrap())
			.collect::<Vec<_>>();
		paths.sort();
		paths.xpect_eq(vec![
			SmolStr::new("/ecs-router"),
			SmolStr::new("/full-stack-bevy"),
		]);
	}

	/// An announcement links the page's card and both records, the document
	/// points back at it, its author reposts it, the post being fresh; a run
	/// interrupted after the post resumes without posting twice.
	#[beet_core::test]
	async fn announces_once_and_resumes() {
		announce_suite(&mut Site::new().await).await;
	}

	/// The announcement suite, run against any publishing public repo: the emulator
	/// here, the test org behind the live gate.
	async fn announce_suite(site: &mut Site) {
		site.edit_post(|meta| {
			meta.created = Some(PrecisionDate::from(Timestamp::now()))
		});
		let canonical = format!(
			"{}/full-stack-bevy",
			site.publishing_url().trim_end_matches('/')
		);
		site.publish(
			"--only=blog/full-stack-bevy --announce=blog/full-stack-bevy",
		)
		.await
		.unwrap();
		let posts = site.posts().await;
		posts.len().xpect_eq(1);
		let card = posts[0].value.external().unwrap().external;
		card.uri.as_str().xpect_eq(canonical.as_str());
		card.thumb
			.xpect_eq(Some(BlobRef::of(&png(1200, 630), MediaType::Png)));
		card.associated_refs.len().xpect_eq(2);
		// the text is the description alone: the date is the card's
		posts[0]
			.value
			.text
			.as_str()
			.xpect_eq("all about Full Stack Bevy");
		let post = posts[0].strong_ref();
		let document = site.document("/full-stack-bevy").await;
		document
			.value
			.bsky_post_ref
			.clone()
			.xpect_eq(Some(post.clone()));
		let reposts = site.beetlover.list::<FeedRepost>().await.unwrap();
		reposts.len().xpect_eq(1);
		reposts[0].value.subject.clone().xpect_eq(post.clone());
		str::from_utf8(&site.index().await.unwrap())
			.unwrap()
			.xpect_contains(&post.uri.to_string());
		// a second run writes nothing, the index byte for byte
		let (versions, index) = (site.versions().await, site.index().await);
		site.publish(
			"--only=blog/full-stack-bevy --announce=blog/full-stack-bevy",
		)
		.await
		.unwrap();
		site.versions().await.xpect_eq(versions);
		site.index().await.xpect_eq(index);
		// interrupted after the post, before the document took it up
		site.beetmania
			.put(&Rkeyed::new(
				document.rkey().clone(),
				StandardSiteDocument {
					bsky_post_ref: None,
					..document.value
				},
			))
			.await
			.unwrap();
		site.publish("--announce=blog/full-stack-bevy")
			.await
			.unwrap();
		site.posts().await.len().xpect_eq(1);
		site.document("/full-stack-bevy")
			.await
			.value
			.bsky_post_ref
			.xpect_eq(Some(post));
		site.beetlover
			.list::<FeedRepost>()
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
	}

	/// The publish sequence against the test org, everything it wrote
	/// deleted before and after, so the org's own publication is untouched.
	#[cfg(not(target_arch = "wasm32"))]
	#[ignore = "live: writes to the test org"]
	#[beet_core::test(timeout_ms = 180_000)]
	async fn publishes_to_a_live_repo() {
		let Some(publisher) = XrpcPds::test_org() else {
			return;
		};
		let mut site = Site::with("https://example.com", publisher).await;
		site.clean().await;
		announce_suite(&mut site).await;
		site.clean().await;
	}

	/// An announcement over a Bluesky post's limit refuses the run before
	/// anything is written, the error naming the post and its length.
	#[beet_core::test]
	async fn refuses_an_announcement_over_the_limit() {
		let mut site = Site::new().await;
		for mut meta in site
			.world
			.query::<&mut DocMeta>()
			.iter_mut(&mut site.world)
			.filter(|meta| meta.title.as_deref() == Some("Full Stack Bevy"))
		{
			meta.description = Some("a".repeat(301));
		}
		for args in ["", " --dry-run"] {
			site.publish(&format!(
				"--only=blog/full-stack-bevy --announce=blog/full-stack-bevy{args}"
			))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("page 'blog/full-stack-bevy' is 301 graphemes")
			.xpect_contains("limit of 300 graphemes");
		}
		site.versions().await.xpect_empty();
		site.index().await.xpect_none();
	}

	/// A dry run's steps read what the steps before them would have written,
	/// so the announcement finds the document the publish would write, and
	/// the index it projects is the one the run then writes.
	///
	/// REGRESSION: each step of a dry run read the public repo as it stood, so an
	/// edit's index line read `unchanged` where the run wrote `updated`
	#[beet_core::test]
	async fn a_dry_run_projects_the_run() {
		let mut site = Site::new().await;
		site.dry_index(
			"--only=blog/full-stack-bevy --announce=blog/full-stack-bevy",
		)
		.await
		.unwrap()
		.document("/full-stack-bevy")
		.unwrap()
		.bsky_post
		.xpect_some();
		site.versions().await.xpect_empty();
		site.publish("--only=blog/full-stack-bevy").await.unwrap();
		// an edit the next run writes
		for mut meta in site
			.world
			.query::<&mut DocMeta>()
			.iter_mut(&mut site.world)
			.filter(|meta| meta.title.as_deref() == Some("Full Stack Bevy"))
		{
			meta.description =
				Some("all about Full Stack Bevy, revised".into());
		}
		let (versions, committed) = (site.versions().await, site.index().await);
		let projected = site.dry_index("").await.unwrap();
		site.versions().await.xpect_eq(versions);
		site.index().await.xpect_eq(committed.clone());
		site.publish("").await.unwrap();
		let url = Uri::parse(&site.publishing_url()).unwrap();
		StandardSiteRecords::read(&site.beetmania, &url)
			.await
			.unwrap()
			.index(fwd_path!("blog"), &default(), Vec::new())
			.unwrap()
			.unwrap()
			.xpect_eq(projected);
		(site.index().await != committed).xpect_true();
	}

	/// Move the fixture's publication from the blog's folder to the site's,
	/// as `site/` folds its blog into the publication of its root.
	fn move_to_the_root(site: &mut Site) {
		let blog = site.route("blog");
		let declaration = site
			.world
			.entity_mut(blog)
			.take::<StandardSitePub>()
			.unwrap();
		let root = site.route("");
		site.world.entity_mut(root).insert(declaration);
	}

	/// The publication records of the fixture's account.
	async fn publications(
		site: &Site,
	) -> Vec<RecordEntry<StandardSitePublication>> {
		site.beetmania.list().await.unwrap()
	}

	/// A publication moved to the site's root folder is adopted in place: its
	/// record keeps its rkey and takes the root's url and name, each document
	/// keeps its rkey and announcement, its path rebased so its canonical page
	/// is unchanged, and the index follows. Without `--adopt` the run refuses
	/// rather than create a second publication beside it.
	#[beet_core::test]
	async fn the_migration_keeps_the_rkey() {
		let mut site = Site::new().await;
		site.publish(
			"--only=blog/full-stack-bevy --announce=blog/full-stack-bevy",
		)
		.await
		.unwrap();
		let before = publications(&site).await.pop().unwrap();
		let document = site.document("/full-stack-bevy").await;
		let canonical =
			site.posts().await[0].value.external().unwrap().external.uri;
		move_to_the_root(&mut site);
		site.publish("")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"holds the publication at `https://beetmania.beet.org/blog`",
			)
			.xpect_contains("`--adopt=https://beetmania.beet.org/blog`");
		let adopt = "--adopt=https://beetmania.beet.org/blog";
		let versions = site.versions().await;
		site.publish(&format!("{adopt} --dry-run")).await.unwrap();
		site.versions().await.xpect_eq(versions);
		site.publish(adopt).await.unwrap();
		let after = publications(&site).await;
		after.len().xpect_eq(1);
		after[0].uri.clone().xpect_eq(before.uri);
		after[0]
			.value
			.url
			.as_str()
			.xpect_eq("https://beetmania.beet.org");
		after[0].value.name.as_str().xpect_eq("Beetmania");
		let documents = site.documents().await;
		documents.len().xpect_eq(1);
		documents[0].uri.clone().xpect_eq(document.uri);
		documents[0]
			.value
			.path
			.as_deref()
			.xpect_eq(Some("/blog/full-stack-bevy"));
		documents[0]
			.value
			.bsky_post_ref
			.clone()
			.xpect_eq(document.value.bsky_post_ref);
		format!("{}{}", after[0].value.url, "/blog/full-stack-bevy")
			.xpect_eq(canonical.to_string());
		let index =
			String::from_utf8(site.index().await.unwrap().to_vec()).unwrap();
		index
			.as_str()
			.xpect_contains("\"path\": \"\"")
			.xpect_contains("/blog/full-stack-bevy");
		// adopted, it is the root's own: the next run writes nothing
		let versions = site.versions().await;
		site.publish("").await.unwrap();
		site.versions().await.xpect_eq(versions);
		site.publish(adopt)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("already holds a publication");
	}

	/// A publication nested in another's folder keeps the pages beneath it,
	/// the outer one claiming the rest, and an `--adopt` names a url beneath
	/// a publication of the site.
	#[beet_core::test]
	async fn a_nested_publication_keeps_its_pages() {
		let mut site = Site::new().await;
		let root = site.route("");
		site.world
			.entity_mut(root)
			.insert(StandardSitePub::new(ALMANAC_ACCOUNT));
		site.publish("--all").await.unwrap();
		let mut urls = publications(&site)
			.await
			.into_iter()
			.map(|entry| entry.value.url.to_string())
			.collect::<Vec<_>>();
		urls.sort();
		urls.xpect_eq(vec![
			"https://beetmania.beet.org".to_string(),
			"https://beetmania.beet.org/blog".into(),
		]);
		let blog = StandardSiteRecords::read(
			&site.beetmania,
			&Uri::parse("https://beetmania.beet.org/blog").unwrap(),
		)
		.await
		.unwrap();
		blog.documents.len().xpect_eq(2);
		site.documents().await.len().xpect_eq(2);
		site.publish("--adopt=https://example.com/blog")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("beneath no publication of the site");
	}

	/// A dry run writes nothing anywhere.
	#[beet_core::test]
	async fn a_dry_run_writes_nothing() {
		let mut site = Site::new().await;
		site.publish("--all --announce=blog/full-stack-bevy --dry-run")
			.await
			.unwrap();
		site.versions().await.xpect_empty();
		site.beetlover
			.list::<FeedRepost>()
			.await
			.unwrap()
			.xpect_empty();
		site.index().await.xpect_none();
	}

	/// A package of folders: its root a publication of `beetmania.beet.org`,
	/// a blog posting top-level, talks threading under their index, and a
	/// talk given elsewhere, which no route serves, beside `extra`.
	#[cfg(feature = "markdown")]
	async fn folders(extra: &[(&str, &str)]) -> Site {
		let page = |title: &str, created: &str, rest: &str| {
			format!(
				"+++\ntitle = \"{title}\"\ndescription = \"all about {title}\"\ncreated = \"{created}\"\n{rest}+++\n\n# {title}"
			)
		};
		let files = [
			(
				"main.bsx",
				r#"<Router><StandardSite/><RoutesFolder src="routes" filter=GlobFilter{exclude:["talks/elsewhere.md"]}/></Router>"#.to_string(),
			),
			(
				"routes/index.md",
				page(
					"Beetmania",
					"2025-01-01",
					"\n[StandardSitePub]\naccount = \"beetmania.beet.org\"\n",
				),
			),
			("routes/blog/index.md", page("Blog", "2025-01-02", "")),
			(
				"routes/blog/post.md",
				page("Post", "2025-05-01", "authors = [\"actors/beetlover.md\"]\n"),
			),
			(
				"routes/talks/index.md",
				page(
					"Talks",
					"2025-02-01",
					"\n[FolderMeta]\nthreaded_announce = true\n",
				),
			),
			("routes/talks/intro.md", page("Intro", "2025-03-01", "")),
			(
				"routes/talks/elsewhere.md",
				page(
					"Elsewhere",
					"2025-04-01",
					"link_url = \"https://example.com/talk\"\n",
				),
			),
		];
		let files = files
			.iter()
			.map(|(path, text)| (*path, text.as_str()))
			.chain(extra.iter().copied())
			.collect::<Vec<_>>();
		Site::package(&files).await
	}

	/// The url each post of `pds` embeds, in rkey order, so in the order
	/// posted.
	async fn embedded(pds: &Pds) -> Vec<String> {
		pds.list::<FeedPost>()
			.await
			.unwrap()
			.into_iter()
			.map(|entry| {
				entry.value.external().unwrap().external.uri.to_string()
			})
			.collect()
	}

	/// The post of `pds` whose card embeds `url`.
	async fn post_at(pds: &Pds, url: &str) -> RecordEntry<FeedPost> {
		pds.list::<FeedPost>()
			.await
			.unwrap()
			.into_iter()
			.find(|entry| {
				entry
					.value
					.external()
					.is_some_and(|card| card.external.uri == url)
			})
			.unwrap()
	}

	/// A folder index is announced ahead of the items in it whatever order
	/// they are named in, dated its own `created`, its card refs naming the
	/// publication alone since it has no document, and the index remembers
	/// its announcement.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn an_index_announces_first() {
		let mut site = folders(&[]).await;
		site.publish(
			"--only=talks/intro --announce=talks/intro --announce=talks --announce=/",
		)
		.await
		.unwrap();
		embedded(&site.beetmania).await.xpect_eq(vec![
			"https://beetmania.beet.org/".to_string(),
			"https://beetmania.beet.org/talks".into(),
			"https://beetmania.beet.org/talks/intro".into(),
		]);
		let talks =
			post_at(&site.beetmania, "https://beetmania.beet.org/talks").await;
		second(&talks.value.created_at).xpect_eq("2025-02-01T00:00:00");
		talks.value.text.as_str().xpect_eq("all about Talks");
		let refs = talks.value.external().unwrap().external.associated_refs;
		refs.len().xpect_eq(1);
		refs[0]
			.uri
			.collection()
			.xpect_eq(StandardSitePublication::COLLECTION);
		site.documents()
			.await
			.into_iter()
			.map(|entry| entry.value.path.unwrap())
			.collect::<Vec<_>>()
			.xpect_eq(vec![SmolStr::new("/talks/intro")]);
		let index = StandardSite::previous(
			&Derivation::new(StandardSite::INDEX),
			&site.store,
		)
		.await
		.unwrap();
		index.publications[0]
			.folders
			.iter()
			.map(|folder| (folder.path.as_str(), folder.bsky_post.uri.clone()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(
					"/",
					post_at(&site.beetmania, "https://beetmania.beet.org/")
						.await
						.uri,
				),
				("/talks", talks.uri),
			]);
		// a second run writes nothing
		let versions = site.versions().await;
		site.publish("").await.unwrap();
		site.versions().await.xpect_eq(versions);
	}

	/// An item of a threaded folder replies to its index's announcement,
	/// which must be posted or named; the index's edit leaves the reply be.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn a_threaded_item_replies_to_its_root() {
		let mut site = folders(&[]).await;
		site.publish("--only=talks/intro --announce=talks/intro")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"replies to the announcement of its folder's index `talks`",
			)
			.xpect_contains("`--announce=talks`");
		site.versions().await.xpect_empty();
		site.publish(
			"--only=talks/intro --announce=talks/intro --announce=talks",
		)
		.await
		.unwrap();
		let talks =
			post_at(&site.beetmania, "https://beetmania.beet.org/talks").await;
		let intro =
			post_at(&site.beetmania, "https://beetmania.beet.org/talks/intro")
				.await;
		intro.value.reply.clone().xpect_eq(Some(ReplyRef {
			root: talks.strong_ref(),
			parent: talks.strong_ref(),
		}));
		talks.value.reply.xpect_none();
		site.edit("Talks", |meta| {
			meta.description = Some("every talk about beets".into())
		});
		site.publish("").await.unwrap();
		let edited =
			post_at(&site.beetmania, "https://beetmania.beet.org/talks").await;
		edited
			.value
			.text
			.as_str()
			.xpect_eq("every talk about beets");
		(edited.cid != talks.cid).xpect_true();
		post_at(&site.beetmania, "https://beetmania.beet.org/talks/intro")
			.await
			.cid
			.xpect_eq(intro.cid);
	}

	/// An item of a folder that does not thread posts on its own, and its
	/// index is announced only when named.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn an_unthreaded_item_posts_top_level() {
		let mut site = folders(&[]).await;
		site.publish("--only=blog/post --announce=blog/post")
			.await
			.unwrap();
		embedded(&site.beetmania)
			.await
			.xpect_eq(vec!["https://beetmania.beet.org/blog/post".to_string()]);
		post_at(&site.beetmania, "https://beetmania.beet.org/blog/post")
			.await
			.value
			.reply
			.xpect_none();
	}

	/// A dated document no route serves is named by its package path and
	/// announces its `link_url` as a plain link card, with no refs and no
	/// thumb, replying to its threaded folder's index like any item.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn a_pageless_item_announces_its_link() {
		let mut site = folders(&[]).await;
		site.publish("--announce=routes/talks/elsewhere.md --announce=talks")
			.await
			.unwrap();
		let talks =
			post_at(&site.beetmania, "https://beetmania.beet.org/talks").await;
		let elsewhere =
			post_at(&site.beetmania, "https://example.com/talk").await;
		let card = elsewhere.value.external().unwrap().external;
		card.title.as_str().xpect_eq("Elsewhere");
		card.associated_refs.xpect_empty();
		card.thumb.xpect_none();
		elsewhere
			.value
			.text
			.as_str()
			.xpect_eq("all about Elsewhere");
		elsewhere
			.value
			.reply
			.unwrap()
			.parent
			.xpect_eq(talks.strong_ref());
		let versions = site.versions().await;
		site.publish("").await.unwrap();
		site.versions().await.xpect_eq(versions);
	}

	/// A document with no page is announced, never published: `--all`
	/// publishes the dated pages alone, a folder's index being none, and
	/// `--only` refuses to name it.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn no_document_for_a_pageless_item() {
		let mut site = folders(&[]).await;
		site.publish(
			"--all --announce=routes/talks/elsewhere.md --announce=talks --announce=/",
		)
		.await
		.unwrap();
		site.documents()
			.await
			.into_iter()
			.map(|entry| entry.value.path.unwrap())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				SmolStr::new("/blog/post"),
				SmolStr::new("/talks/intro"),
			]);
		site.publish("--only=routes/talks/elsewhere.md")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("names no listed dated page");
	}

	/// An account never reposts the announcements of a publication nested in
	/// one it publishes, while the nested one's account reposts what it is
	/// credited on around it.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn no_repost_across_publications() {
		let mut site = folders(&[
			(
				"routes/@lover/index.md",
				"+++\ntitle = \"Beet Lover\"\ndescription = \"A lover of beets\"\ncreated = \"2025-01-03\"\n\n[StandardSitePub]\naccount = \"beetlover.beet.org\"\n+++\n\n# Beet Lover",
			),
			(
				"routes/@lover/notes.md",
				"+++\ntitle = \"Notes\"\ndescription = \"all about Notes\"\ncreated = \"2025-06-01\"\nauthors = [\"actors/beetmania.md\"]\n+++\n\n# Notes",
			),
			(
				"actors/beetmania.md",
				"+++\ntitle = \"Beetmania\"\n\n[Actor]\nkind = \"group\"\n\n[AtprotoIdentity]\nhandle = \"beetmania.beet.org\"\ndid = \"did:plc:7bxw2ljdoqcny4rio7oiqsru\"\n+++\n",
			),
		])
		.await;
		let mut accounts = site.world.query::<&mut AtprotoAccount>();
		for mut account in accounts.iter_mut(&mut site.world) {
			*account = account.clone().with_auto_repost(true);
		}
		// fresh, as a backfill is never reposted
		for title in ["Post", "Notes"] {
			site.edit(title, |meta| {
				meta.created = Some(PrecisionDate::from(Timestamp::now()))
			});
		}
		site.publish("--all --announce=blog/post --announce=@lover/notes")
			.await
			.unwrap();
		embedded(&site.beetlover).await.xpect_eq(vec![
			"https://beetmania.beet.org/@lover/notes".to_string(),
		]);
		let reposts = site.beetlover.list::<FeedRepost>().await.unwrap();
		reposts.len().xpect_eq(1);
		reposts[0].value.subject.uri.clone().xpect_eq(
			post_at(&site.beetmania, "https://beetmania.beet.org/blog/post")
				.await
				.uri,
		);
		site.beetmania
			.list::<FeedRepost>()
			.await
			.unwrap()
			.xpect_empty();
	}

	/// A folder of talks given the same day as its index, beside another
	/// folder indexed that day: `closing` comes first in the folder,
	/// `opening` second.
	#[cfg(feature = "markdown")]
	async fn same_day() -> Site {
		let page = |title: &str, rest: &str| {
			format!(
				"+++\ntitle = \"{title}\"\ndescription = \"all about {title}\"\ncreated = \"2025-02-01\"\n{rest}+++\n\n# {title}"
			)
		};
		let (notes, opening, closing) = (
			page("Notes", ""),
			page("Opening", "\n[RouteMeta]\norder = 2\n"),
			page("Closing", "\n[RouteMeta]\norder = 1\n"),
		);
		let mut site = folders(&[
			("routes/notes/index.md", notes.as_str()),
			("routes/talks/opening.md", opening.as_str()),
			("routes/talks/closing.md", closing.as_str()),
		])
		.await;
		site.publish(
			"--all --announce=notes --announce=talks --announce=talks/opening --announce=talks/closing",
		)
		.await
		.unwrap();
		site
	}

	/// The second of the `createdAt` of the post of `site` embedding
	/// `path`'s page.
	#[cfg(feature = "markdown")]
	async fn created_at(site: &Site, path: &str) -> String {
		let post = post_at(
			&site.beetmania,
			&format!("https://beetmania.beet.org/{path}"),
		)
		.await;
		second(&post.value.created_at).to_string()
	}

	/// Announcements an account dates the same day are a second apart, each
	/// folder index ahead of the items in it, so an AppView lists each.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn same_day_announcements_get_distinct_instants() {
		let site = same_day().await;
		let mut instants = Vec::new();
		for path in ["notes", "talks", "talks/closing", "talks/opening"] {
			instants.push(created_at(&site, path).await);
		}
		instants.xpect_eq(vec![
			"2025-02-01T00:00:00".to_string(),
			"2025-02-01T00:00:01".into(),
			"2025-02-01T00:00:02".into(),
			"2025-02-01T00:00:03".into(),
		]);
	}

	/// A thread's replies are dated in their folder's order, not their
	/// names', each replying to the folder's announcement.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn a_thread_reads_in_folder_order() {
		let site = same_day().await;
		let talks =
			post_at(&site.beetmania, "https://beetmania.beet.org/talks").await;
		for path in ["talks/closing", "talks/opening"] {
			post_at(
				&site.beetmania,
				&format!("https://beetmania.beet.org/{path}"),
			)
			.await
			.value
			.reply
			.unwrap()
			.parent
			.xpect_eq(talks.strong_ref());
		}
		(created_at(&site, "talks/closing").await
			< created_at(&site, "talks/opening").await)
			.xpect_true();
	}

	/// The instants are the content's, so a second run writes nothing.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn a_second_run_keeps_its_instants() {
		let mut site = same_day().await;
		let versions = site.versions().await;
		site.publish("").await.unwrap();
		site.versions().await.xpect_eq(versions);
	}

	/// A backfill, dated long before the run, is announced but not reposted.
	#[beet_core::test]
	async fn no_repost_for_a_backfill() {
		let mut site = Site::new().await;
		announced(&mut site).await;
		site.beetlover
			.list::<FeedRepost>()
			.await
			.unwrap()
			.xpect_empty();
	}

	/// The fixture's folders beside notes written long ago, in a folder
	/// dating its announcements as they are posted.
	#[cfg(feature = "markdown")]
	async fn dated_as_posted() -> Site {
		folders(&[
			(
				"routes/notes/index.md",
				"+++\ntitle = \"Notes\"\ndescription = \"all about Notes\"\ncreated = \"2025-02-01\"\n\n[FolderMeta]\nannounce_date = \"posted\"\n+++\n\n# Notes",
			),
			(
				"routes/notes/old.md",
				"+++\ntitle = \"Old\"\ndescription = \"all about Old\"\ncreated = \"2025-02-01\"\nauthors = [\"actors/beetlover.md\"]\n+++\n\n# Old",
			),
		])
		.await
	}

	/// The post embedding the old note's page.
	#[cfg(feature = "markdown")]
	async fn old_note(site: &Site) -> RecordEntry<FeedPost> {
		post_at(&site.beetmania, "https://beetmania.beet.org/notes/old").await
	}

	/// An old page in a folder dating its announcements as posted goes out
	/// as news, reposted, while the folder's own keeps its `created`.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn an_announcement_dated_as_posted_is_news() {
		let mut site = dated_as_posted().await;
		let before = Timestamp::now();
		site.publish("--only=notes/old --announce=notes --announce=notes/old")
			.await
			.unwrap();
		let post = old_note(&site).await;
		let created = Timestamp::parse_iso8601(&post.value.created_at).unwrap();
		(created >= before && created <= Timestamp::now()).xpect_true();
		site.beetlover
			.list::<FeedRepost>()
			.await
			.unwrap()
			.into_iter()
			.map(|repost| repost.value.subject.uri)
			.collect::<Vec<_>>()
			.xpect_eq(vec![post.uri.clone()]);
		created_at(&site, "notes")
			.await
			.xpect_eq("2025-02-01T00:00:00");
		// the date is the post's own, so a second run writes nothing
		let versions = site.versions().await;
		site.publish("").await.unwrap();
		site.versions().await.xpect_eq(versions);
	}

	/// A post dated by its page's `created` before its folder said
	/// otherwise takes up the instant its key says it was posted, and a
	/// reannouncement is posted afresh as news.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn a_post_is_redated_as_posted() {
		let mut site = dated_as_posted().await;
		site.publish("--only=notes/old --announce=notes/old")
			.await
			.unwrap();
		let post = old_note(&site).await;
		site.beetmania
			.put(&Rkeyed::new(post.rkey().clone(), FeedPost {
				created_at: "2025-02-01T00:00:00.270Z".into(),
				..post.value.clone()
			}))
			.await
			.unwrap();
		site.publish("").await.unwrap();
		old_note(&site)
			.await
			.value
			.created_at
			.xpect_eq(post.value.created_at.clone());
		site.publish("--reannounce=notes/old").await.unwrap();
		let renewed = old_note(&site).await;
		renewed.uri.clone().xpect_not_eq(post.uri);
		(renewed.value.created_at > post.value.created_at).xpect_true();
		site.beetlover
			.list::<FeedRepost>()
			.await
			.unwrap()
			.into_iter()
			.map(|repost| repost.value.subject.uri)
			.collect::<Vec<_>>()
			.xpect_eq(vec![renewed.uri]);
	}

	/// A repost made while its announcement was fresh stays once the
	/// announcement is dated as a backfill.
	#[beet_core::test]
	async fn an_existing_repost_stays() {
		let mut site = Site::new().await;
		site.edit_post(|meta| {
			meta.created = Some(PrecisionDate::from(Timestamp::now()))
		});
		announced(&mut site).await;
		let reposts = site.beetlover.list::<FeedRepost>().await.unwrap();
		reposts.len().xpect_eq(1);
		site.edit_post(|meta| {
			meta.created = PrecisionDate::parse("2025-07-11").ok()
		});
		site.publish("").await.unwrap();
		site.beetlover
			.list::<FeedRepost>()
			.await
			.unwrap()
			.xpect_eq(reposts);
	}

	/// A reannouncement deletes the post and posts it afresh, its replies
	/// with it, each document following; one never announced refuses.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn reannounce_replaces_a_post_and_its_replies() {
		let mut site = folders(&[]).await;
		site.publish("--reannounce=talks")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`talks` has no announcement to post afresh");
		site.publish(
			"--only=talks/intro --announce=talks/intro --announce=talks",
		)
		.await
		.unwrap();
		let talks =
			post_at(&site.beetmania, "https://beetmania.beet.org/talks").await;
		let intro =
			post_at(&site.beetmania, "https://beetmania.beet.org/talks/intro")
				.await;
		site.publish("--reannounce=talks").await.unwrap();
		let posts = site.beetmania.list::<FeedPost>().await.unwrap();
		posts.len().xpect_eq(2);
		posts
			.iter()
			.any(|entry| entry.uri == talks.uri || entry.uri == intro.uri)
			.xpect_false();
		let renewed =
			post_at(&site.beetmania, "https://beetmania.beet.org/talks").await;
		let reply =
			post_at(&site.beetmania, "https://beetmania.beet.org/talks/intro")
				.await;
		reply
			.value
			.reply
			.clone()
			.unwrap()
			.root
			.xpect_eq(renewed.strong_ref());
		// the same second, at an instant the deleted post never held
		second(&renewed.value.created_at)
			.xpect_eq(second(&talks.value.created_at));
		(renewed.value.created_at != talks.value.created_at).xpect_true();
		site.document("/talks/intro")
			.await
			.value
			.bsky_post_ref
			.xpect_eq(Some(reply.strong_ref()));
	}
}
