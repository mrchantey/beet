//! A [`PtySessionConnection`] over a unix socket.
use super::session_connection::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::io;

impl PtySessionConnection {
	/// Passes lines between this and `stream`, until this end's writer is gone
	/// and all it sent is written.
	pub(super) async fn carry(self, stream: AsyncIoStream) {
		let Self { read, write } = self;
		let (input, output) = futures_lite::io::split(stream);
		let reading = async move {
			json_lines_ext::read(input, write.0).await;
			// what reads this is told so, and may yet write
			core::future::pending::<()>().await
		};
		let writing = async move {
			// the other end's hang up is read, or is nobody's to know
			json_lines_ext::write(output, read.0).await.ok();
		};
		AsyncSpawner::idle(futures_lite::future::or(writing, reading)).await
	}
}

impl PtySessionDial {
	/// Dials the holder listening at `socket`.
	pub fn unix(socket: AbsPath) -> Self {
		Self::new(move |world| {
			let socket = StreamAddr::unix(socket.as_str());
			async move {
				let stream = match AsyncIoStream::connect(socket).await {
					Ok(stream) => stream,
					Err(err) if Self::is_absence(&err) => return None.xok(),
					Err(err) => return Err(err),
				};
				let (connection, carrier) = PtySessionConnection::pair();
				world
					.run_async(async move |_| carrier.carry(stream).await)
					.await;
				Some(connection).xok()
			}
		})
	}

	/// Whether `err` says that nothing listens there, no file or one a process
	/// since gone left.
	fn is_absence(err: &BevyError) -> bool {
		err.downcast_ref::<io::Error>().is_some_and(|err| {
			matches!(
				err.kind(),
				io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
			)
		})
	}
}
