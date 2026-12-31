//! [`EntryPosts`]: what somebody said elsewhere, posted in a thread.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Posts said elsewhere, ie one message of a chat product or one mail, by an
/// author the thread's scene need not name.
///
/// A request carries them among its
/// [`extensions`](beet_net::prelude::Request::extensions)
/// ([`Self::stamp`]), and a [`ThreadRoute`] answering it posts them in place
/// of its own message; [`Self::apply`] posts them in a window already open.
/// Either way the author is added to the thread as they first speak and
/// joins it as any actor does, and every post lands in one step, each with
/// its [`origin`](Post::origin), so a thread takes the posts of one origin
/// once however often they are given to it.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_thread::prelude::*;
/// let ann = ThreadActor::new("Ann", ThreadActorKind::User).unwrap();
/// let entry = EntryPosts {
/// 	origin: Some("shop:1042".into()),
/// 	..EntryPosts::new(ann, ["when do you open?"])
/// };
/// let request = entry.stamp(Request::post("threads/shop"));
/// EntryPosts::of(&request).unwrap().posts.len().xpect_eq(1);
/// ```
#[derive(Debug, Clone)]
pub struct EntryPosts {
	/// Who says them. An actor of the thread by this id takes a new name
	/// given here, never another kind.
	pub author: ThreadActor,
	/// What they say, in order: text, links and files, never a tool's call
	/// or output.
	pub posts: Vec<IntoPost>,
	/// What they were brought from, unique to it, kept as each post's
	/// [`Post::origin`]. `None` posts them every time.
	pub origin: Option<SmolStr>,
	/// The origin they reply to: the first post of it the thread holds is the
	/// subject of the first of these, and one it never held is no subject.
	pub reply_to: Option<SmolStr>,
}

/// What a thread's store holds of an [`EntryPosts`], which its window may
/// not have loaded.
#[cfg(feature = "action")]
#[derive(Debug, Default, Clone)]
pub(crate) struct FoundOrigins {
	/// Whether it holds posts of the origin.
	posted: bool,
	/// The post replied to.
	reply_to: Option<PostId>,
}

impl EntryPosts {
	/// `posts` by `author`, from nowhere in particular and replying to
	/// nothing.
	pub fn new(
		author: ThreadActor,
		posts: impl IntoIterator<Item = impl Into<IntoPost>>,
	) -> Self {
		Self {
			author,
			posts: posts.into_iter().map(Into::into).collect(),
			origin: None,
			reply_to: None,
		}
	}

	/// `request` carrying these posts, replacing any it carried.
	pub fn stamp(self, mut request: Request) -> Request {
		request.extensions.insert(self);
		request
	}

	/// The posts `request` carries, if any.
	pub fn of(request: &Request) -> Option<&Self> {
		request.extensions.get::<Self>()
	}

	/// Post them in the open window `window`, answering each post, none
	/// where the thread already holds their origin.
	///
	/// They are written with the window's next flush, in one step
	/// ([`ThreadStore::flush`]).
	///
	/// ## Errors
	///
	/// Errors when `window` is no window, when one of the posts is a tool's
	/// call or output, and when the thread holds an actor of the author's id
	/// and another kind.
	#[cfg(feature = "action")]
	pub async fn apply(self, window: &AsyncEntity) -> Result<Vec<PostId>> {
		let id = window.id();
		let (store, thread) = window
			.world()
			.with(move |world: &mut World| -> Result<_> {
				let entity = world.get_entity(id)?;
				match (
					entity.get::<Thread>(),
					entity.contains::<ThreadRecords>(),
				) {
					(Some(thread), true)
						if !entity.contains::<OpenedThread>() =>
					{
						(entity.get::<ThreadStore>().cloned(), thread.clone())
							.xok()
					}
					_ => bevybail!(
						"the entity {id} is no window, has it been entered?"
					),
				}
			})
			.await?;
		let found = self.find(store.as_ref(), &thread).await?;
		window
			.world()
			.with(move |world: &mut World| -> Result<Vec<PostId>> {
				let thread = thread.id();
				let author = self.author.id().clone();
				let (joined, elsewhere) =
					world
						.with_state::<(ThreadWindows, Query<&ThreadRecords>), _>(
							|(windows, records)| {
								// another window may hold them, window sync yet to run
								let elsewhere = windows
									.of(thread, id)
									.filter_map(|window| {
										records.get(window).ok()
									})
									.any(|records| self.posted_in(records));
								(
									windows.holds_actor(thread, id, &author),
									elsewhere,
								)
							},
						);
				if elsewhere {
					return Ok(Vec::new());
				}
				let joined = joined
					|| world
						.get::<PresentActors>(id)
						.is_some_and(|present| present.contains(&author));
				let mut records = world
					.get_mut::<ThreadRecords>(id)
					.ok_or_else(|| bevyhow!("the window {id} closed"))?;
				let opened = (!joined).then(SessionOpened::default);
				let posts =
					self.post(&mut records, thread, found, opened.as_ref())?;
				if !joined && !posts.is_empty() {
					world
						.entity_mut(id)
						.entry::<PresentActors>()
						.or_default()
						.into_mut()
						.insert(author);
				}
				posts.xok()
			})
			.await
	}

	/// What `store` holds of the origins these name in `thread`.
	#[cfg(feature = "action")]
	pub(crate) async fn find(
		&self,
		store: Option<&ThreadStore>,
		thread: &Thread,
	) -> Result<FoundOrigins> {
		let mut found = FoundOrigins::default();
		let Some(store) = store else {
			return found.xok();
		};
		if let Some(origin) = &self.origin {
			found.posted =
				!store.posts_of_origin(thread, origin).await?.is_empty();
		}
		if let Some(origin) = &self.reply_to {
			found.reply_to = store
				.posts_of_origin(thread, origin)
				.await?
				.first()
				.map(LoadedPost::id);
		}
		found.xok()
	}

	/// Whether `records` hold a post of the origin.
	#[cfg(feature = "action")]
	fn posted_in(&self, records: &ThreadRecords) -> bool {
		self.origin
			.as_ref()
			.is_some_and(|origin| records.first_of_origin(origin).is_some())
	}

	/// Post them into `records` of `thread`, their author joining first by
	/// `opened` if given, answering each post, none where the records or the
	/// store, by what was `found` in it, hold their origin.
	#[cfg(feature = "action")]
	pub(crate) fn post(
		self,
		records: &mut ThreadRecords,
		thread: ThreadId,
		found: FoundOrigins,
		opened: Option<&SessionOpened>,
	) -> Result<Vec<PostId>> {
		if self.posts.is_empty() || found.posted || self.posted_in(records) {
			return Ok(Vec::new());
		}
		if self.posts.iter().any(|post| {
			matches!(
				post,
				IntoPost::FunctionCall { .. }
					| IntoPost::FunctionCallOutput { .. }
			)
		}) {
			bevybail!(
				"`{}` cannot post a tool's call or output, which only an agent's turn makes",
				self.author.id()
			);
		}
		let author = self.author.id().clone();
		match records.actor(&author) {
			Ok(held) if held.kind() != self.author.kind() => bevybail!(
				"the thread's actor `{author}` is of kind {}, so it cannot speak as {}",
				held.kind(),
				self.author.kind()
			),
			// a name is taken as it changes, never lost to an empty one
			Ok(held)
				if held == &self.author || self.author.name().is_empty() => {}
			_ => {
				records.insert_actor(self.author);
			}
		}
		if let Some(opened) = opened {
			records.join(thread, [author.clone()], opened)?;
		}
		let mut reply_to = self
			.reply_to
			.as_ref()
			.and_then(|origin| records.first_of_origin(origin))
			.map(LoadedPost::id)
			.or(found.reply_to);
		self.posts
			.into_iter()
			.map(|post| {
				let mut post = post.into_post(
					author.clone(),
					thread,
					PostStatus::Completed,
				);
				if let Some(origin) = &self.origin {
					post = post.with_origin(origin.clone());
				}
				if let Some(subject) = reply_to.take() {
					post = post.with_subject(subject);
				}
				let id = post.id();
				records.upsert_post(post);
				id
			})
			.collect::<Vec<_>>()
			.xok()
	}
}

impl ThreadRecords {
	/// The first post brought from `origin` ([`Post::origin`]).
	pub fn first_of_origin(&self, origin: &str) -> Option<&LoadedPost> {
		self.posts()
			.iter()
			.find(|post| {
				post.origin().is_some_and(|held| held.as_str() == origin)
			})
			.map(|post| &**post)
	}
}

#[cfg(all(test, feature = "action"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Two windows on one thread, a person and the agent `Coach` in each, the
	/// second opened on the newest post alone.
	async fn windows() -> (App, [Entity; 2]) {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let root = app
			.world_mut()
			.spawn(TableStore::new(InMemoryTableStore::new()))
			.id();
		let windows = [50, 1].map(|load| {
			let mut mount = MountThreadStore::new(fwd_path!("threads"));
			mount.load = load;
			app.world_mut()
				.spawn((ChildOf(root), Thread::default(), mount, children![
					ThreadActor::new("Owner", ThreadActorKind::User).unwrap(),
					ThreadActor::new("Coach", ThreadActorKind::Agent).unwrap(),
				]))
				.id()
		});
		enter(&mut app, windows[0]).await;
		(app, windows)
	}

	async fn enter(app: &mut App, window: Entity) {
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				Thread::enter(world, window, default()).await
			})
			.await
			.unwrap();
	}

	/// Apply `entry` to `window` and flush it.
	async fn apply(
		app: &mut App,
		window: Entity,
		entry: EntryPosts,
	) -> Result<Vec<PostId>> {
		app.world_mut()
			.run_async_local_then(async move |world: AsyncWorld| {
				let window = world.entity(window);
				let posts = entry.apply(&window).await?;
				ThreadStore::flush(&window).await?;
				posts.xok()
			})
			.await
	}

	fn ann(name: &str) -> ThreadActor {
		ThreadActor::new_with_id(
			actor_id!("shop-ann"),
			name,
			ThreadActorKind::User,
		)
	}

	/// What Ann says in the message `origin`.
	fn said(origin: &str, posts: &[&str]) -> EntryPosts {
		EntryPosts {
			origin: Some(origin.into()),
			..EntryPosts::new(ann("Ann"), posts.iter().copied())
		}
	}

	fn records(app: &App, window: Entity) -> &ThreadRecords {
		app.world().get::<ThreadRecords>(window).unwrap()
	}

	/// Each post of `window` that is not a log, with its author.
	fn texts(app: &App, window: Entity) -> Vec<String> {
		records(app, window)
			.content_posts()
			.map(|view| format!("{}: {}", view.actor.name(), view.post))
			.collect()
	}

	/// The author joins as they first speak, and everything they say lands
	/// under its origin, in every window and the store.
	#[beet_core::test]
	async fn a_new_author_joins_and_speaks() {
		let (mut app, [window, view]) = windows().await;
		enter(&mut app, view).await;
		for entry in [
			said("shop:1", &["hello", "a picture"]),
			said("shop:2", &["you there?"]),
		] {
			apply(&mut app, window, entry).await.unwrap();
		}
		app.update();
		for window in [window, view] {
			texts(&app, window).xpect_eq(vec![
				"Ann: hello".to_string(),
				"Ann: a picture".to_string(),
				"Ann: you there?".to_string(),
			]);
		}
		records(&app, window)
			.posts()
			.iter()
			.filter(|post| {
				SessionOpened::opens(post)
					&& post.author() == &actor_id!("shop-ann")
			})
			.count()
			.xpect_eq(1);
		let store = app.world().get::<ThreadStore>(window).unwrap().clone();
		let thread = app.world().get::<Thread>(window).unwrap().clone();
		store
			.posts_of_origin(&thread, "shop:1")
			.await
			.unwrap()
			.len()
			.xpect_eq(2);
		store.holds_origin(&thread).await.unwrap().xpect_true();
	}

	/// What a thread was told is never posted twice: by the window holding
	/// it, by one that has yet to hear, nor by one that never loaded it.
	#[beet_core::test]
	async fn an_origin_is_posted_once() {
		let (mut app, [window, view]) = windows().await;
		apply(&mut app, window, said("shop:1", &["hello"]))
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
		apply(&mut app, window, said("shop:2", &["newer"]))
			.await
			.unwrap();
		// opened on the newest post alone
		enter(&mut app, view).await;
		records(&app, view).first_of_origin("shop:1").xpect_none();
		for window in [window, view] {
			apply(&mut app, window, said("shop:1", &["hello"]))
				.await
				.unwrap()
				.xpect_empty();
		}
		apply(&mut app, window, said("shop:3", &["last"]))
			.await
			.unwrap();
		apply(&mut app, view, said("shop:3", &["last"]))
			.await
			.unwrap()
			.xpect_empty();
	}

	/// A reply's subject is the post it answers, on the first post alone, and
	/// one to a message the thread never held has none.
	#[beet_core::test]
	async fn a_reply_names_what_it_answers() {
		let (mut app, [window, _]) = windows().await;
		let asked = apply(&mut app, window, said("shop:1", &["one", "two"]))
			.await
			.unwrap();
		let mut subjects = Vec::new();
		for (origin, reply_to) in [("shop:2", "shop:1"), ("shop:3", "shop:0")] {
			let entry = EntryPosts {
				reply_to: Some(reply_to.into()),
				..said(origin, &["yes", "and"])
			};
			for post in apply(&mut app, window, entry).await.unwrap() {
				subjects
					.push(records(&app, window).post(post).unwrap().subject());
			}
		}
		subjects.xpect_eq(vec![Some(asked[0]), None, None, None]);
	}

	/// A new name is taken, and nobody speaks as an actor of another kind.
	#[beet_core::test]
	async fn an_author_keeps_its_kind() {
		let (mut app, [window, _]) = windows().await;
		apply(&mut app, window, said("shop:1", &["hello"]))
			.await
			.unwrap();
		apply(
			&mut app,
			window,
			EntryPosts::new(ann("Ann Smith"), ["renamed"]),
		)
		.await
		.unwrap();
		texts(&app, window)[1]
			.as_str()
			.xpect_eq("Ann Smith: renamed");
		apply(
			&mut app,
			window,
			EntryPosts::new(
				ThreadActor::new("Coach", ThreadActorKind::User).unwrap(),
				["I am the coach"],
			),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("`coach` is of kind agent");
		apply(
			&mut app,
			window,
			EntryPosts::new(ann("Ann"), [IntoPost::FunctionCall {
				name: "refund".into(),
				call_id: "c1".into(),
				arguments: "{}".into(),
			}]),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("cannot post a tool's call");
	}
}
