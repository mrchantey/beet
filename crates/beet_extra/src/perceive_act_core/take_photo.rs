//! `TakePhoto`: the `take-photo` capability, `In = ()`, `Out = MediaBytes`, a jpeg
//! still from a `beet_av` camera, shared by every head. The camera is named, else the
//! floor-photo fixtures play as a scripted one, and is held open between photos.
use beet_av::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Take a photo of what is in front of you, returning it as a jpeg.
///
/// The camera is opened by name through the installed `beet_av` backend, `default`
/// for the device's own, ie a browser head's webcam. With none named, the floor-photo
/// fixtures under [`TakePhoto::FIXTURES`] in the nearest blob store play as a scripted
/// camera, one photo each time, so successive photos see successive scenes. The
/// camera is held open on the action's entity ([`HeldCamera`]) between photos.
#[action(route = "take-photo")]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn TakePhoto(
	/// The camera's name, ie `default` or a v4l2 device's card label; `None` plays
	/// the floor-photo fixtures.
	#[field]
	camera: Option<SmolStr>,
	cx: ActionContext<()>,
) -> Result<MediaBytes> {
	// the camera's futures are local, so they run in a local task
	cx.caller
		.run_async_local_then(async move |caller: AsyncEntity| {
			let held = match caller.get_cloned::<HeldCamera>().await {
				Ok(held) => held,
				Err(_) => {
					let held = TakePhoto::open(&caller, camera).await?.hold();
					caller.insert(held.clone()).await?;
					held
				}
			};
			held.still(
				StillOptions::default().with_max_edge(TakePhoto::MAX_EDGE),
			)
			.await
		})
		.await
}

impl TakePhoto {
	/// The store-relative folder of the floor-photo fixtures a camera named by no
	/// one plays.
	pub const FIXTURES: &str = "assets/floor-photos";
	/// The longest edge of a photo, what vision models resolve well while keeping
	/// each cycle's upload small.
	pub const MAX_EDGE: u32 = 1024;

	/// Open the camera named `camera`, else the fixtures as a scripted one.
	async fn open(
		caller: &AsyncEntity,
		camera: Option<SmolStr>,
	) -> Result<VideoInput> {
		let Some(camera) = camera else {
			let store = caller
				.get_in_ancestors_cloned::<BlobStore>()
				.await?
				.with_subfolder(FwdPath::new(Self::FIXTURES)?);
			return Self::fixtures(&store).await;
		};
		let input = VideoInput::open(&camera).await?;
		Self::preview(&input);
		input.xok()
	}

	/// The photos in `store` as a scripted camera, sorted for a stable order.
	async fn fixtures(store: &BlobStore) -> Result<VideoInput> {
		let mut paths = store.list().await?;
		if paths.is_empty() {
			bevybail!("no floor photos to take under `{}`", Self::FIXTURES);
		}
		paths.sort();
		let mut frames = Vec::with_capacity(paths.len());
		for path in &paths {
			frames.push(VideoFrame::from_jpeg(
				store.get(path).await?.to_vec(),
				Instant::now(),
			)?);
		}
		VideoInput::scripted("floor-photos", frames)
	}

	/// Show a browser camera in the page's `<video id="webcam">`, where it has one:
	/// the live feed the agent sees, on the head's debug page.
	#[allow(unused_variables)]
	fn preview(input: &VideoInput) {
		#[cfg(target_arch = "wasm32")]
		if let Some(stream) = input.media_stream()
			&& let Some(video) = document_ext::query_selector::<
				web_sys::HtmlVideoElement,
			>("#webcam")
		{
			video.set_muted(true);
			video.set_src_object(Some(&stream));
			let _ = video.play();
		}
	}
}


#[cfg(test)]
impl TakePhoto {
	/// A store holding `count` tiny jpegs under the fixtures, the `n`th `n + 1` wide.
	pub(crate) async fn fixture_store(count: u8) -> BlobStore {
		let store = BlobStore::temp();
		for index in 0..count {
			store
				.insert(
					&FwdPath::new(format!(
						"{}/{index}.jpg",
						TakePhoto::FIXTURES
					))
					.unwrap(),
					vec![
						0xFF,
						0xD8,
						0xFF,
						0xC0,
						0x00,
						0x11,
						0x08,
						0x00,
						0x01,
						0x00,
						index + 1,
					],
				)
				.await
				.unwrap();
		}
		store
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_action::prelude::*;

	#[beet_core::test]
	async fn plays_the_fixtures_in_turn() {
		let mut world = AsyncPlugin::world();
		let root = world.spawn(TakePhoto::fixture_store(2).await).id();
		let camera = world.spawn((TakePhoto::default(), ChildOf(root))).id();
		let width = async |world: &mut World| {
			let still = world
				.entity_mut(camera)
				.call::<(), MediaBytes>(())
				.await
				.unwrap();
			VideoFrame::from_jpeg(still.bytes().to_vec(), Instant::now())
				.unwrap()
				.format
				.width
		};
		width(&mut world).await.xpect_eq(1);
		width(&mut world).await.xpect_eq(2);
		// looping, held open between photos
		width(&mut world).await.xpect_eq(1);
		world.entity(camera).contains::<HeldCamera>().xpect_true();
	}

	#[beet_core::test]
	async fn refuses_an_empty_fixture_folder() {
		let mut world = AsyncPlugin::world();
		let root = world.spawn(TakePhoto::fixture_store(0).await).id();
		world
			.spawn((TakePhoto::default(), ChildOf(root)))
			.call::<(), MediaBytes>(())
			.await
			.xpect_err();
	}
}
