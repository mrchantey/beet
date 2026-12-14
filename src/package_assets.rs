//! [`PackageAssets`]: bevy's default asset source, read from the package
//! store.
use crate::prelude::*;
use bevy::asset::io::AssetReader;
use bevy::asset::io::AssetReaderError;
use bevy::asset::io::AssetSourceBuilder;
use bevy::asset::io::AssetSourceId;
use bevy::asset::io::PathStream;
use bevy::asset::io::Reader;
use bevy::asset::io::VecReader;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::RwLock;

/// The default asset source of a native render binary: the `assets/`
/// folder of the runtime's package store ([`PackageStore`]), so a scene's
/// `misc/fox.glb` is a file of the package it runs, a source directory or a
/// release alike, never a path in whichever checkout the process started
/// from. The browser reads the same path under its origin's `/assets`, the
/// mount a site serves that folder at, so one path names one file on
/// every target.
///
/// Added before the [`AssetPlugin`](bevy::asset::AssetPlugin) builds, it
/// reads through a slot the package store fills as it lands, so a read before
/// one has is not found.
#[derive(Debug, Clone, Default)]
pub struct PackageAssets(Arc<RwLock<Option<BlobStore>>>);

impl PackageAssets {
	/// The folder of the package store assets are read from.
	pub const FOLDER: FwdPath = fwd_path!("assets");
}

impl Plugin for PackageAssets {
	fn build(&self, app: &mut App) {
		let reader = self.clone();
		app.register_asset_source(
			AssetSourceId::Default,
			AssetSourceBuilder::new(move || Box::new(reader.clone())),
		);
		let slot = self.clone();
		app.add_observer(
			move |ev: On<Insert<PackageStore>>, stores: Query<&BlobStore>| {
				if let Ok(store) = stores.get(ev.entity) {
					*slot.0.write().unwrap_or_else(|err| err.into_inner()) =
						Some(store.with_subfolder(Self::FOLDER));
				}
			},
		);
	}
}

impl PackageAssets {
	/// The package store and the key `path` names in it, not found where no
	/// store has landed or the path is no store key.
	fn locate(
		&self,
		path: &Path,
	) -> Result<(BlobStore, FwdPath), AssetReaderError> {
		let not_found = || AssetReaderError::NotFound(path.to_path_buf());
		let store = self
			.0
			.read()
			.unwrap_or_else(|err| err.into_inner())
			.clone()
			.ok_or_else(not_found)?;
		let key =
			FwdPath::new(path.to_string_lossy()).map_err(|_| not_found())?;
		(store, key).xok()
	}
}

impl AssetReader for PackageAssets {
	async fn read<'a>(
		&'a self,
		path: &'a Path,
	) -> Result<impl Reader + 'a, AssetReaderError> {
		let (store, key) = self.locate(path)?;
		match store.get(&key).await {
			Ok(bytes) => VecReader::new(bytes.to_vec()).xok(),
			Err(_) => Err(AssetReaderError::NotFound(path.to_path_buf())),
		}
	}

	/// A package carries no `.meta` sidecars, so none is ever found.
	async fn read_meta<'a>(
		&'a self,
		path: &'a Path,
	) -> Result<impl Reader + 'a, AssetReaderError> {
		Err::<VecReader, _>(AssetReaderError::NotFound(path.to_path_buf()))
	}

	async fn read_directory<'a>(
		&'a self,
		path: &'a Path,
	) -> Result<Box<PathStream>, AssetReaderError> {
		let (store, key) = self.locate(path)?;
		let listed = store
			.list_folder(&key)
			.await
			.map_err(|_| AssetReaderError::NotFound(path.to_path_buf()))?;
		let paths = listed
			.files
			.iter()
			.chain(listed.folders.iter())
			.map(|name| path.join(name.as_str()))
			.collect::<Vec<PathBuf>>();
		Ok(Box::new(bevy::tasks::futures_lite::stream::iter(paths)))
	}

	async fn is_directory<'a>(
		&'a self,
		path: &'a Path,
	) -> Result<bool, AssetReaderError> {
		let (store, key) = self.locate(path)?;
		store
			.list_folder(&key)
			.await
			.map(|listed| {
				!listed.files.is_empty() || !listed.folders.is_empty()
			})
			.map_err(|_| AssetReaderError::NotFound(path.to_path_buf()))
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use bevy::asset::AssetApp;
	use bevy::asset::AssetPlugin;
	use bevy::asset::LoadState;

	#[derive(Asset, TypePath, Debug)]
	struct Text(String);

	#[derive(Default, TypePath)]
	struct TextLoader;

	impl bevy::asset::AssetLoader for TextLoader {
		type Asset = Text;
		type Settings = ();
		type Error = std::io::Error;
		async fn load(
			&self,
			reader: &mut dyn Reader,
			_settings: &(),
			_cx: &mut bevy::asset::LoadContext<'_>,
		) -> std::result::Result<Text, std::io::Error> {
			let mut bytes = Vec::new();
			reader.read_to_end(&mut bytes).await?;
			Ok(Text(String::from_utf8_lossy(&bytes).into_owned()))
		}
		fn extensions(&self) -> &[&str] { &["txt"] }
	}

	/// A path names a file of the package store's `assets/`, whatever the
	/// process's working directory.
	#[test]
	fn reads_the_package_stores_assets() {
		let store = BlobStore::temp();
		async_ext::block_on(
			store.insert(&fwd_path!("assets/hello.txt"), "hi from the package"),
		)
		.unwrap();
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			PackageAssets::default(),
			AssetPlugin::default(),
		))
		.init_asset::<Text>()
		.register_asset_loader(TextLoader);
		app.world_mut().spawn((store, PackageStore));
		let handle = app
			.world()
			.resource::<AssetServer>()
			.load::<Text>("hello.txt");
		for _ in 0..10_000 {
			app.update();
			match app.world().resource::<AssetServer>().load_state(&handle) {
				LoadState::Loaded => break,
				LoadState::Failed(err) => panic!("{err}"),
				_ => std::thread::yield_now(),
			}
		}
		assert_eq!(
			app.world()
				.resource::<Assets<Text>>()
				.get(&handle)
				.map(|text| text.0.as_str()),
			Some("hi from the package")
		);
	}
}
