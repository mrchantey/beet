//! A thread's seed: the posts authored beneath its actors, which a new thread
//! opens with.
use crate::prelude::*;
#[cfg(feature = "action")]
use beet_action::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "action")]
use beet_net::prelude::*;
#[cfg(feature = "action")]
use beet_scene::prelude::*;
use bevy::ecs::component::Components;
use bevy::ecs::system::SystemParam;
use core::any::TypeId;

/// The posts authored beneath a thread's actors, each credited to the actor
/// it is beneath.
///
/// A seed is a [`Post`] and its content as any entity's components, a content
/// component alone being its post's:
///
/// ```bsx
/// <CreateActor name="System" kind="System">
/// 	<PostText text="be brief"/>
/// 	<RoutePost path="notes?about={topic}"/>
/// 	<Instance document="seeds/procedure.md"/>
/// </CreateActor>
/// ```
///
/// The text of one that holds no content yet is written by the entry creating
/// the thread ([`Self::write`]), and by nothing else, a continued thread's
/// first posts being stored:
///
/// - a post whose entity has an action, ie [`RoutePost`], is what that answers
///   for the [`ThreadEntry`], an `Action<ThreadEntry, PostText>`;
/// - a document declaring `[Post]` in its frontmatter is its Markdown as
///   written, less that.
#[derive(SystemParam)]
pub(crate) struct SeedQuery<'w, 's> {
	children: Query<'w, 's, &'static Children>,
	posts: Query<'w, 's, (EntityRef<'static>, &'static Post)>,
	components: &'w Components,
	registry: Option<Res<'w, AppTypeRegistry>>,
	#[cfg(feature = "action")]
	documents: ActivationQuery<'w, 's>,
}

impl SeedQuery<'_, '_> {
	/// Each post beneath `root`, in author order.
	pub fn iter(&self, root: Entity) -> impl Iterator<Item = Entity> {
		self.children
			.iter_descendants_depth_first(root)
			.filter(|entity| self.posts.contains(*entity))
	}

	/// The entity standing for the post at `entity` in its thread, the
	/// instance of one that is a document.
	pub fn site(&self, entity: Entity) -> Entity {
		#[cfg(feature = "action")]
		if let Some((site, _)) = self.documents.of_root(entity) {
			return site;
		}
		entity
	}

	/// The post at `entity`, by `author` on `thread`: its [`Post`] and every
	/// other component with a name in a record.
	///
	/// ## Errors
	///
	/// Errors on a post holding none of the content it names.
	pub fn read(
		&self,
		entity: Entity,
		author: ActorId,
		thread: ThreadId,
	) -> Result<LoadedPost> {
		let (entity, post) = self.posts.get(entity)?;
		let mut body = Map::default();
		if let Some(registry) = &self.registry {
			let registry = registry.read();
			for registration in entity
				.archetype()
				.components()
				.iter()
				.filter_map(|id| self.components.get_info(*id)?.type_id())
				.filter(|type_id| *type_id != TypeId::of::<Post>())
				.filter_map(|type_id| registry.get(type_id))
			{
				if let Some(def) = registration.data::<ReflectLexiconDef>()
					&& let Some(component) = registration
						.data::<ReflectComponent>()
						.and_then(|component| component.reflect(entity))
					&& let Some(value) = reflect_value_ext::reflect_to_value(
						component.as_partial_reflect(),
						&registry,
					) {
					body.insert(def.def().as_str(), value);
				}
			}
		}
		LoadedPost::from_components(author, thread, post.clone(), body.into())
	}

	/// How the post at `entity` is written by the entry creating its thread,
	/// `None` where it holds its content or nothing would write it.
	#[cfg(feature = "action")]
	fn writer(&self, entity: Entity) -> Option<SeedWriter> {
		let (post, named) = self.posts.get(entity).ok()?;
		if named.content != PostText::DEF || post.contains::<PostText>() {
			None
		} else if post.contains::<ActionMeta>() {
			Some(SeedWriter::Action)
		} else {
			let (_, activation) = self.documents.of_root(entity)?;
			Some(SeedWriter::Document(activation.instance.document.clone()))
		}
	}

	/// Whether a post beneath `thread` waits for the entry creating it.
	#[cfg(feature = "action")]
	pub fn is_unwritten(&self, thread: Entity) -> bool {
		self.iter(thread).any(|post| self.writer(post).is_some())
	}

	/// Write the text of each post beneath `thread` that holds none, in author
	/// order, for `entry` creating the thread.
	///
	/// ## Errors
	///
	/// Errors on the first that cannot be written, naming it.
	#[cfg(feature = "action")]
	pub async fn write(
		world: &AsyncWorld,
		thread: Entity,
		entry: &ThreadEntry,
	) -> Result {
		let unwritten = world
			.with_state::<SeedQuery, _>(move |seeds| {
				seeds
					.iter(thread)
					.filter_map(|post| Some((post, seeds.writer(post)?)))
					.collect::<Vec<_>>()
			})
			.await;
		for (post, writer) in unwritten {
			let post = world.entity(post);
			let text = match writer {
				SeedWriter::Action => {
					post.call::<ThreadEntry, PostText>(entry.clone()).await?
				}
				SeedWriter::Document(document) => {
					PostText::new(Self::source(&post, &document).await?)
				}
			};
			post.insert(text).await?;
		}
		Ok(())
	}

	/// The Markdown of `document` as written, less its frontmatter.
	#[cfg(feature = "action")]
	async fn source(post: &AsyncEntity, document: &DocPath) -> Result<String> {
		let named = document.clone();
		let source = post
			.with_state::<PackageFilesQuery, _>(move |entity, packages| {
				packages.resolve(entity, &named)
			})
			.await??
			.get_completed()
			.await
			.map_err(|err| {
				bevyhow!("the post `{document}` could not be read: {err}")
			})?
			.1
			.to_vec()
			.xmap(String::from_utf8)?;
		Frontmatter::strip(&source).to_string().xok()
	}
}

/// What writes the text of a post holding none ([`SeedQuery::write`]).
#[cfg(feature = "action")]
enum SeedWriter {
	/// The action of its own entity.
	Action,
	/// The source of the document it is the root of.
	Document(DocPath),
}
