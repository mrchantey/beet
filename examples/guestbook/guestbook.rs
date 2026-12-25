//! # Guestbook - a scene with a compiled word of its own
//!
//! The finished code of the tutorial "Extend the engine"
//! (`site/routes/docs/tutorials/guestbook-plugins.md`), which quotes this file:
//! a runtime adding one action to beet's own, reading its scene, `main.bsx`,
//! and the book it saves from the directory it runs in.
//!
//! ## Running the Example
//!
//! ```sh
//! cd examples/guestbook
//!
//! # sign the book, kept in `guestbook.json`
//! cargo run --example guestbook --features=router,http_server,fs,json -- --server=cli sign --body='{"name":"Ada","message":"hello"}'
//!
//! # read it back in a fresh process
//! cargo run --example guestbook --features=router,http_server,fs,json -- --server=cli list
//!
//! # serve it at http://localhost:8080
//! cargo run --example guestbook --features=router,http_server,fs,json -- --server=http
//! ```
use beet::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// Where the book is kept, relative to the entry's store root.
const BOOK_PATH: FwdPath = fwd_path!("guestbook.json");

/// One signature in the book.
#[derive(Debug, Clone, Reflect, Serialize, Deserialize)]
struct Entry {
	name: String,
	message: String,
}

/// Append an entry to the book, then write the whole book back through the
/// nearest ancestor store.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
async fn SignGuestbook(cx: ActionContext<Entry>) -> Result<String> {
	let name = cx.input.name.clone();
	let entry = Value::from_serde(&cx.input)?;
	let book = cx
		.caller
		.with_state::<RecordQuery, _>(move |entity, mut records| {
			let sign = |entries: &mut Value| -> Result {
				entries.as_list_mut()?.push(entry);
				Ok(())
			};
			records.with_field(entity, &book_field(), sign)??;
			records.get(entity, &RecordPath::Ancestor).cloned()
		})
		.await??;
	let store = cx.caller.get_in_ancestors_cloned::<BlobStore>().await?;
	save_book(&store, &book).await?;
	Ok(format!("thanks for signing, {name}"))
}

/// The list every part of the guestbook addresses.
fn book_field() -> FieldRef {
	FieldRef::new("entries").with_init(Value::List(Vec::new()))
}

/// Write the whole book back as pretty JSON.
async fn save_book(store: &BlobStore, book: &Value) -> Result {
	let bytes = MediaType::Json
		.serialize_with_options(book, SerializeOptions { pretty: true })?;
	store.insert(&BOOK_PATH, bytes).await?;
	Ok(())
}

/// The vocabulary this binary adds to beet.
struct GuestbookPlugin;

impl Plugin for GuestbookPlugin {
	fn build(&self, app: &mut App) { app.register_type::<SignGuestbook>(); }
}

fn main() -> AppExit {
	App::new()
		.add_plugins(BeetPlugins)
		.add_plugins(GuestbookPlugin)
		.add_systems(Startup, load_entry)
		.run()
}

/// Build the entry on the async runtime, so every store read is awaited.
fn load_entry(world: &mut World) {
	world.run_async_local(async move |world: AsyncWorld| {
		if let Err(err) = build_entry(&world).await {
			error!("{err}");
			world.write_message(AppExit::error()).await;
		}
	});
}

/// Read `main.bsx` and the saved book through the store, then build the scene
/// onto a root carrying both.
async fn build_entry(world: &AsyncWorld) -> Result {
	let store = BlobStore::new(FsStore::new(AbsPath::new(".")?));
	let source = store
		.get_media(&fwd_path!("main.bsx"))
		.await?
		.as_utf8()?
		.to_string();
	let book = load_book(&store).await?;
	world
		.with(move |world: &mut World| -> Result {
			let template = BsxParser::body(world, &source)?;
			let root = world.spawn((store, book)).id();
			world.entity_mut(root).insert_template(template)?;
			Ok(())
		})
		.await
}

/// The saved book, empty when nothing was ever signed.
async fn load_book(store: &BlobStore) -> Result<Record> {
	let path = BOOK_PATH;
	match store.exists(&path).await? {
		true => store
			.get(&path)
			.await?
			.xmap(|bytes| MediaType::Json.deserialize::<Value>(&bytes))?
			.xmap(Record::inline)
			.xok(),
		false => Record::inline(value!({ "entries": [] })).xok(),
	}
}
