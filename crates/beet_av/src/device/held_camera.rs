//! [`HeldCamera`], a camera held open across asks.
use crate::prelude::*;
use beet_core::exports::async_channel;

/// A [`VideoInput`] held open by a local task, so anything can ask it for
/// stills, a `Send` component included, while the camera stays warm between
/// asks: no reopening, no first dark frame. Cloning shares the camera,
/// which closes once every clone drops, so an entity holding one as a
/// component keeps its camera open for as long as it does.
#[derive(Clone, Component)]
pub struct HeldCamera {
	name: SmolStr,
	asks: async_channel::Sender<StillAsk>,
}

/// One ask of a [`HeldCamera`]: the options and where the still goes.
struct StillAsk {
	options: StillOptions,
	reply: async_channel::Sender<Result<MediaBytes>>,
}

impl VideoInput {
	/// Hold this camera open on a local task, answering stills to every
	/// clone of the [`HeldCamera`] returned.
	pub fn hold(self) -> HeldCamera {
		let name = SmolStr::new(self.name());
		let (asks, receiver) = async_channel::unbounded::<StillAsk>();
		async_ext::spawn_local(Self::serve(self, receiver)).detach();
		HeldCamera { name, asks }
	}

	/// Answer each ask in turn until every [`HeldCamera`] has dropped.
	async fn serve(mut self, asks: async_channel::Receiver<StillAsk>) {
		while let Ok(ask) = asks.recv().await {
			let still = self.still(ask.options).await;
			// the asker may have stopped waiting
			let _ = ask.reply.send(still).await;
		}
	}
}

impl HeldCamera {
	/// The camera's name.
	pub fn name(&self) -> &str { &self.name }

	/// A jpeg still of the newest frame ([`VideoInput::still`]).
	///
	/// ## Errors
	///
	/// Errors when the camera fails, or its task has ended.
	pub async fn still(&self, options: StillOptions) -> Result<MediaBytes> {
		let (reply, answer) = async_channel::bounded(1);
		self.asks
			.send(StillAsk { options, reply })
			.await
			.map_err(|_| {
				bevyhow!("camera `{}` is no longer held", self.name)
			})?;
		answer.recv().await.map_err(|_| {
			bevyhow!("camera `{}` closed before answering", self.name)
		})?
	}
}

impl core::fmt::Debug for HeldCamera {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("HeldCamera").field(&self.name).finish()
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	async fn answers_stills_from_its_task() {
		let jpeg = |width: u8| {
			vec![
				0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x01, 0x00,
				width,
			]
		};
		let camera = VideoInput::scripted("held", vec![
			VideoFrame::from_jpeg(jpeg(1), Instant::now()).unwrap(),
			VideoFrame::from_jpeg(jpeg(2), Instant::now()).unwrap(),
		])
		.unwrap()
		.hold();
		let shared = camera.clone();
		camera
			.still(default())
			.await
			.unwrap()
			.bytes()
			.to_vec()
			.xpect_eq(jpeg(1));
		shared
			.still(default())
			.await
			.unwrap()
			.bytes()
			.to_vec()
			.xpect_eq(jpeg(2));
	}
}
