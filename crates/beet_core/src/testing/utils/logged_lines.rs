//! What a test logs, read back by it.
use crate::prelude::*;
use bevy::log::tracing;
use bevy::log::tracing_subscriber;
use bevy::log::tracing_subscriber::fmt::MakeWriter;
use std::io;
use std::sync::Arc;
use std::sync::Mutex;

/// The lines the calling test logs for as long as this is held, of any level
/// and whatever `RUST_LOG` says.
///
/// What is logged on another thread, or by a test sharing this one, is not
/// among them.
///
/// ```
/// # use beet_core::prelude::*;
/// let logged = LoggedLines::record();
/// warn!("the disk is full");
/// info!("carrying on");
/// logged.containing("disk").len().xpect_eq(1);
/// ```
pub struct LoggedLines {
	writer: CaptureWriter,
	_guard: tracing::dispatcher::DefaultGuard,
}

impl LoggedLines {
	/// Record what the calling test logs from here on.
	pub fn record() -> Self {
		let writer = CaptureWriter::default();
		let dispatch = tracing::Dispatch::new(
			tracing_subscriber::fmt()
				.with_max_level(tracing::Level::TRACE)
				.with_ansi(false)
				.without_time()
				.with_writer(writer.clone().within(TestScope::current()))
				.finish(),
		);
		Self {
			writer,
			_guard: tracing::dispatcher::set_default(&dispatch),
		}
	}

	/// The lines logged so far that hold `text`, oldest first.
	pub fn containing(&self, text: &str) -> Vec<String> {
		self.writer
			.clone()
			.into_string()
			.lines()
			.filter(|line| line.contains(text))
			.map(str::to_string)
			.collect()
	}
}

/// A [`MakeWriter`] collecting formatted events into a shared buffer.
#[derive(Default, Clone)]
pub(crate) struct CaptureWriter {
	written: Arc<Mutex<Vec<u8>>>,
	/// The one test whose events are kept, every event where `None`.
	scope: Option<Option<TestScope>>,
}

impl CaptureWriter {
	/// This writer, keeping only what is logged within `scope`.
	fn within(mut self, scope: Option<TestScope>) -> Self {
		self.scope = Some(scope);
		self
	}

	pub(crate) fn into_string(self) -> String {
		let written = self
			.written
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		String::from_utf8_lossy(&written).into_owned()
	}
}

impl io::Write for CaptureWriter {
	fn write(&mut self, data: &[u8]) -> io::Result<usize> {
		if self
			.scope
			.as_ref()
			.is_none_or(|scope| *scope == TestScope::current())
		{
			self.written
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner)
				.extend_from_slice(data);
		}
		Ok(data.len())
	}
	fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

impl<'a> MakeWriter<'a> for CaptureWriter {
	type Writer = Self;
	fn make_writer(&'a self) -> Self::Writer { self.clone() }
}
