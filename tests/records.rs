//! The acceptance suite for records, over the `tests/records` fixture: one
//! counter document placed twice on a page, each instance holding an inline
//! record of its own, named by its place, and a user's todos, a seeded
//! collection of named records, a motto edited in a draft, and a count
//! carried in the page's url, each but the last kept on the user's device in
//! the `UserTableStore` the package designates, beside the patches a user
//! lays over the entry's theme, by hand or through its inspector, the whole
//! space reset or synced with the `SyncTableStore` that stands for the
//! user's other devices, a checkout reading the user's profiles from their
//! public repo and, by the permission they give it in place, their home,
//! and the package's swatch files listed beside the user's swatches, every
//! row's verb, mark and unsaved edit, the open row's carried through a
//! reload in the url, and the package's stickers in a `<Designer>`, a second
//! design edited, saved and committed from one page, and a table typed into,
//! its formulas following. Every case but the checkout's runs on every surface:
//! booted into an in-process terminal and onto pixels, where the device's store is the
//! package store a reboot reads again, and served as the binary serves it to
//! a real tab, whose runtime keeps the records in the browser's storage.
//!
//! ```sh
//! just test-records           # the terminal half
//! just test-records-browser   # the browser half too, building the fixture's runtime first
//! ```
beet::test_main!();

use beet::prelude::*;
use bevy::input::keyboard::Key;

/// The fixture's directory, the entry's source directory.
const ENTRY_DIR: &str = "tests/records";
/// The entry document within it.
const ENTRY: &str = "main.bsx";
/// What a store must hold: the entry and its documents; the browser's also
/// the runtime its page boots.
const SEEDED: &[&str] = &[
	ENTRY,
	"counters.bsx",
	"Counter.bsx",
	"todos.bsx",
	"chores.bsx",
	"theme.bsx",
	"profile.bsx",
	"draft.bsx",
	"record_params.bsx",
	"swatches.bsx",
	"Swatch.bsx",
	"swatches/blue.json",
	"swatches/green.json",
	"table.bsx",
	"stickers.bsx",
	"Sticker.bsx",
	"stickers/default.json",
	"stickers/square.json",
	"scripts/sticker.js",
	"seeds/todos.json",
	"seeds/chores.json",
	"templates/Shell.bsx",
];
/// The user's records, every table in one file of the device's store.
const STORED: &str = ".records/@root.json";
/// The tables the user's space syncs with, in the package store.
const SYNCED: &str = ".sync/@root.json";
/// A terminal's viewport in cells, tall enough that no case scrolls: the
/// theme page's inspector shows a color's parts above its reset.
const TERMINAL: UVec2 = UVec2::new(100, 60);
/// The runtime a browser's page boots, as `just build-wasm-records` builds it
/// into the fixture.
const RUNTIME: &[&str] = &[
	"runtime/beet-ui/browser/main.wasm",
	"runtime/beet-ui/browser/main.js",
];

/// The fixture booted into a [`TERMINAL`].
async fn terminal() -> TuiHost {
	let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
	TuiHost::boot(BlobStore::new(store), ENTRY, TERMINAL).await
}

/// The fixture's page on pixels, tall enough that nothing is scrolled away.
async fn pixels() -> PixelHost {
	let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
	PixelHost::boot(BlobStore::new(store), ENTRY, UVec2::new(1200, 2600)).await
}

/// The fixture served and its page opened, the runtime booting at once.
async fn browser() -> BrowserHost {
	let paths = [SEEDED, RUNTIME].concat();
	let store = ExampleStore::seeded(ENTRY_DIR, &paths).await;
	let mut host = BrowserHost::serve(store, ENTRY, "").await;
	host.load("/").await;
	host
}

/// One document placed twice holds two counts, each surviving a reload,
/// the next session of the same user, and each keeping the default of the
/// `verb` field neither passes.
async fn two_counters_hold_two_counts(mut host: impl SurfaceHost) {
	host.wait_for("beets counted 0").await;
	host.wait_for("carrots counted 0").await;
	host.click_text("More beets").await;
	host.wait_for("beets counted 1").await;
	host.click_text("More beets").await;
	host.click_text("More carrots").await;
	host.wait_for("beets counted 2").await;
	host.wait_for("carrots counted 1").await;
	host.reload().await;
	host.wait_for("beets counted 2").await;
	host.wait_for("carrots counted 1").await;
	host.close().await;
}

/// The todos page, its seed's one todo shown.
async fn todos(host: &mut impl SurfaceHost) {
	host.goto("/todos").await;
	host.wait_for("plant done false").await;
}

/// The user's todos are created, ticked and listed across a reload, the
/// seed's todo copied once by the first write.
async fn todos_are_created_ticked_and_listed(mut host: impl SurfaceHost) {
	todos(&mut host).await;
	host.click_text("Add water").await;
	host.wait_for("water done false").await;
	host.click_text("Tick plant").await;
	host.wait_for("plant done true").await;
	host.reload().await;
	host.wait_for("plant done true").await;
	host.wait_for("water done false").await;
	host.count_text("plant done").await.xpect_eq(1);
	host.close().await;
}

/// A collection its user emptied stays empty across a reload and a later
/// write: the seed is never read again once copied.
async fn an_emptied_collection_stays_empty(mut host: impl SurfaceHost) {
	todos(&mut host).await;
	host.click_text("Remove plant").await;
	host.wait_for_absence("plant done").await;
	host.reload().await;
	host.wait_for("Add water").await;
	host.click_text("Add water").await;
	host.wait_for("water done false").await;
	host.shows("plant done").await.xpect_false();
	host.close().await;
}

/// The keyboard is never dropped to nowhere. A row removed from under it gives it
/// to the same button of the next, and undoing that gives it back. A row somebody
/// else removes takes it only from who was on it, and from who was typing to no
/// field or button of another. A row added by a press is where its user types
/// next, what is drawn in place of a part has it after that part, and the last row
/// leaves it with what adds one.
async fn the_keyboard_keeps_its_place(mut host: impl SurfaceHost) {
	host.goto("/chores").await;
	host.wait_for("Remove mulch").await;

	// a row of their own
	host.click_text("Remove prune").await;
	host.wait_for_absence("Remove prune").await;
	host.wait_for_focus("Remove mulch").await;
	host.wait_for("Removed prune").await;
	host.click_text("Undo").await;
	host.wait_for("Remove prune").await;
	host.wait_for_focus("Remove prune").await;

	// somebody else's, from beside them
	host.activate("Remove weed").await;
	host.wait_for_absence("Remove weed").await;
	host.focused_name()
		.await
		.xpect_eq(Some("Remove prune".into()));
	// and the row they were typing in
	host.click_control("prune").await;
	host.type_text(" it").await;
	host.activate("Remove prune it").await;
	host.wait_for_absence("Remove prune").await;
	host.wait_for_focus("chore: Remove mulch").await;
	host.type_text("more").await;
	host.shows("mulchmore").await.xpect_false();

	// a part drawn in place of another
	host.click_text("Sign out").await;
	host.wait_for_focus("handle").await;

	// one added by a press of their own
	host.click_text("Add a chore").await;
	host.wait_for_focus("title").await;
	host.type_text("water").await;
	host.wait_for("Remove water").await;
	// and one they never asked for
	host.click_text("Remove mulch").await;
	host.wait_for_focus("Remove water").await;
	host.activate("Add a chore").await;
	host.wait_for_count("chore: ", 2).await;
	host.focused_name()
		.await
		.xpect_eq(Some("Remove water".into()));

	// the last of them leaves it with what adds one
	host.reload().await;
	host.wait_for("Remove water").await;
	host.click_text("Remove water").await;
	host.wait_for_absence("Remove water").await;
	host.wait_for_focus("Remove").await;
	host.click_text("Remove").await;
	host.wait_for_absence("chore: ").await;
	host.wait_for_focus("Add a chore").await;
	host.close().await;
}

/// Resetting the user's space shows the package's records again, the seed's todo
/// read anew, across a reload.
async fn a_reset_space_shows_the_seed_again(mut host: impl SurfaceHost) {
	todos(&mut host).await;
	host.click_text("Add water").await;
	host.wait_for("water done false").await;
	host.click_text("Tick plant").await;
	host.wait_for("plant done true").await;
	host.click_text("Reset my space").await;
	host.wait_for("plant done false").await;
	host.wait_for_absence("water done").await;
	host.reload().await;
	host.wait_for("plant done false").await;
	host.shows("water done").await.xpect_false();
	host.close().await;
}

/// What one device writes reaches another by a sync, and stays there
/// across a reload.
async fn todos_sync_between_devices(mut host: impl DeviceHost) {
	todos(&mut host).await;
	host.click_text("Add water").await;
	host.wait_for("water done false").await;
	host.click_text("Tick plant").await;
	host.wait_for("plant done true").await;
	host.click_text("Sync my space").await;
	// water is the last record pushed, so the push is whole
	synced(&mut host, "water").await;
	host.forget_device().await;
	host.wait_for("plant done false").await;
	host.shows("water done").await.xpect_false();
	host.click_text("Sync my space").await;
	host.wait_for("water done false").await;
	host.wait_for("plant done true").await;
	host.reload().await;
	host.wait_for("plant done true").await;
	host.wait_for("water done false").await;
	host.close().await;
}

/// Wait for the tables the fixture's space syncs with to hold `text`.
async fn synced(host: &mut impl DeviceHost, text: &str) {
	let path = fwd_path!(SYNCED);
	poll_ext::poll_async_with(
		async || {
			host.step().await;
			let held = match host.package_store().get(&path).await {
				Ok(bytes) => String::from_utf8_lossy(&bytes).contains(text),
				Err(_) => false,
			};
			match held {
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			}
			.xok()
		},
		Duration::from_secs(30),
		poll_ext::DEFAULT_INTERVAL,
	)
	.await
	.unwrap();
}

/// A user's patch to the entry's theme, kept on their device, repaints
/// the page on the next session and the session after it.
async fn a_users_theme_patch_repaints_the_page(mut host: impl DeviceHost) {
	host.wait_for("beets counted 0").await;
	let authored = host.color_of("beets counted 0").await;
	host.put_patch(
		PatchRecord::parse(
			// the entry's `<Router>`, its theme the pages' nearest
			"main.bsx#0/CallOnReady.0/Router.0/org.beet.ui#theme",
			// a blue seed, whose neutrals the text wears are plainly unlike
			// the author's crimson
			PatchOp::Set(value!({
				"color": { "Srgba": { "red": 0.0, "green": 0.0, "blue": 1.0, "alpha": 1.0 } }
			})),
		)
		.unwrap(),
	)
	.await;
	host.reload().await;
	host.wait_for("beets counted 0").await;
	let patched = host.wait_for_recolor("beets counted 0", authored).await;
	host.reload().await;
	host.wait_for("beets counted 0").await;
	host.wait_for_recolor("beets counted 0", authored)
		.await
		.xpect_eq(patched);
	host.close().await;
}

/// The draft page, the motto shown as stored beside it and beneath it.
async fn draft(host: &mut impl SurfaceHost, saved: &str, drafted: &str) {
	host.wait_for(&format!("saved motto {saved}")).await;
	host.wait_for(&format!("drafted motto {drafted}")).await;
}

/// A draft's edit is seen beneath it alone, gone by its discard, and saved
/// into the user's records by its save, read beside it across a reload.
async fn a_draft_is_saved_or_discarded(mut host: impl SurfaceHost) {
	host.goto("/draft").await;
	draft(&mut host, "beets", "beets").await;
	host.click_text("Draft carrots").await;
	draft(&mut host, "beets", "carrots").await;
	host.click_text("Discard draft").await;
	draft(&mut host, "beets", "beets").await;
	host.click_text("Draft carrots").await;
	draft(&mut host, "beets", "carrots").await;
	host.click_text("Save draft").await;
	draft(&mut host, "carrots", "carrots").await;
	host.reload().await;
	draft(&mut host, "carrots", "carrots").await;
	host.close().await;
}

/// The entry's seed color as the theme page's inspector shows it.
const AUTHORED: &str = "#9c1f4a";

/// A key changed in the inspector recolors the page live and survives a
/// reload, its reset shows the author's key again, and so does the reset
/// of the whole.
async fn the_inspector_recolors_the_page(mut host: impl SurfaceHost) {
	host.goto("/theme").await;
	host.wait_for("Applies to").await;
	let authored = host.color_of("themed text").await;
	host.set_color(AUTHORED, "#0000ff").await;
	let patched = host.wait_for_recolor("themed text", authored).await;
	host.reload().await;
	host.wait_for("Applies to").await;
	host.wait_for_recolor("themed text", authored)
		.await
		.xpect_eq(patched);
	host.click_text("Reset color").await;
	host.wait_for_recolor("themed text", patched)
		.await
		.xpect_eq(authored);
	host.set_color(AUTHORED, "#0000ff").await;
	host.wait_for_recolor("themed text", authored).await;
	host.click_text("Reset all").await;
	host.wait_for_recolor("themed text", patched)
		.await
		.xpect_eq(authored);
	host.close().await;
}

/// The theme as its user wears it kept as a named palette, a record of the
/// theme's own collection, then applied again after a reset of the whole:
/// the page wearing it at once, across a reload.
async fn a_named_palette_is_kept_and_applied(mut host: impl SurfaceHost) {
	host.goto("/theme").await;
	host.wait_for("Applies to").await;
	let authored = host.color_of("themed text").await;
	host.set_color(AUTHORED, "#0000ff").await;
	let blue = host.wait_for_recolor("themed text", authored).await;
	host.click_control_of("Palette name", 0).await;
	host.type_text("ocean").await;
	host.click_text("Keep this palette").await;
	host.wait_for("Apply ocean").await;
	host.click_text("Reset all").await;
	host.wait_for_recolor("themed text", blue)
		.await
		.xpect_eq(authored);
	host.click_text("Apply ocean").await;
	host.wait_for_recolor("themed text", authored)
		.await
		.xpect_eq(blue);
	host.reload().await;
	host.wait_for("Apply ocean").await;
	host.wait_for_recolor("themed text", authored)
		.await
		.xpect_eq(blue);
	host.close().await;
}

/// The `RecordParams` page at its query, the count edited once.
async fn record_params_edited(host: &mut impl SurfaceHost) {
	host.goto("/record-params?utm_source=x&count=2&name=r%C3%B6ben")
		.await;
	host.wait_for("url count 2 of röben").await;
	// arriving rewrites nothing
	host.location()
		.await
		.xpect_contains("/record-params?utm_source=x&count=2&name=r%C3%B6ben");
	host.click_text("Count up").await;
	host.wait_for("url count 3 of röben").await;
	host.wait_for_location(
		"/record-params?utm_source=x&count=3&name=r%C3%B6ben",
	)
	.await;
}

/// A params-bound record's page reads its url in the first paint, encoded unicode
/// included, arriving rewrites nothing, and an edit replaces its own param
/// in place, every other param kept and no history entry added, so back
/// leaves the page and a reload reads the edit.
async fn the_url_carries_the_count(mut host: impl SurfaceHost) {
	host.goto("/draft").await;
	host.wait_for("saved motto").await;
	record_params_edited(&mut host).await;
	host.back().await;
	host.wait_for("saved motto").await;
	record_params_edited(&mut host).await;
	host.reload().await;
	host.wait_for("url count 3 of röben").await;
	host.close().await;
}

/// The swatches page, the package's two files listed as upstream's.
async fn swatches(host: &mut impl SurfaceHost) {
	host.goto("/swatches").await;
	host.wait_for("row blue is upstream hue blue").await;
	host.wait_for("row green is upstream hue green").await;
}

/// A file opened and edited in the draft is marked unsaved on its row,
/// saved as the user's patch over it, marked changed across a reload, and
/// reverted to what the package holds.
async fn a_file_is_edited_saved_and_reverted(mut host: impl SurfaceHost) {
	swatches(&mut host).await;
	host.click_text("Open blue").await;
	host.wait_for("editing hue blue").await;
	host.click_text("Hue navy").await;
	host.wait_for("row blue is upstream unsaved hue navy").await;
	host.click_text("Save draft").await;
	host.wait_for("row blue is changed hue navy").await;
	host.reload().await;
	host.wait_for("row blue is changed hue navy").await;
	host.wait_for("editing hue navy").await;
	host.click_text("Revert").await;
	host.wait_for("row blue is upstream hue blue").await;
	host.close().await;
}

/// A stored todo its fields refuse is shown as its default and marked,
/// its bytes untouched across a reload, and gone by its reset.
async fn an_invalid_todo_is_marked_until_reset(mut host: impl DeviceHost) {
	let planted = r#"{"org.beet.beetmania.todo":{"3lf2a7kq3xc2a":{"$type":"org.beet.beetmania.todo","title":"plant","done":"yes"}}}"#;
	host.put_device(STORED, planted.into()).await;
	host.goto("/todos").await;
	host.reload().await;
	host.wait_for_class("record-invalid", true).await;
	host.shows("plant done").await.xpect_false();
	host.reload().await;
	host.wait_for_class("record-invalid", true).await;
	host.device(STORED).await.xpect_eq(planted);
	// the row's own, its title the default
	host.click_text("Reset").await;
	host.wait_for_class("record-invalid", false).await;
	host.device(STORED)
		.await
		.xnot()
		.xpect_contains("3lf2a7kq3xc2a");
	host.allow_faults("is invalid: done: expected bool, got str");
	host.close().await;
}

/// An edit too long for a url leaves the url as last written and marks the
/// record, until an edit fits again.
async fn an_overflowing_edit_is_marked(mut host: impl DeviceHost) {
	host.goto("/record-params").await;
	host.click_text("Count up").await;
	host.wait_for_location("/record-params?count=1").await;
	host.click_text("Lengthen name").await;
	host.wait_for_class("record-params-overflow", true).await;
	host.location().await.xnot().xpect_contains("name=");
	host.click_text("Shorten name").await;
	host.wait_for_class("record-params-overflow", false).await;
	host.wait_for_location("name=beet").await;
	host.allow_faults("longer than the 2048 a `RecordParams` writes");
	host.close().await;
}

/// Two rows mid-edit each keep their edit, and a reload keeps the open
/// row's alone, carried in the url, the draft ending with its tab.
async fn the_open_rows_edit_survives_a_reload(mut host: impl SurfaceHost) {
	swatches(&mut host).await;
	host.click_text("Open blue").await;
	host.click_text("Hue navy").await;
	host.wait_for("row blue is upstream unsaved hue navy").await;
	host.click_text("Open green").await;
	host.wait_for("editing hue green").await;
	host.click_text("Hue lime").await;
	host.wait_for("row green is upstream unsaved hue lime")
		.await;
	host.wait_for("row blue is upstream unsaved hue navy").await;
	host.wait_for_location("/swatches?swatch=green&hue=lime")
		.await;
	host.reload().await;
	host.wait_for("row green is upstream unsaved hue lime")
		.await;
	host.wait_for("editing hue lime").await;
	host.wait_for("row blue is upstream hue blue").await;
	host.close().await;
}

/// Save as creates a swatch of the user's from a file's edit, refused
/// over one they hold, which keeps its value as the edit keeps its own,
/// the file left as the package holds it.
async fn save_as_never_overwrites(mut host: impl SurfaceHost) {
	swatches(&mut host).await;
	host.click_text("New teal").await;
	host.wait_for("row teal is created hue teal").await;
	host.click_text("Open blue").await;
	host.click_text("Hue navy").await;
	host.wait_for("row blue is upstream unsaved hue navy").await;
	host.click_text("Save as teal").await;
	host.wait_for("row teal is created hue teal").await;
	host.wait_for("row blue is upstream unsaved hue navy").await;
	host.click_text("Save as navy").await;
	host.wait_for("row navy is created hue navy").await;
	// the refusal raised by then, the save as after it having landed
	host.allow_faults("a create never overwrites");
	host.wait_for("editing hue navy").await;
	host.wait_for("row blue is upstream hue blue").await;
	host.wait_for("row teal is created hue teal").await;
	host.close().await;
}

/// A swatch of the user's is renamed in one apply, kept open, then
/// deleted, its delete undone from its toast, across a reload.
async fn a_swatch_is_renamed_deleted_and_restored(mut host: impl SurfaceHost) {
	swatches(&mut host).await;
	host.click_text("New teal").await;
	host.wait_for("row teal is created hue teal").await;
	host.click_text("Open teal").await;
	host.click_text("Rename rose").await;
	host.wait_for("row rose is created hue teal").await;
	host.wait_for_absence("row teal").await;
	host.wait_for("editing hue teal").await;
	host.click_text("Delete").await;
	host.wait_for_absence("row rose").await;
	// in no color of the page's, which a toast inverts
	host.wait_for("Undo").await;
	let undo = host.color_of("Undo").await;
	undo.xpect_some();
	undo.xpect_not_eq(host.color_of("row blue is upstream").await);
	host.click_text("Undo").await;
	host.wait_for("row rose is created hue teal").await;
	host.reload().await;
	host.wait_for("row rose is created hue teal").await;
	host.close().await;
}

/// A swatch another session on the device wrote is listed with the user's
/// own as the page reads its layers again.
async fn an_external_swatch_is_listed(mut host: impl DeviceHost) {
	swatches(&mut host).await;
	host.put_record(
		"org.beet.beetmania.swatch",
		"plum",
		value!({ "hue": "plum" }),
	)
	.await;
	host.reload().await;
	host.wait_for("row plum is created hue plum").await;
	host.close().await;
}

/// The alternative text of the sticker the designer's preview draws.
const STICKER: &str = "The sticker";

/// The stickers page, the second designer, the package's sticker open and
/// drawn beside the package's two: the drawing it shows.
async fn stickers(host: &mut impl SurfaceHost) -> String {
	host.goto("/stickers").await;
	host.wait_for("sticker of 5 sides at hue 140").await;
	host.wait_for("Open default, upstream").await;
	host.wait_for("Open square, upstream").await;
	host.picture(STICKER).await
}

/// A second design gets a working designer from its document, its drawing
/// script and one page: a preset opened and drawn, a knob's edit redrawing
/// it and marking its row unsaved, then saved as the user's own under the
/// name typed beside the list, kept across a reload.
async fn a_sticker_is_designed_and_saved(mut host: impl SurfaceHost) {
	let packaged = stickers(&mut host).await;
	host.click_text("Open square").await;
	host.wait_for("sticker of 4 sides at hue 30").await;
	let square = host.wait_for_picture(STICKER, &packaged).await;
	host.click_control_of("Hue", 0).await;
	host.type_text("0").await;
	host.press(Key::Tab).await;
	host.wait_for("sticker of 4 sides at hue 300").await;
	host.wait_for_picture(STICKER, &square).await;
	// the row's label wraps in a terminal's narrow panel
	host.wait_for_in_order(&["Open square,", "unsaved"]).await;
	host.click_control_of("Design name", 0).await;
	host.type_text("dusk").await;
	host.click_text("Save as new").await;
	host.wait_for("Open dusk, created").await;
	host.reload().await;
	host.wait_for("Open dusk, created").await;
	host.click_text("Open dusk").await;
	host.wait_for("sticker of 4 sides at hue 300").await;
	host.close().await;
}

/// The package's sticker edited by its author, who runs the package from
/// its source, and committed: the package's file rewritten in place, here
/// on a terminal and through the source launch serving a tab, its row
/// upstream with no patch of theirs over it.
async fn the_packages_sticker_is_committed(mut host: impl DeviceHost) {
	stickers(&mut host).await;
	host.click_control_of("Hue", 0).await;
	host.press(Key::Backspace).await;
	host.type_text("5").await;
	host.press(Key::Tab).await;
	host.wait_for("sticker of 5 sides at hue 145").await;
	// the row's label wraps in a terminal's narrow panel
	host.wait_for_in_order(&["Open default,", "unsaved"]).await;
	host.click_text("Commit").await;
	committed(&mut host, "stickers/default.json", 145).await;
	host.wait_for_absence("unsaved").await;
	host.wait_for("Open default, upstream").await;
	host.reload().await;
	host.wait_for("sticker of 5 sides at hue 145").await;
	host.close().await;
}

/// Wait for the package's sticker file at `path` to hold `hue`.
async fn committed(host: &mut impl DeviceHost, path: &str, hue: u64) {
	let path = FwdPath::new(path).unwrap();
	poll_ext::poll_async_with(
		async || {
			host.step().await;
			let held = match host.package_store().get(&path).await {
				Ok(bytes) => {
					Value::parse_json(&String::from_utf8_lossy(&bytes))
						.is_ok_and(|file| {
							file["value"]["hue"] == Value::from(hue)
						})
				}
				Err(_) => false,
			};
			match held {
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			}
			.xok()
		},
		Duration::from_secs(30),
		poll_ext::DEFAULT_INTERVAL,
	)
	.await
	.unwrap();
}

/// A cell shows its formula while it is typed in and its answer after,
/// Enter commits and goes on in the row below, Escape puts back what was
/// there, and a price bound to a record is written when it is left, there
/// across a reload.
async fn a_table_is_typed_into(mut host: impl SurfaceHost) {
	host.goto("/table").await;
	// 3 * 70 + 5 * 80
	host.wait_for("610").await;
	host.click_text("210").await;
	host.wait_for("=Price * Qty").await;
	host.press(Key::End).await;
	host.type_text(" + 1").await;
	host.wait_for("=Price * Qty + 1").await;
	// a draft is no answer yet
	host.shows("610").await.xpect_true();
	host.press(Key::Enter).await;
	host.wait_for("211").await;
	host.wait_for("611").await;
	// the focus went on to the cost below
	host.wait_for("=Price * Qty").await;
	host.press(Key::End).await;
	host.type_text(" + nope").await;
	host.wait_for("=Price * Qty + nope").await;
	host.press(Key::Escape).await;
	host.wait_for_absence("nope").await;
	host.press(Key::Enter).await;
	host.wait_for("=sum(Cost)").await;
	// the last row's Enter leaves the table
	host.press(Key::Enter).await;
	host.wait_for_absence("=").await;
	host.wait_for("611").await;
	host.click_text("3").await;
	host.press(Key::End).await;
	host.type_text("0").await;
	host.press(Key::Enter).await;
	// 30 * 70 + 1
	host.wait_for("2101").await;
	host.wait_for("2501").await;
	host.reload().await;
	// the record alone is kept
	host.wait_for("2500").await;
	host.close().await;
}

on_every_surface!(
	a_sticker_is_designed_and_saved,
	the_packages_sticker_is_committed,
	a_file_is_edited_saved_and_reverted,
	the_open_rows_edit_survives_a_reload,
	save_as_never_overwrites,
	a_swatch_is_renamed_deleted_and_restored,
	an_external_swatch_is_listed,
	the_url_carries_the_count,
	an_overflowing_edit_is_marked,
	an_invalid_todo_is_marked_until_reset,
	two_counters_hold_two_counts,
	todos_are_created_ticked_and_listed,
	an_emptied_collection_stays_empty,
	the_keyboard_keeps_its_place,
	a_users_theme_patch_repaints_the_page,
	a_reset_space_shows_the_seed_again,
	todos_sync_between_devices,
	the_inspector_recolors_the_page,
	a_named_palette_is_kept_and_applied,
	a_draft_is_saved_or_discarded,
	a_table_is_typed_into,
);

/// A surface whose device store a case writes as another session on the
/// same device would, the next reload reading what it wrote.
trait DeviceHost: SurfaceHost {
	/// Lay `patch` in the user's space on this device, written as the runtime's
	/// [`Records`] writes it into the fixture's `.records` tables.
	async fn put_patch(&mut self, patch: PatchRecord) {
		let tables = BlobStore::temp();
		Records::user(JsonTableStore::over(tables.clone()).unwrap())
			.put_patch(patch)
			.await
			.unwrap();
		for (path, body) in tables.get_all().await.unwrap() {
			self.put_device(&format!(".records/{path}"), body.to_vec())
				.await;
		}
	}
	/// Put the record `key` of `collection` in the user's space on this
	/// device, as [`put_patch`](Self::put_patch) writes.
	async fn put_record(&mut self, collection: &str, key: &str, value: Value) {
		let tables = BlobStore::temp();
		let collection = Nsid::parse(collection).unwrap();
		Records::user(JsonTableStore::over(tables.clone()).unwrap())
			.with_collection(collection.clone(), Owner::User)
			.put(
				&RecordId::named(collection, Rkey::parse(key).unwrap()),
				value,
			)
			.await
			.unwrap();
		for (path, body) in tables.get_all().await.unwrap() {
			self.put_device(&format!(".records/{path}"), body.to_vec())
				.await;
		}
	}
	/// Write `body` at `path` in the device's store.
	async fn put_device(&mut self, path: &str, body: Vec<u8>);
	/// The text at `path` in the device's store.
	async fn device(&mut self, path: &str) -> String;
	/// Whether an element of the page carries `class`, the mark a stylesheet
	/// draws.
	async fn has_class(&mut self, class: &str) -> bool;
	/// Wait until an element carries `class`, or none does.
	async fn wait_for_class(&mut self, class: &str, carried: bool) {
		poll_ext::poll_async_with(
			async || {
				self.step().await;
				match self.has_class(class).await == carried {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				}
				.xok()
			},
			Duration::from_secs(30),
			poll_ext::DEFAULT_INTERVAL,
		)
		.await
		.unwrap_or_else(|_| {
			panic!("waited for `{class}` to be carried: {carried}")
		});
	}
	/// Become another of the user's devices, holding nothing of theirs,
	/// the current page loaded afresh.
	async fn forget_device(&mut self);
	/// The store the fixture is served from.
	fn package_store(&self) -> &BlobStore;
	/// Let the runtime's work run, between two looks at a store.
	async fn step(&mut self);
}

/// A surface booted in this process, reading its device's store itself.
impl<S: PaintedSurface> DeviceHost for EntryHost<S> {
	/// The surface's device store is the package store it boots from.
	async fn put_device(&mut self, path: &str, body: Vec<u8>) {
		self.store
			.insert(&FwdPath::new(path).unwrap(), body)
			.await
			.unwrap();
	}
	async fn device(&mut self, path: &str) -> String {
		self.settle_tasks().await;
		let bytes = self.store.get(&FwdPath::new(path).unwrap()).await.unwrap();
		String::from_utf8(bytes.to_vec()).unwrap()
	}
	async fn has_class(&mut self, class: &str) -> bool {
		self.app
			.world_mut()
			.query_once::<&Classes>()
			.iter()
			.any(|classes| classes.contains_selector(class))
	}
	async fn forget_device(&mut self) {
		self.settle_tasks().await;
		self.store
			.remove_folder(&fwd_path!(".records"))
			.await
			.unwrap();
		self.reload().await;
	}
	fn package_store(&self) -> &BlobStore { &self.store }
	async fn step(&mut self) {
		self.settle_tasks().await;
		self.settle(1);
	}
}

impl DeviceHost for BrowserHost {
	/// A tab's device store is its `<LocalStorageStore store_name="records">`.
	async fn put_device(&mut self, path: &str, body: Vec<u8>) {
		self.evaluate(&format!(
			"localStorage.setItem({key:?}, btoa(String.fromCharCode(...{bytes:?})))",
			key = format!("store:records:{path}"),
			bytes = body,
		))
		.await
		.unwrap();
	}
	async fn device(&mut self, path: &str) -> String {
		self.evaluate(&format!(
			"atob(localStorage.getItem({:?}) ?? '')",
			format!("store:records:{path}")
		))
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
	}
	async fn has_class(&mut self, class: &str) -> bool {
		self.evaluate(&format!("document.querySelector('.{class}') !== null"))
			.await
			.unwrap()
			.as_bool()
			.unwrap()
	}
	/// A tab forgets the device's store once the page that wrote it is
	/// gone, so nothing it had in flight lands after.
	async fn forget_device(&mut self) {
		self.reload().await;
		self.evaluate(
			"Object.keys(localStorage)\
			 .filter(key => key.startsWith('store:records:'))\
			 .forEach(key => localStorage.removeItem(key))",
		)
		.await
		.unwrap();
		self.reload().await;
	}
	fn package_store(&self) -> &BlobStore { &self.store }
	/// A tab runs on its own.
	async fn step(&mut self) {}
}

/// Two tabs of one browser are one user's: what either counts, the other
/// shows, and counts on from.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-records` + chromedriver"]
async fn two_tabs_hold_one_count() {
	let mut host = browser().await;
	host.wait_for("beets counted 0").await;
	host.painted("/").await;
	// the other tab, a frame of this one, so one driver reaches both
	host.evaluate(
		r#"(() => {
			const frame = document.createElement("iframe");
			frame.src = "/";
			document.body.append(frame);
			return true;
		})()"#,
	)
	.await
	.unwrap();
	let shows = async |host: &BrowserHost, tab: &str, text: &str| {
		BrowserHost::poll_work(async || {
			let shown = host
				.evaluate(&format!(
					"!{tab}.defaultView?.{} && {tab}.body?.innerText.includes({text:?})",
					PreBoot::GLOBAL
				))
				.await?
				.as_bool()?;
			Ok(match shown {
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			})
		})
		.await
		.unwrap_or_else(|err| panic!("`{tab}` never showed `{text}`: {err}"))
	};
	let click = async |host: &BrowserHost, tab: &str| {
		host.evaluate(&format!(
			"[...{tab}.querySelectorAll('button')]\
			 .find((button) => button.textContent.includes('More beets')).click()"
		))
		.await
		.unwrap();
	};
	let [first, second] = [
		"document",
		"document.querySelector('iframe').contentDocument",
	];
	shows(&host, second, "beets counted 0").await;
	for (count, tab) in [(1, first), (2, second), (3, first)] {
		click(&host, tab).await;
		let counted = format!("beets counted {count}");
		shows(&host, first, &counted).await;
		shows(&host, second, &counted).await;
	}
	host.close().await;
}

/// What only a terminal shows: the world holding the records, and the
/// checkout, whose home and public repo the runtime above the package
/// designates, which only a terminal's host stands in for.
mod terminal_only {
	use super::*;

	/// The user's home and public repo on this device, each holding their
	/// profile, kept across the terminal's reboots.
	struct Ada {
		home: TableStore,
		public: TableStore,
	}

	impl Ada {
		async fn new() -> Self {
			let ada = Self {
				home: TableStore::new(InMemoryTableStore::new()),
				public: TableStore::new(InMemoryTableStore::new()),
			};
			Self::plant(
				&ada.public,
				"app.bsky.actor.profile",
				value!({
					"displayName": "Ada"
				}),
			)
			.await;
			ada.move_to("Melbourne").await;
			ada
		}

		async fn plant(store: &TableStore, collection: &str, value: Value) {
			let collection = Nsid::parse(collection).unwrap();
			Records::user(store.clone())
				.with_collection(collection.clone(), Owner::User)
				.put(&RecordId::named(collection, Rkey::SELF), value)
				.await
				.unwrap();
		}

		/// The move, made in her home.
		async fn move_to(&self, city: &str) {
			Self::plant(
				&self.home,
				"org.beet.profile",
				value!({ "city": city }),
			)
			.await;
		}

		/// A lexicon of one optional string field, standing in for its
		/// publisher's.
		fn lexicon(
			collection: &str,
			field: &str,
			description: &str,
		) -> LexiconDoc {
			let mut set = LexiconSet::default();
			set.insert_collection(
				&Nsid::parse(collection).unwrap(),
				"literal:self",
				&ValueSchema::Struct(StructSchema {
					description: Some(description.into()),
					fields: vec![
						NamedFieldSchema::new(
							field,
							ValueSchema::String(default()),
						)
						.optional(),
					],
					..default()
				}),
			)
			.unwrap();
			set.get(collection).unwrap().clone()
		}

		/// Stand in for what the runtime above the package designates, then
		/// open the checkout: her home on the global entity, her public repo
		/// on the entry's root, and both collections' lexicons.
		async fn checkout(&self, host: &mut TuiHost) {
			host.goto("/").await;
			let world = host.app.world_mut();
			world.insert_resource(
				PublishedLexicons::default()
					.with_lexicon(Self::lexicon(
						"app.bsky.actor.profile",
						"displayName",
						"A Bluesky profile.",
					))
					.with_lexicon(Self::lexicon(
						"org.beet.profile",
						"city",
						"Where you live, for deliveries.",
					)),
			);
			world
				.global_mut()
				.insert((self.home.clone(), HomeTableStore));
			// the topmost linked root, a page built apart carrying its own
			let linked = world
				.query_filtered::<Entity, With<LinkedPackage>>()
				.iter(world)
				.collect::<Vec<_>>();
			let root = linked
				.iter()
				.copied()
				.find(|entity| {
					let mut parent = world.get::<ChildOf>(*entity);
					while let Some(child_of) = parent {
						if linked.contains(&child_of.parent()) {
							return false;
						}
						parent = world.get::<ChildOf>(child_of.parent());
					}
					true
				})
				.unwrap();
			world
				.entity_mut(root)
				.insert((self.public.clone(), PublicTableStore));
			host.goto("/profile").await;
			host.wait_for("Hello Ada").await;
		}

		/// The checkout on the next visit, the terminal booted afresh.
		async fn revisit(&self, host: &mut TuiHost) {
			host.reload().await;
			self.checkout(host).await;
		}
	}

	/// The profile's stages: the public profile read with no permission,
	/// the home one prompted for in place, Not now prompting again next
	/// visit, Allow writing the authorization and reading through it, the
	/// move to Hobart seen with nothing copied into the shop's space, and a
	/// revoke ending the next read.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn the_checkout_reads_a_profile_by_permission() {
		let ada = Ada::new().await;
		let mut host = terminal().await;
		ada.checkout(&mut host).await;
		host.wait_for("Not now").await;
		host.wait_for("Shipping to your address").await;
		// one word of the description, since the prompt wraps as a paragraph
		host.wait_for("deliveries").await;
		host.shows("[unauthorized]").await.xpect_true();
		host.shows("Melbourne").await.xpect_false();

		host.click_text("Not now").await;
		host.wait_for_absence("Not now").await;
		host.shows("[unauthorized]").await.xpect_true();
		Authorizations::new(ada.home.clone())
			.list()
			.await
			.unwrap()
			.xpect_empty();
		ada.revisit(&mut host).await;
		host.wait_for("Not now").await;

		host.click_text("Allow").await;
		host.wait_for("Shipping to Melbourne").await;
		host.shows("Not now").await.xpect_false();
		host.shows("[unauthorized]").await.xpect_false();
		let authorizations =
			Authorizations::new(ada.home.clone()).list().await.unwrap();
		authorizations.len().xpect_eq(1);

		ada.move_to("Hobart").await;
		ada.revisit(&mut host).await;
		host.wait_for("Shipping to Hobart").await;
		// nothing of hers was copied into the shop's space on the device
		host.settle_tasks().await;
		let stored = host.store.get(&fwd_path!(STORED)).await;
		if let Ok(bytes) = stored {
			String::from_utf8_lossy(&bytes)
				.xnot()
				.xpect_contains("org.beet.profile");
		}

		Authorizations::new(ada.home.clone())
			.revoke(&authorizations[0].package, None)
			.await
			.unwrap()
			.xpect_true();
		ada.revisit(&mut host).await;
		host.wait_for("Not now").await;
		host.shows("Hobart").await.xpect_false();
		host.close().await;
	}

	/// Each count is named by its place in the page the route activated,
	/// and nothing is stored until its user writes.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn each_count_is_named_by_its_place() {
		let mut host = terminal().await;
		host.wait_for("carrots counted 0").await;
		let mut ids = host
			.app
			.world_mut()
			.query_once::<(&Record, &LayeredRecord)>()
			.iter()
			.map(|(record, _)| record.id.as_ref().unwrap().to_string())
			.collect::<Vec<_>>();
		ids.sort();
		ids.xpect_eq(vec![
			"counters.bsx#0/Instance.0>0/org.beet.core#value".to_string(),
			"counters.bsx#0/Instance.1>0/org.beet.core#value".to_string(),
		]);
		host.store
			.exists(&fwd_path!(STORED))
			.await
			.unwrap()
			.xpect_false();
		host.close().await;
	}

	/// The lexicon the `examples/shared_shape` todos package in `store`
	/// publishes once its document at `path` reads `edited`, written as the
	/// scene editor writes an edit.
	async fn published_edit(
		store: &BlobStore,
		world: &AsyncWorld,
		(path, edited): (&FwdPath, String),
	) -> Result<LexiconDoc> {
		let entry = fwd_path!("main.bsx");
		let cache = || BlobCache::new(BlobStore::temp());
		let linked =
			LinkedPackage::compile(world, store, &entry, cache()).await?;
		let parsers = world.with(|world| DocParsers::of(world)).await;
		let edited =
			parsers.body(&MediaBytes::new_string(MediaType::Bsx, edited))?;
		linked.write_patches(&parsers, path, &edited).await?;
		let linked =
			LinkedPackage::compile(world, store, &entry, cache()).await?;
		let pds = PackageLoader::local_pds(store);
		let releaser = PackageReleaser::new(default(), pds.clone());
		let released =
			releaser.release(linked.package().record()).await?.record;
		releaser.publish(&released, false).await?;
		pds.public()?
			.get::<LexiconDoc>(&Rkey::parse("org.beet.beetmania.todoList")?)
			.await?
			.ok_or_else(|| bevyhow!("the release published no lexicon"))?
			.value
			.xok()
	}

	/// The two packages of `examples/shared_shape`: the todos package's item
	/// gains a field as the scene editor writes one, a release publishes it,
	/// and the planner, taking the item by its id, draws its form with the
	/// labels and bounds the todos package wrote, with no network once it
	/// compiled.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn a_shape_is_shared_by_its_id() {
		const DIR: &str = "examples/shared_shape";
		let todos = ExampleStore::seeded(&format!("{DIR}/todos"), &[
			"main.bsx",
			"TodoItem.bsx",
		])
		.await
		.xmap(BlobStore::new);
		let planner = ExampleStore::seeded(&format!("{DIR}/planner"), &[
			"main.bsx",
			"planner.bsx",
			"Day.bsx",
			"days/default.json",
		])
		.await
		.xmap(BlobStore::new);
		let item = fwd_path!("TodoItem.bsx");
		let edited = format!(
			"{}<StringField name=\"note\" label=\"Notes\"/>\n",
			String::from_utf8_lossy(&todos.get(&item).await.unwrap())
		);
		let mut world = RouterPlugin.into_world();
		let compiled = {
			let planner = planner.clone();
			world
				.run_async_local_then(async move |world| -> Result {
					let lexicon =
						published_edit(&todos, &world, (&item, edited)).await?;
					let parsers =
						world.with(|world| DocParsers::of(world)).await;
					PackageCompiler::new(
						parsers,
						PackageLoader::local_pds(&planner),
					)
					.with_lexicons(
						PublishedLexicons::offline().with_lexicon(lexicon),
					)
					.compile(&planner, &fwd_path!("main.bsx"))
					.await?;
					OK
				})
				.await
		};
		compiled.unwrap();

		// compiled again as it boots, with no lexicon to read
		let mut host = TuiHost::boot(planner, "main.bsx", TERMINAL).await;
		host.wait_for("Water the beets").await;
		for label in ["First job", "What to do", "Effort", "Notes"] {
			host.wait_for(label).await;
		}
		// an effort of 2, a quarter of the way from 1 to 5
		host.wait_for("━━━━●───────────").await;
		host.close().await;
	}

	/// A drafted motto is marked unsaved beneath the draft alone, until
	/// its save.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn a_drafted_record_is_marked_unsaved() {
		let mut host = terminal().await;
		host.goto("/draft").await;
		draft(&mut host, "beets", "beets").await;
		host.shows("[unsaved]").await.xpect_false();
		host.click_text("Draft carrots").await;
		draft(&mut host, "beets", "carrots").await;
		host.wait_for("[unsaved]").await;
		host.count_text("[unsaved]").await.xpect_eq(1);
		host.click_text("Save draft").await;
		draft(&mut host, "carrots", "carrots").await;
		host.wait_for_absence("[unsaved]").await;
		host.close().await;
	}

	/// The seed is shown with nothing stored, and the first write stores
	/// the seed's todo beside the new one, with the mark that it was copied.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn the_first_write_copies_the_seed_once() {
		let mut host = terminal().await;
		todos(&mut host).await;
		host.store
			.exists(&fwd_path!(STORED))
			.await
			.unwrap()
			.xpect_false();
		host.click_text("Add water").await;
		host.wait_for("water done false").await;
		let stored = host
			.store
			.get(&fwd_path!(STORED))
			.await
			.unwrap()
			.xmap(|bytes| Value::parse_json(&String::from_utf8_lossy(&bytes)))
			.unwrap();
		stored["org.beet.beetmania.todo"]
			.as_map()
			.unwrap()
			.len()
			.xpect_eq(2);
		stored["org.beet.core.seeded"]
			.as_map()
			.unwrap()
			.contains_key("org.beet.beetmania.todo")
			.xpect_true();
		host.close().await;
	}
}
