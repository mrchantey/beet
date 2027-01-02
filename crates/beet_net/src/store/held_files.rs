//! [`HeldFiles`]: a package running on the files it started with.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::RwLock;

/// On the root of a package run from its source directory without `--watch`:
/// its files wait, so an app in use never changes part way through somebody's
/// edit of it. Each is read as it was when the package was last taken up
/// ([`PackageFiles::read_as_held`]), from its compiled form, and one changed
/// by anything but this process ([`BlobEvent::outside`]) is not compiled.
///
/// What the running package saves itself is no such change: it is compiled as
/// ever, and the package taken up again with it. Nor is anything kept outside
/// the package's own files, ie a row or a thread another process saves.
///
/// Every copy shares what is held, so a page built before the package was
/// taken up again reads the newer files too.
#[derive(Debug, Default, Clone, Component)]
pub struct HeldFiles(Arc<RwLock<Option<TakenFiles>>>);

/// The files of a package as last taken up.
#[derive(Debug)]
struct TakenFiles {
	/// The compiled form they are read from.
	store: BlobStore,
	paths: HashSet<FwdPath>,
}

impl HeldFiles {
	/// Hold the files at `paths` as `store`, the package's compiled form, has
	/// them now.
	pub fn take_up(
		&self,
		store: BlobStore,
		paths: impl IntoIterator<Item = FwdPath>,
	) {
		*self.0.write().unwrap() = Some(TakenFiles {
			store,
			paths: paths.into_iter().collect(),
		});
	}

	/// The file at `path` of the package as held, `None` where none is: one
	/// the package left out as it was taken up, or none taken up yet. A path
	/// whose extension or `index.html` is left for the store to complete is
	/// held where what it completes to is.
	pub fn blob(&self, path: &FwdPath) -> Option<Blob> {
		let held = self.0.read().unwrap();
		let held = held.as_ref()?;
		(held.paths.contains(path)
			|| held.paths.contains(&path.join(&fwd_path!("index.html")))
			|| (path.extension().is_none()
				&& held.paths.iter().any(|held| {
					held.as_str().strip_prefix(path.as_str()).is_some_and(
						|rest| rest.starts_with('.') && !rest.contains('/'),
					)
				})))
		.then(|| held.store.blob(path.clone()))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A file held is read as it was taken up until it is taken up again,
	/// in every copy of the package's files, and one never held as it is.
	#[beet_core::test]
	async fn reads_as_taken_up() {
		let (directory, compiled) = (BlobStore::temp(), BlobStore::temp());
		let (held_path, other) =
			(fwd_path!("pages/logo.svg"), fwd_path!("pages/new.svg"));
		for store in [&directory, &compiled] {
			store.insert(&held_path, "first").await.unwrap();
		}
		let held = HeldFiles::default();
		let files =
			PackageFiles::new(directory.clone()).with_held(held.clone());
		let read = async |path: &str| {
			files
				.read_as_held(&DocPath::parse(path).unwrap())
				.unwrap()
				.get_completed()
				.await
				.unwrap()
				.1
		};
		held.take_up(compiled.clone(), [held_path.clone()]);
		directory.insert(&held_path, "edited").await.unwrap();
		directory.insert(&other, "new").await.unwrap();
		read("pages/logo.svg").await.xpect_eq("first");
		read("pages/logo").await.xpect_eq("first");
		read("pages/new.svg").await.xpect_eq("new");
		// what writes a file writes the package's own
		files
			.resolve(&DocPath::parse("pages/logo.svg").unwrap())
			.unwrap()
			.get()
			.await
			.unwrap()
			.xpect_eq("edited");

		compiled.insert(&held_path, "edited").await.unwrap();
		held.take_up(compiled, [held_path]);
		read("pages/logo.svg").await.xpect_eq("edited");
	}
}
