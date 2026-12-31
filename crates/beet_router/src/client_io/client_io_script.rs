//! [`ClientIoScript`]: a page joining its server's channel.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::VouchedScript;

/// Joins the page to the [`ClientIo`] channel of the server that served it
/// ([`ClientIoRoute`]), an inline `<script>` for a page with no runtime: every
/// message is redispatched on `window` as a DOM event named by its `$type`,
/// so any page script can listen, and a [`StoreChange`] reloads the page,
/// unless a runtime in it watches the store itself ([`ClientIoWatch`]). It
/// reconnects with backoff, reloading once the server is back.
///
/// Renders nothing where nothing would arrive ([`StoreChangesServed`]): a
/// world declaring no [`ClientIoRoute`], or watching no directory, a static
/// export among them, so a layout includes it unconditionally:
///
/// ```bsx
/// <head><ClientIoScript/></head>
/// ```
#[template(system)]
pub fn ClientIoScript(store_changes: StoreChangesServed) -> Snippet {
	match store_changes.served() {
		false => Snippet::from_bundle(()),
		true => {
			let body = format!(
				"const CLIENT_IO_PATH={:?};\nconst STORE_CHANGE={:?};\nconst RUNTIME_ATTRIBUTE={:?};\n{}",
				ClientIo::PATH,
				StoreChange::DEF.as_str(),
				ClientIoWatch::RUNTIME_ATTRIBUTE,
				include_str!("./client_io.js")
			);
			rsx! { <script {VouchedScript::new(&body)}>{body}</script> }
				.any_snippet()
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// The script as html, rendered through the substrate.
	fn render_html(world: &mut World) -> String {
		let root = world
			.spawn_template(rsx! { <ClientIoScript/> })
			.unwrap()
			.id();
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				&mut *world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	/// A directory watched, as a launch with `--watch` does.
	fn watch(world: &mut World) -> TempDir {
		let dir = TempDir::new_ws().unwrap();
		world.spawn(WatchDir {
			dir: dir.path().clone(),
			base: BlobStore::temp(),
		});
		dir
	}

	#[beet_core::test]
	fn joins_a_declared_channel() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.spawn(ClientIoRoute);
		let _dir = watch(&mut world);
		render_html(&mut world)
			.xpect_contains("<script>")
			.xpect_contains("const CLIENT_IO_PATH=\"__client_io\";")
			.xpect_contains("org.beet.net#storeChange")
			.xpect_contains("location.reload()");
	}

	#[beet_core::test]
	fn renders_nothing_without_a_channel_or_a_watch() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let _dir = watch(&mut world);
		render_html(&mut world).xnot().xpect_contains("<script>");
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.spawn(ClientIoRoute);
		render_html(&mut world).xnot().xpect_contains("<script>");
	}
}
