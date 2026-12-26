//! A [`HolderConnection`] over a unix socket.
use super::holder_connection::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use futures_lite::AsyncBufReadExt;
use futures_lite::AsyncWriteExt;
use futures_lite::io::BufReader;

impl HolderConnection {
	/// The connection `stream` carries, by a task of `world`'s.
	pub(super) async fn over(
		world: &AsyncWorld,
		stream: AsyncIoStream,
	) -> Self {
		let (connection, carrier) = Self::pair();
		world
			.run_async(async move |_| carrier.carry(stream).await)
			.await;
		connection
	}

	/// Passes lines between this and `stream`, until this end's writer is gone
	/// and all it sent is written.
	async fn carry(self, stream: AsyncIoStream) {
		let Self {
			mut read,
			mut write,
		} = self;
		let (input, mut output) = futures_lite::io::split(stream);
		let reading = async move {
			let mut input = BufReader::new(input);
			loop {
				let mut line = String::new();
				match input.read_line(&mut line).await {
					// cut off, or cut short, by the other end's end
					Ok(_) if !line.ends_with('\n') => break,
					Ok(_) if write.send_line(line).await.is_ok() => {}
					_ => break,
				}
			}
			// what reads this is told so, and may yet write
			drop(write);
			core::future::pending::<()>().await
		};
		let writing = async move {
			while let Some(mut line) = read.next_line().await {
				line.push('\n');
				if output.write_all(line.as_bytes()).await.is_err() {
					break;
				}
			}
			output.close().await.ok();
		};
		AsyncSpawner::idle(futures_lite::future::or(writing, reading)).await
	}
}

impl HolderDial {
	/// Dials the holder listening at `socket`.
	pub fn unix(socket: AbsPath) -> Self {
		Self::new(move |world| {
			let socket = StreamAddr::unix(socket.as_str());
			async move {
				let stream = AsyncIoStream::connect(socket).await?;
				HolderConnection::over(&world, stream).await.xok()
			}
		})
	}
}
