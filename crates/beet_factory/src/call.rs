//! A [`Call`]: a judgment an agent settled itself, read from its plan's
//! record.
use crate::prelude::*;

/// One judgment made without asking, a numbered item of its phase's
/// `### Calls` in the plan's `record.md`:
///
/// ```md
/// ## Phase 3: the feed
///
/// ### Calls
///
/// 1. Rows, not a file; turned down, a file, which a phone cannot read. `feed.rs`.
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
	/// Its number in its phase.
	pub number: u32,
	/// What was chosen and why, as markdown.
	pub text: String,
}

impl Call {
	/// The calls `record` holds for `phase`, in order, from every section
	/// headed with it. `None` where none says, ie a phase recorded before
	/// calls were, and empty where one says there were none.
	pub fn parse_phase(record: &str, phase: &str) -> Option<Vec<Self>> {
		let mut calls = None::<Vec<Self>>;
		let (mut in_phase, mut in_calls, mut fenced) = (false, false, false);
		for line in record.lines() {
			fenced ^= line.trim_start().starts_with("```");
			if fenced {
				continue;
			}
			if let Some(heading) = line.strip_prefix("## ") {
				in_phase = Self::heads(heading, phase);
				in_calls = false;
				continue;
			}
			if !in_phase {
				continue;
			}
			let opens =
				line.starts_with("### Calls") || line.starts_with("**Calls");
			if opens {
				in_calls = true;
				calls.get_or_insert_default();
				continue;
			}
			if line.starts_with('#') || line.starts_with("**") {
				in_calls = false;
			}
			if !in_calls {
				continue;
			}
			let calls = calls.get_or_insert_default();
			let bullet = line
				.strip_prefix("- ")
				.map(|text| (calls.len() as u32 + 1, text));
			if let Some((number, text)) =
				crate::decision::numbered(line).or(bullet)
			{
				calls.push(Self {
					number,
					text: text.into(),
				});
			} else if line.starts_with([' ', '\t'])
				&& let Some(call) = calls.last_mut()
			{
				call.text.push('\n');
				call.text.push_str(line.trim());
			}
		}
		calls
	}

	/// Whether `heading` names `phase`, ie `Phase 3: the feed`.
	fn heads(heading: &str, phase: &str) -> bool {
		let mut words = heading.split_whitespace();
		matches!(words.next(), Some("Phase" | "Phases" | "Night"))
			&& words
				.next()
				.is_some_and(|word| word.trim_end_matches([':', ',']) == phase)
	}

	/// Whether an alternative was turned down, so it is one the operator may
	/// have chosen otherwise.
	pub fn is_contentious(&self) -> bool {
		self.text.to_lowercase().contains("turned down")
	}

	/// The code it names, each a file or a symbol, the last first, which is
	/// where a call says what it touched.
	pub fn names(&self) -> impl Iterator<Item = &str> {
		self.text
			.split('`')
			.skip(1)
			.step_by(2)
			.collect::<Vec<_>>()
			.into_iter()
			.rev()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	const RECORD: &str = "# Record\n\n## Phase 1\n\n### Calls\n\nNone.\n\n## Phase 2, the rows\n\nbuilt\n\n### Calls\n\n1. Rows; turned down, a file. `Rows::read`, `rows.rs`.\n\tkept\n2. One table.\n\n**Verification.** passed\n\n1. no call\n\n## Phase 2.1\n\nbuilt\n";

	#[beet_core::test]
	fn reads_a_phases_calls() {
		let calls = Call::parse_phase(RECORD, "2").unwrap();
		calls.len().xpect_eq(2);
		calls[0].text.as_str().xpect_contains("kept");
		calls[0].is_contentious().xpect_true();
		calls[0]
			.names()
			.collect::<Vec<_>>()
			.xpect_eq(vec!["rows.rs", "Rows::read"]);
		calls[1].is_contentious().xpect_false();
		Call::parse_phase(RECORD, "1").unwrap().xpect_empty();
		Call::parse_phase(RECORD, "2.1").xpect_none();
	}
}
