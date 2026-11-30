//! Serving a path from a [`BlobStore`] with static-host conventions, the
//! primitive behind [`ServeBlobs`](crate::prelude::ServeBlobs).

use beet_core::prelude::*;
use beet_net::prelude::*;

/// Serves a single path from a [`BlobStore`] using static-host conventions:
/// - extensioned path + a store public URL → permanent redirect
/// - extensioned path, no public URL → stream the bytes (mime from extension)
/// - extensionless path → serve `<path>/index.html` as HTML where it exists,
///   else the extensionless file itself (a blob an emulated PDS keeps by cid)
pub(crate) async fn serve_blob(
	store: &BlobStore,
	path: &FwdPath,
) -> Result<Response> {
	if path.extension().is_some() {
		if let Some(url) = store.public_url(path).await? {
			Response::permanent_redirect(url).xok()
		} else {
			store
				.get_media(path)
				.await
				.map(|media| Response::ok().with_media(media))
		}
	} else {
		// a directory's `index.html`, the static-host fallback, else the
		// extensionless file itself, ie a blob an emulated PDS keeps by cid
		let index = path.join(&fwd_path!("index.html"));
		match store.exists(&index).await? {
			true => store.get_media(&index).await,
			false => store.get_media(path).await.map_err(|_| {
				HttpError::new(
					StatusCode::NOT_FOUND,
					format!("no file at `{path}`"),
				)
				.into()
			}),
		}
		.map(|media| Response::ok().with_media(media))
	}
}

// the tests serve from a temp fs-backed store (std-only).
#[cfg(all(test, feature = "std"))]
mod test {
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// An extensionless file is served as itself where no `index.html` sits
	/// beneath it, as a blob of an emulated PDS is, and a directory with
	/// neither answers 404.
	#[beet_core::test]
	async fn serves_an_extensionless_file() {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("blobs/bafkreiexample"), "bytes")
			.await
			.unwrap();
		super::serve_blob(&store, &fwd_path!("blobs/bafkreiexample"))
			.await
			.unwrap()
			.unwrap_str()
			.await
			.xpect_eq("bytes");
		super::serve_blob(&store, &fwd_path!("missing"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no file at `missing`");
	}

	#[beet_core::test]
	async fn serve_blob_streams_file() {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("style.css"), "body { color: red; }")
			.await
			.unwrap();
		super::serve_blob(&store, &fwd_path!("style.css"))
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_eq("body { color: red; }");
	}

	#[beet_core::test]
	async fn serve_blob_appends_index_html() {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("docs/index.html"), "<h1>Hello</h1>")
			.await
			.unwrap();
		super::serve_blob(&store, &fwd_path!("docs"))
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_eq("<h1>Hello</h1>");
	}
}
