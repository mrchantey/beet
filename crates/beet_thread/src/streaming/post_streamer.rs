use crate::prelude::*;
#[cfg(feature = "action")]
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use futures_lite::Stream;

use std::pin::Pin;
use std::task::Context;
use std::task::Poll;

/// The model a streamer posts to: its provider, its slug, its endpoint and
/// the key its requests authenticate with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(Serialize, Deserialize)]
pub struct ModelDef {
	/// The provider's slug, ie `openai`.
	pub provider_slug: SmolStr,
	/// The model's slug, ie `gpt-5.4-mini`.
	pub model_slug: SmolStr,
	/// The endpoint requests post to.
	pub url: SmolStr,
	/// The key a request authenticates with, a name resolved when the request
	/// is made ([`ModelDef::authorize`]), so a scene naming a model loads with
	/// no key; `None` sends no auth.
	pub auth: Option<SecretRef>,
	/// How a request carries that key.
	#[serde(default)]
	pub auth_scheme: AuthScheme,
}

/// How a request carries its model's key ([`ModelDef::authorize`]).
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, Reflect,
)]
#[reflect(Default, Serialize, Deserialize)]
pub enum AuthScheme {
	/// `Authorization: Bearer {key}`.
	#[default]
	Bearer,
	/// The key alone in the header of this name, ie `x-api-key`.
	Header(SmolStr),
}

impl ModelDef {
	/// The answer to `request`, sent with the key of the agent at `caller`.
	///
	/// ## Errors
	///
	/// Errors where the provider answers with one, naming what it said.
	pub async fn send(
		&self,
		caller: &AsyncEntity,
		request: Request,
	) -> Result<Response> {
		self.authorize(caller, request)
			.await?
			.send()
			.await?
			.into_result()
			.await?
			.xok()
	}

	/// `request` carrying the key of the agent at `caller`, by the model's
	/// [`AuthScheme`].
	async fn authorize(
		&self,
		caller: &AsyncEntity,
		request: Request,
	) -> Result<Request> {
		let Some(key) = self.key(caller).await? else {
			return request.xok();
		};
		match &self.auth_scheme {
			AuthScheme::Bearer => request.with_auth_bearer(key.expose()),
			AuthScheme::Header(name) => {
				request.with_header_raw(name, key.expose())
			}
		}
		.xok()
	}

	/// The key of a request the agent at `caller` makes: [`auth`]
	/// read by name from the caller ([`StoredSecret::nearest`]), so a
	/// `<SecretBlock/>` declaring it answers as its launch reads it. A
	/// missing key is an error, which the turn renders as its error post.
	///
	/// [`auth`]: Self::auth
	pub async fn key(
		&self,
		caller: &AsyncEntity,
	) -> Result<Option<SecretValue>> {
		let Some(secret) = &self.auth else {
			return Ok(None);
		};
		let label = secret.label().clone();
		caller
			.with_world(move |world, entity| {
				StoredSecret::nearest(world, entity, &label)
			})
			.await?
			.get()
			.await
	}
}

pub trait PostStreamer {
	fn provider_slug(&self) -> &str;
	fn model_slug(&self) -> &str;
	/// Whether the streamer runs the tool calls it streams itself, ie a
	/// harness ([`AcpHarness`]), so its turn never runs them again.
	fn runs_own_tools(&self) -> bool { false }

	fn stream_posts(
		&self,
		caller: AsyncEntity,
	) -> BoxedFuture<'_, Result<PostStream>>;

	/// The action of a streamer component, ie [`O11sStreamer`], reading it off
	/// the caller: [`take_turn`](Self::take_turn).
	#[cfg(feature = "action")]
	fn action(
		cx: ActionContext,
	) -> impl MaybeSend + Future<Output = Result<Outcome>>
	where
		Self: Sized + Clone + Component,
	{
		async move {
			let streamer = cx.caller.get_cloned::<Self>().await?;
			Self::take_turn(ActionContext {
				caller: cx.caller,
				input: streamer,
			})
			.await
		}
	}

	/// Stream a model response into the thread's [`ThreadRecords`] as the
	/// turn of the agent at `cx.caller`, surfacing a failure as an error post
	/// rather than a swallowed error.
	///
	/// On any streaming failure (missing/invalid key, network error, or a
	/// mid-stream error event) the message is appended to the records as an
	/// [`ResponseError`] post, so it renders in the thread view as an `Error` node (TUI
	/// mode hides stderr), and the turn [`Pass`]es so a finite program still
	/// completes instead of hanging.
	///
	/// The turn honors [`InterruptTurn`]: the stream is dropped with the tool
	/// calls in flight, the turn closed as interrupted and passed, save a held
	/// call's, whose interrupt cuts what it says and leaves it open. A turn
	/// whose call is dropped, ie the loser of a `Race`, is closed as
	/// interrupted.
	///
	/// An agent carrying a [`RealtimeStreamer`] takes its turn on its
	/// connection while voice is on in its thread, and through `Self` while it
	/// is off ([`realtime`](crate::realtime), "The connection").
	#[cfg(feature = "action")]
	fn take_turn(
		cx: ActionContext<Self>,
	) -> impl MaybeSend + Future<Output = Result<Outcome>>
	where
		Self: Sized + Clone + Component,
	{
		super::post_streamer_action::take_turn(cx)
	}
}

pub type ResPartialStream =
	Pin<Box<dyn Stream<Item = Result<ResponsePartial>> + Send + Sync>>;

/// Processes typed streaming events into [`PostChanges`] values.
pub struct PostStream {
	inner: ResPartialStream,
	agent: ActorId,
	thread: ThreadId,
	// store partial posts as they are built,
	// cloning and returning on each stream part
	posts: HashMap<PostId, LoadedPost>,
	post_partial_map: PostPartialMap,
	provider_slug: SmolStr,
	model_slug: SmolStr,
	/// store the response partial with all posts drained,
	/// for using metadata.
	response: Option<ResponsePartial>,
	/// The newest post the request read, see [`ResponseMeta::read`].
	read: Option<PostId>,
}

impl PostStream {
	pub fn new(
		provider_slug: impl Into<SmolStr>,
		model_slug: impl Into<SmolStr>,
		agent: ActorId,
		thread: ThreadId,
		inner: ResPartialStream,
	) -> Self {
		Self {
			provider_slug: provider_slug.into(),
			model_slug: model_slug.into(),
			agent,
			thread,
			inner,
			posts: default(),
			post_partial_map: default(),
			response: None,
			read: None,
		}
	}

	/// Record the newest post the request read on each response's meta.
	pub fn with_read(mut self, read: Option<PostId>) -> Self {
		self.read = read;
		self
	}

	/// Returns an iterator over the collected posts.
	pub fn posts(&self) -> &HashMap<PostId, LoadedPost> { &self.posts }

	/// The final response's token usage, once the stream has finished. Useful to
	/// log prompt-cache hit rate (`cached_input_tokens / input_tokens`).
	pub fn token_usage(&self) -> Option<&TokenUsage> {
		self.response.as_ref()?.token_usage.as_ref()
	}

	pub fn meta_builder(&self) -> Result<MetaBuilder> {
		let response = self
			.response
			.as_ref()
			.ok_or_else(|| {
				bevyhow!(
					"response id is required to write posts, did the stream finish?"
				)
			})?
			.clone();
		MetaBuilder {
			provider_slug: self.provider_slug.clone(),
			model_slug: response
				.model_slug
				.unwrap_or_else(|| self.model_slug.clone()),
			response_id: response.response_id.into(),
			response_stored: response.response_stored,
			read: self.read,
		}
		.xok()
	}
}

pub struct MetaBuilder {
	provider_slug: SmolStr,
	model_slug: SmolStr,
	response_id: SmolStr,
	response_stored: bool,
	read: Option<PostId>,
}
impl MetaBuilder {
	pub fn build(&self, post_id: PostId) -> ResponseMeta {
		ResponseMeta {
			post_id,
			provider_slug: self.provider_slug.clone(),
			model_slug: self.model_slug.clone(),
			response_id: self.response_id.clone(),
			response_stored: self.response_stored,
			usage: None,
			read: self.read,
			mid_turn: false,
		}
	}
}

#[derive(Debug, Default)]
pub struct PostChanges {
	pub created: Vec<LoadedPost>,
	pub modified: Vec<LoadedPost>,
}

impl PostChanges {
	pub fn is_empty(&self) -> bool {
		self.created.is_empty() && self.modified.is_empty()
	}

	pub fn iter_all(&self) -> impl Iterator<Item = &LoadedPost> {
		self.created.iter().chain(self.modified.iter())
	}
}

impl Stream for PostStream {
	type Item = Result<PostChanges>;

	fn poll_next(
		self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<Option<Self::Item>> {
		let this = self.get_mut();
		match this.inner.as_mut().poll_next(cx) {
			Poll::Ready(Some(Ok(mut res_partial))) => {
				trace!("Streaming Event: {:#?}", res_partial);
				let post_partials = res_partial.take_posts();
				this.response = res_partial.xsome();

				// get next state without the posts
				let changes = this.post_partial_map.apply_posts(
					&mut this.posts,
					&this.agent,
					this.thread,
					post_partials,
				)?;

				Poll::Ready(Some(Ok(changes)))
			}
			Poll::Ready(Some(Err(err))) => Poll::Ready(Some(Err(err))),
			Poll::Ready(None) => Poll::Ready(None),
			Poll::Pending => Poll::Pending,
		}
	}
}

#[cfg(test)]
#[cfg(feature = "action")]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn model(auth: &str) -> ModelDef {
		ModelDef {
			provider_slug: "test".into(),
			model_slug: "test-model".into(),
			url: "http://127.0.0.1".into(),
			auth: Some(SecretRef::new(auth)),
			auth_scheme: default(),
		}
	}

	/// A key resolves through the caller's nearest store when the request is
	/// made, and a missing one names itself and where to set it, the error
	/// post a turn renders.
	#[beet_core::test]
	async fn key_reads_the_nearest_store() {
		let store = SecretStore::new(MemorySecretStore::default());
		store
			.create(
				&SecretRef::new("TEST_MODEL_KEY"),
				"token",
				None,
				SecretRoll::Remint,
			)
			.await
			.unwrap();
		let mut world = AsyncPlugin::world();
		let root = world.spawn(store).id();
		let agent = world.spawn(ChildOf(root)).id();
		world
			.run_async_local_then(move |world| async move {
				let agent = world.entity(agent);
				model("TEST_MODEL_KEY")
					.key(&agent)
					.await
					.unwrap()
					.unwrap()
					.expose()
					.xpect_eq("token");
				model("TEST_MODEL_MISSING")
					.key(&agent)
					.await
					.unwrap_err()
					.to_string()
					.xpect_contains("set the `TEST_MODEL_MISSING` record");
			})
			.await;
	}
}
