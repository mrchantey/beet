//! Comparing two sequences: the items they hold in the same order
//! ([`common`]), and two texts as a unified diff ([`unified`]).
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// The index pairs of the longest run of items `first` and `second` hold in
/// the same order, ascending: each `(i, j)` an item at `first[i]` equal to
/// `second[j]`.
///
/// ```
/// # use beet_core::prelude::*;
/// diff_ext::common(&["a", "b", "c"], &["b", "x", "c"])
/// 	.xpect_eq(vec![(1, 0), (2, 2)]);
/// ```
pub fn common<T: PartialEq>(first: &[T], second: &[T]) -> Vec<(usize, usize)> {
	// lengths[i][j]: the longest common run of first[i..] and second[j..]
	let mut lengths = vec![vec![0usize; second.len() + 1]; first.len() + 1];
	for i in (0..first.len()).rev() {
		for j in (0..second.len()).rev() {
			lengths[i][j] = match first[i] == second[j] {
				true => lengths[i + 1][j + 1] + 1,
				false => lengths[i + 1][j].max(lengths[i][j + 1]),
			};
		}
	}
	let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
	while i < first.len() && j < second.len() {
		if first[i] == second[j] {
			pairs.push((i, j));
			i += 1;
			j += 1;
		} else if lengths[i + 1][j] >= lengths[i][j + 1] {
			i += 1;
		} else {
			j += 1;
		}
	}
	pairs
}

/// `before` and `after` as a unified diff of their lines, `context` lines
/// of each hunk's surroundings kept, empty where they hold the same lines.
///
/// ```
/// # use beet_core::prelude::*;
/// diff_ext::unified("beets\nare\nred", "beets\nare\npurple", 1)
/// 	.xpect_eq("@@ -2,2 +2,2 @@\n are\n-red\n+purple\n");
/// ```
pub fn unified(before: &str, after: &str, context: usize) -> String {
	let (first, second) = (
		before.lines().collect::<Vec<_>>(),
		after.lines().collect::<Vec<_>>(),
	);
	// every line as kept, removed or added, in order
	let mut lines = Vec::new();
	let (mut i, mut j) = (0, 0);
	for (next_i, next_j) in common(&first, &second)
		.into_iter()
		.chain([(first.len(), second.len())])
	{
		lines.extend((i..next_i).map(|i| Line::Removed(i)));
		lines.extend((j..next_j).map(|j| Line::Added(j)));
		if next_i < first.len() {
			lines.push(Line::Kept(next_i));
		}
		(i, j) = (next_i + 1, next_j + 1);
	}
	// each change with its context, hunks closer than twice it joined
	let changed = lines
		.iter()
		.enumerate()
		.filter(|(_, line)| !matches!(line, Line::Kept(..)))
		.map(|(index, _)| index)
		.collect::<Vec<_>>();
	let mut hunks: Vec<(usize, usize)> = Vec::new();
	for index in changed {
		let (start, end) = (
			index.saturating_sub(context),
			(index + context + 1).min(lines.len()),
		);
		match hunks.last_mut() {
			Some(last) if start <= last.1 => last.1 = end,
			_ => hunks.push((start, end)),
		}
	}
	let mut out = String::new();
	for (start, end) in hunks {
		let hunk = &lines[start..end];
		let (from, to) = Line::starts(&lines[..start]);
		let removed =
			hunk.iter().filter(|line| !matches!(line, Line::Added(_)));
		let added =
			hunk.iter().filter(|line| !matches!(line, Line::Removed(_)));
		out.push_str(&format!(
			"@@ -{},{} +{},{} @@\n",
			from + 1,
			removed.count(),
			to + 1,
			added.count()
		));
		for line in hunk {
			out.push_str(&match line {
				Line::Kept(i) => format!(" {}\n", first[*i]),
				Line::Removed(i) => format!("-{}\n", first[*i]),
				Line::Added(j) => format!("+{}\n", second[*j]),
			});
		}
	}
	out
}

/// One line of a unified diff, by its index on each side it is on.
enum Line {
	Kept(usize),
	Removed(usize),
	Added(usize),
}

impl Line {
	/// How many lines of each side `lines` hold, so where the next starts.
	fn starts(lines: &[Line]) -> (usize, usize) {
		lines.iter().fold((0, 0), |(from, to), line| match line {
			Line::Kept(..) => (from + 1, to + 1),
			Line::Removed(_) => (from + 1, to),
			Line::Added(_) => (from, to + 1),
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn equal_texts_have_no_hunk() {
		diff_ext::unified("a\nb", "a\nb", 3).xpect_eq("");
	}

	#[crate::test]
	fn distant_changes_are_separate_hunks() {
		let before = "1\n2\n3\n4\n5\n6\n7\n8";
		let after = "0\n2\n3\n4\n5\n6\n7\n9";
		diff_ext::unified(before, after, 1).xpect_eq(
			"@@ -1,2 +1,2 @@\n-1\n+0\n 2\n@@ -7,2 +7,2 @@\n 7\n-8\n+9\n",
		);
	}

	#[crate::test]
	fn an_addition_counts_on_one_side() {
		diff_ext::unified("a\nc", "a\nb\nc", 3)
			.xpect_eq("@@ -1,2 +1,3 @@\n a\n+b\n c\n");
	}
}
