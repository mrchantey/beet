//! [`Ffmpeg`], the tool a video is encoded and muxed by.
use crate::prelude::*;

/// The `ffmpeg` a [`VideoExport`] encodes with, run by name from the `PATH`
/// unless given another program. A video is H.264 in `yuv420p` (`libx264`),
/// its sound AAC (`aac`) and its cues a timed text track (`mov_text`), so an
/// `ffmpeg` lacking any of them is refused naming it.
#[derive(Debug, Clone)]
pub struct Ffmpeg {
	/// The program run, a name on the `PATH` or a path.
	program: SmolStr,
}

impl Default for Ffmpeg {
	fn default() -> Self { Self::new("ffmpeg") }
}

impl Ffmpeg {
	/// The encoders a video needs: its pictures, its sound and its cues.
	pub const ENCODERS: [&str; 3] = ["libx264", "aac", "mov_text"];

	/// The `ffmpeg` run as `program`.
	pub fn new(program: impl Into<SmolStr>) -> Self {
		Self {
			program: program.into(),
		}
	}

	/// Checks this `ffmpeg` runs and holds every encoder a video needs
	/// ([`Self::ENCODERS`]).
	///
	/// # Errors
	/// Errors naming what is missing: the program, or an encoder.
	pub async fn require(&self) -> Result {
		let listed = self
			.command()
			.with_args(["-hide_banner", "-encoders"])
			.run_async_stdout()
			.await?;
		// each encoder a line of its flags, its name, then its description
		let names = listed
			.lines()
			.filter_map(|line| line.split_whitespace().nth(1))
			.collect::<Vec<_>>();
		for encoder in Self::ENCODERS {
			if !names.contains(&encoder) {
				bevybail!(
					"`{}` has no `{encoder}` encoder, which a video needs",
					self.program
				);
			}
		}
		Ok(())
	}

	/// The program with no arguments, refused naming it where it is not
	/// installed.
	pub(crate) fn command(&self) -> ChildProcess {
		ChildProcess::new(self.program.clone()).with_not_found(format!(
			"exporting a video runs `{}`, which is not installed here: \
			 install ffmpeg, ie from https://ffmpeg.org/download.html",
			self.program
		))
	}
}
