//! [`TestLog`]: what a test's own thread logs.
use bevy::log::tracing::subscriber::DefaultGuard;
use bevy::log::tracing::subscriber::set_default;
use std::sync::Arc;
use std::sync::Mutex;

/// What this thread logs from its making until it drops.
pub(crate) struct TestLog {
	written: LogWriter,
	_guard: DefaultGuard,
}

impl TestLog {
	pub fn new() -> Self {
		let written = LogWriter::default();
		let writer = written.clone();
		let subscriber = bevy::log::tracing_subscriber::fmt()
			.with_writer(move || writer.clone())
			.with_ansi(false)
			// wasm has no system clock
			.without_time()
			.finish();
		Self {
			written,
			_guard: set_default(subscriber),
		}
	}

	/// What `func` logs.
	pub fn of(func: impl FnOnce()) -> String {
		let log = Self::new();
		func();
		log.text()
	}

	/// What was logged so far.
	pub fn text(&self) -> String {
		String::from_utf8_lossy(&self.written.0.lock().unwrap()).into_owned()
	}
}

/// A writer collecting what a subscriber writes.
#[derive(Default, Clone)]
struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogWriter {
	fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
		self.0.lock().unwrap().extend_from_slice(data);
		Ok(data.len())
	}
	fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}
