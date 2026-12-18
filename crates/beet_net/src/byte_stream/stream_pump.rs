//! [`StreamPump`], both directions of a stream pair in one task.

use super::ByteStream;
use beet_core::prelude::*;
use core::future::Future;
use core::pin::Pin;
use core::pin::pin;
use core::task::Context;
use core::task::Poll;

/// Moves bytes both ways between a client and a target stream until both
/// directions have closed, passing each half-close on as it arrives.
///
/// One task waits on the readiness of all four ends, so neither stream is
/// split and a write that would block never stalls the other direction. A
/// client's FIN reaches the target once its bytes have, and the pump ends when
/// both sides have finished sending, or either fails.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let pump = StreamPump::new(1024);
/// pump.client_to_target().xpect_eq(0);
/// ```
#[derive(Debug, Clone)]
pub struct StreamPump {
	/// client bytes on their way to the target
	upstream: Lane,
	/// target bytes on their way to the client
	downstream: Lane,
	/// which end is polled first, rotated each step so no end starves
	turn: usize,
}

impl StreamPump {
	/// A pump buffering up to `buffer_len` bytes in each direction.
	pub fn new(buffer_len: usize) -> Self {
		Self {
			upstream: Lane::new(buffer_len),
			downstream: Lane::new(buffer_len),
			turn: 0,
		}
	}

	/// The bytes written to the target so far.
	pub fn client_to_target(&self) -> u64 { self.upstream.moved }

	/// The bytes written to the client so far.
	pub fn target_to_client(&self) -> u64 { self.downstream.moved }

	/// Pump until both directions have closed, or either stream fails.
	pub async fn run(
		&mut self,
		client: &mut impl ByteStream,
		target: &mut impl ByteStream,
	) -> Result {
		loop {
			// a drained half-close passes on before anything else waits
			if self.upstream.wants_shutdown() {
				self.upstream.shutdown(target).await?;
				continue;
			}
			if self.downstream.wants_shutdown() {
				self.downstream.shutdown(client).await?;
				continue;
			}
			if self.upstream.finished() && self.downstream.finished() {
				return Ok(());
			}
			match self.ready(&*client, &*target).await {
				End::ClientReadable => self.upstream.read(client).await?,
				End::TargetWritable => self.upstream.write(target).await?,
				End::TargetReadable => self.downstream.read(target).await?,
				End::ClientWritable => self.downstream.write(client).await?,
			}
		}
	}

	/// The first end ready for what its lane wants, polled from a rotating
	/// start.
	async fn ready(
		&mut self,
		client: &impl ByteStream,
		target: &impl ByteStream,
	) -> End {
		let mut client_readable =
			pin!(self.upstream.wants_read().then(|| client.wait_readable()));
		let mut target_writable =
			pin!(self.upstream.wants_write().then(|| target.wait_writable()));
		let mut target_readable =
			pin!(self.downstream.wants_read().then(|| target.wait_readable()));
		let mut client_writable = pin!(
			self.downstream
				.wants_write()
				.then(|| client.wait_writable())
		);
		let turn = self.turn;
		self.turn = (turn + 1) % End::ALL.len();
		core::future::poll_fn(|cx| {
			for idx in 0..End::ALL.len() {
				let end = End::ALL[(turn + idx) % End::ALL.len()];
				let ready = match end {
					End::ClientReadable => {
						poll_some(client_readable.as_mut(), cx)
					}
					End::TargetWritable => {
						poll_some(target_writable.as_mut(), cx)
					}
					End::TargetReadable => {
						poll_some(target_readable.as_mut(), cx)
					}
					End::ClientWritable => {
						poll_some(client_writable.as_mut(), cx)
					}
				};
				if ready {
					return Poll::Ready(end);
				}
			}
			Poll::Pending
		})
		.await
	}
}

/// Whether `fut` is present and ready.
fn poll_some<F: Future>(fut: Pin<&mut Option<F>>, cx: &mut Context) -> bool {
	fut.as_pin_mut()
		.map(|fut| fut.poll(cx).is_ready())
		.unwrap_or(false)
}

/// One end of the pair, ready for its lane's next step.
#[derive(Debug, Clone, Copy)]
enum End {
	ClientReadable,
	TargetWritable,
	TargetReadable,
	ClientWritable,
}

impl End {
	const ALL: [End; 4] = [
		End::ClientReadable,
		End::TargetWritable,
		End::TargetReadable,
		End::ClientWritable,
	];
}

/// One direction of a pump: a buffer read from its source and written to its
/// sink.
#[derive(Debug, Clone)]
struct Lane {
	buffer: Vec<u8>,
	/// the first byte not yet written
	start: usize,
	/// one past the last byte read
	end: usize,
	/// the source has half-closed
	source_closed: bool,
	/// the half-close has been passed on to the sink
	sink_closed: bool,
	/// bytes written to the sink
	moved: u64,
}

impl Lane {
	fn new(buffer_len: usize) -> Self {
		Self {
			buffer: vec![0; buffer_len.max(1)],
			start: 0,
			end: 0,
			source_closed: false,
			sink_closed: false,
			moved: 0,
		}
	}

	fn wants_read(&self) -> bool {
		!self.source_closed && (self.start > 0 || self.end < self.buffer.len())
	}

	fn wants_write(&self) -> bool { self.start < self.end }

	fn wants_shutdown(&self) -> bool {
		self.source_closed && !self.wants_write() && !self.sink_closed
	}

	fn finished(&self) -> bool { self.sink_closed }

	async fn read(&mut self, source: &mut impl ByteStream) -> Result {
		// keep the unwritten bytes at the front, so the read gets the room
		if self.start > 0 {
			self.buffer.copy_within(self.start..self.end, 0);
			self.end -= self.start;
			self.start = 0;
		}
		match source.read(&mut self.buffer[self.end..]).await? {
			0 => self.source_closed = true,
			read => self.end += read,
		}
		Ok(())
	}

	async fn write(&mut self, sink: &mut impl ByteStream) -> Result {
		let written = sink.write(&self.buffer[self.start..self.end]).await?;
		if written == 0 {
			bevybail!("tcp write took no bytes");
		}
		self.start += written;
		self.moved += written as u64;
		if self.start == self.end {
			self.start = 0;
			self.end = 0;
		}
		Ok(())
	}

	async fn shutdown(&mut self, sink: &mut impl ByteStream) -> Result {
		sink.flush().await?;
		sink.shutdown_write().await?;
		self.sink_closed = true;
		Ok(())
	}
}

#[cfg(all(test, feature = "byte_stream", not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use futures_lite::future;

	/// Both ends of one loopback connection.
	async fn pair() -> (AsyncIoStream, AsyncIoStream) {
		let listener = AsyncIoListener::bind_loopback().unwrap();
		let addr = listener.local_addr().unwrap();
		future::zip(
			async { AsyncIoStream::connect(addr).await.unwrap() },
			async { listener.accept().await.unwrap() },
		)
		.await
	}

	/// Send `bytes` and half-close, while reading everything the peer sends.
	async fn exchange(stream: &mut AsyncIoStream, bytes: &[u8]) -> Vec<u8> {
		stream.write_all(bytes).await.unwrap();
		stream.shutdown_write().await.unwrap();
		stream.read_to_end().await.unwrap()
	}

	/// Many times its buffer flows both ways at once without stalling, and
	/// each half-close ends its direction. Each end writes all before it
	/// reads, so the payloads stay inside the kernel's loopback buffers.
	#[beet_core::test]
	async fn pumps_past_its_buffers_both_ways() {
		let (mut client, mut client_end) = pair().await;
		let (mut target_end, mut target) = pair().await;
		let upstream = vec![1u8; 64 * 1024];
		let downstream = vec![2u8; 48 * 1024];
		let mut pump = StreamPump::new(1024);
		let (result, (from_target, from_client)) = future::zip(
			pump.run(&mut client_end, &mut target_end),
			future::zip(
				exchange(&mut client, &upstream),
				exchange(&mut target, &downstream),
			),
		)
		.await;
		result.unwrap();
		from_target.xpect_eq(downstream.clone());
		from_client.xpect_eq(upstream.clone());
		pump.client_to_target().xpect_eq(upstream.len() as u64);
		pump.target_to_client().xpect_eq(downstream.len() as u64);
	}
}
