//! [`Welcome`]: what a beet binary says of itself, before any entry.
use crate::prelude::*;
use beet_core::prelude::*;

/// What a beet binary answers a command line that asks for it rather than for
/// anything it runs: `beet --version`, and `beet` or `beet --help` where there
/// is no entry to run.
#[derive(Debug, Clone)]
pub struct Welcome {
	/// The name the binary was run by, ie `beet`.
	program: SmolStr,
	/// The version of the binary's own crate, where it registered one.
	version: Option<Version>,
	/// The entry that was looked for, where the command line meant to run one.
	missing: Option<NoEntryFound>,
}

impl Welcome {
	/// Beet's logo, each beet and the leaf filled with the letter it is of the
	/// name, so it reads with no color too.
	const LOGO: [&'static str; 13] = [
		"                      ttttt",
		"bbbbbbbbbbb    eeee   tttt",
		"bbbbbbbbbbb   eeeeee  t",
		" bbbbbbbbb   eeeeeeee",
		"  bbbbbbb   eeeeeeeeee",
		"   bbbbb   eeeeeeeeeeee",
		"    bbb   eeeeeeeeeeee",
		"",
		"        eeeeeeeeeeee",
		"       eeeeeeeeeeee",
		"        eeeeeeeeee",
		"         eeeeeeee",
		"          eeeeee",
	];
	/// The columns [`LOGO`](Self::LOGO) takes.
	const LOGO_WIDTH: usize = 27;
	/// Where the logo's lower beet starts, whose letter the beet above it
	/// shares.
	const LOWER_BEET: usize = 7;
	/// Where somebody new starts.
	const FIRST_LESSON: &'static str =
		"https://beet.org/docs/tutorials/guestbook-scenes";

	/// The binary `world` runs in.
	pub fn new(world: &mut World) -> Self {
		Self {
			program: Self::program(),
			version: CrateRegistration::primary(world)
				.map(|registration| registration.version().clone()),
			missing: None,
		}
	}

	/// Set the entry that was looked for and not found.
	pub fn with_missing(mut self, missing: NoEntryFound) -> Self {
		self.missing = Some(missing);
		self
	}

	/// The name this process was run by, `beet` where it has none to read.
	pub(crate) fn program() -> SmolStr {
		env_ext::program_name().unwrap_or_else(|| "beet".into())
	}

	/// The binary and its version on one line, ie `beet 0.1.0`.
	pub fn version_line(&self) -> String {
		match &self.version {
			Some(version) => format!("{} {version}", self.program),
			None => self.program.to_string(),
		}
	}

	/// The page as stdout takes it: to the terminal's width, painted where it
	/// is one that takes color.
	pub fn for_stdout(&self) -> String {
		self.page(terminal_ext::is_stdout_terminal())
	}

	/// The page as stderr takes it, see [`for_stdout`](Self::for_stdout).
	pub fn for_stderr(&self) -> String {
		self.page(terminal_ext::is_stderr_terminal())
	}

	fn page(&self, is_terminal: bool) -> String {
		self.write(
			TermPage::new(terminal_ext::size().x as usize)
				.with_color(is_terminal && env_ext::allows_color()),
		)
	}

	/// Write what the binary is, how it is asked for anything and every flag
	/// it launches with onto `page`.
	fn write(&self, mut page: TermPage) -> String {
		let program = &self.program;
		self.write_title(&mut page);
		page.gap();
		match &self.missing {
			Some(NoEntryFound { start }) => page.paragraph(&format!(
				"There is nothing to run yet: no `main.bsx` in {start}, or in \
				 any folder above it."
			)),
			None => page.paragraph(&format!(
				"{program} runs the `main.bsx` in this folder, or in the \
				 nearest folder above it."
			)),
		};
		let command = |rest: &str| format!("{program}{rest}");
		page.heading("Start here")
			.line(format!("  {}", Self::FIRST_LESSON))
			.heading("Commands")
			.rows([
				(command(""), "Run the file, with every server it declares."),
				(command(" <route>"), "Run one of its routes."),
				(command(" --help"), "List its routes."),
				(command(" <route> --help"), "Say all that a route takes."),
				(command(" --version"), "Print the version."),
			])
			.heading("Flags")
			.rows(Self::launch_flags())
			.gap()
			.paragraph(
				"Each is also read from the environment, ie `BEET_ENTRY` for \
				 `--entry`.",
			);
		page.finish()
	}

	/// The logo, the version and the tagline: side by side, or one beneath
	/// the other where the page is too narrow, and the logo left out where it
	/// would not fit at all.
	fn write_title(&self, page: &mut TermPage) {
		let tagline = "A person-centered OS for homegrown tech";
		let version = page.paint(TermStyle::new().bold(), &self.version_line());
		let is_beside = Self::LOGO_WIDTH + 4 + tagline.len() <= page.width();
		if Self::LOGO_WIDTH <= page.width() {
			for (row, letters) in Self::LOGO.iter().enumerate() {
				let beside = match row {
					4 if is_beside => version.as_str(),
					5 if is_beside => tagline,
					_ => "",
				};
				let pad = Self::LOGO_WIDTH + 4 - letters.len();
				let logo = Self::paint_logo(page, row, letters);
				page.line(format!("{logo}{}{beside}", " ".repeat(pad)));
			}
			if !is_beside {
				page.gap();
			}
		}
		if !is_beside {
			page.line(version).paragraph(tagline);
		}
	}

	/// The logo's `row` in its own colors, each the nearest a terminal of 256
	/// has.
	fn paint_logo(page: &TermPage, row: usize, letters: &str) -> String {
		letters
			.split_inclusive(' ')
			.map(|run| {
				let color = match run.chars().next() {
					Some('b') => 36,
					Some('t') => 205,
					Some('e') if row < Self::LOWER_BEET => 79,
					Some('e') => 29,
					_ => return run.to_string(),
				};
				let style = TermStyle::new().fg(TermColor::Fixed(color));
				page.paint(style, run)
			})
			.collect()
	}

	/// Each knob a person launches the binary with beside what it does, in a
	/// sentence: every [`BootstrapConfig`] field but those a server writes
	/// into the pages it serves.
	pub(crate) fn launch_flags() -> Vec<(String, String)> {
		ParamContract::of::<BootstrapConfig>()
			.map(|contract| {
				contract
					.fields()
					.iter()
					.filter(|field| {
						!BootstrapConfig::PAGE_KNOBS
							.contains(&field.flag().as_str())
					})
					.map(|field| {
						(
							format!("--{}", field.flag()),
							str_ext::first_sentence(
								field.description().unwrap_or_default(),
							),
						)
					})
					.collect()
			})
			.unwrap_or_default()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn welcome() -> Welcome {
		Welcome {
			program: "beet".into(),
			version: Some(Version::parse("0.1.0").unwrap()),
			missing: None,
		}
	}

	#[beet_core::test]
	fn prints_plain() { welcome().write(TermPage::new(80)).xpect_snapshot(); }

	/// No line passes the width of a narrow terminal but the lesson's address,
	/// which is one word, and the logo is left out where it does not fit.
	#[beet_core::test]
	fn fits_a_narrow_terminal() {
		for width in [24, 30, 40, 60, 80, 200] {
			let page = welcome().write(TermPage::new(width));
			page.lines()
				.filter(|line| !line.contains("https://"))
				.filter(|line| line.contains(' '))
				.filter(|line| line.trim_start().contains(' '))
				.map(|line| line.chars().count())
				.max()
				.unwrap()
				.xpect_less_or_equal_to(width);
			page.contains("bbbbbbbbbbb").xpect_eq(width >= 27);
		}
	}

	/// The colors are all that a painted page adds.
	#[beet_core::test]
	fn color_is_all_that_paint_adds() {
		let mut painted = welcome().write(TermPage::new(80).with_color(true));
		while let Some(start) = painted.find('\x1b') {
			let end = start + painted[start..].find('m').unwrap();
			painted.replace_range(start..=end, "");
		}
		painted.xpect_eq(welcome().write(TermPage::new(80)));
	}

	/// Where the command line meant to run something, it says what was missing.
	#[beet_core::test]
	fn says_what_is_missing() {
		welcome()
			.with_missing(NoEntryFound {
				start: AbsPath::new("/garden").unwrap(),
			})
			.write(TermPage::new(80))
			.xpect_contains("no `main.bsx` in /garden");
	}

	#[beet_core::test]
	fn names_its_version() { welcome().version_line().xpect_eq("beet 0.1.0"); }
}
