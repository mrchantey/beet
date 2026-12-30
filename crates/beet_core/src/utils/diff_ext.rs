//! Comparing two sequences: the items they hold in the same order
//! ([`common`]), how alike they are ([`likeness`]), and two texts as the lines
//! between them ([`line_counts`]) or a unified diff ([`unified`]).
use crate::prelude::*;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::hash::Hash;

/// The most pairs [`common`] holds a length for at once, past which it
/// halves what it compares.
const MAX_TABLE: usize = 1 << 20;

/// The index pairs of the longest run of items `first` and `second` hold in
/// the same order, ascending: each `(i, j)` an item at `first[i]` equal to
/// `second[j]`. Its memory grows with their lengths, never their product.
///
/// ```
/// # use beet_core::prelude::*;
/// diff_ext::common(&["a", "b", "c"], &["b", "x", "c"])
/// 	.xpect_eq(vec![(1, 0), (2, 2)]);
/// ```
pub fn common<T: PartialEq>(first: &[T], second: &[T]) -> Vec<(usize, usize)> {
	let mut pairs = Vec::new();
	push_common(first, second, (0, 0), &mut pairs);
	pairs
}

/// Adds the [`common`] pairs of `first` and `second`, which start at `from`
/// in the whole.
fn push_common<T: PartialEq>(
	first: &[T],
	second: &[T],
	from: (usize, usize),
	pairs: &mut Vec<(usize, usize)>,
) {
	// what both start with is common, whatever follows
	let start = first
		.iter()
		.zip(second)
		.take_while(|(first, second)| first == second)
		.count();
	pairs.extend((0..start).map(|i| (from.0 + i, from.1 + i)));
	let (first, second) = (&first[start..], &second[start..]);
	let from = (from.0 + start, from.1 + start);
	if first.len().saturating_mul(second.len()) <= MAX_TABLE {
		return push_common_table(first, second, from, pairs);
	}
	if let [only] = first {
		if let Some(j) = second.iter().position(|item| item == only) {
			pairs.push((from.0, from.1 + j));
		}
		return;
	}
	// the longest run crosses the middle of `first` where the runs either
	// side of it add up to the most
	let middle = first.len() / 2;
	let before = common_lengths(first[..middle].iter(), second.iter());
	let after =
		common_lengths(first[middle..].iter().rev(), second.iter().rev());
	let split = (0..=second.len())
		.max_by_key(|split| before[*split] + after[second.len() - split])
		.unwrap_or_default();
	push_common(&first[..middle], &second[..split], from, pairs);
	push_common(
		&first[middle..],
		&second[split..],
		(from.0 + middle, from.1 + split),
		pairs,
	);
}

/// [`push_common`] by the length of every pair's run.
fn push_common_table<T: PartialEq>(
	first: &[T],
	second: &[T],
	from: (usize, usize),
	pairs: &mut Vec<(usize, usize)>,
) {
	// lengths[i][j]: the longest common run of first[i..] and second[j..]
	let mut lengths = vec![vec![0u32; second.len() + 1]; first.len() + 1];
	for i in (0..first.len()).rev() {
		for j in (0..second.len()).rev() {
			lengths[i][j] = match first[i] == second[j] {
				true => lengths[i + 1][j + 1] + 1,
				false => lengths[i + 1][j].max(lengths[i][j + 1]),
			};
		}
	}
	let (mut i, mut j) = (0, 0);
	while i < first.len() && j < second.len() {
		if first[i] == second[j] {
			pairs.push((from.0 + i, from.1 + j));
			i += 1;
			j += 1;
		} else if lengths[i + 1][j] >= lengths[i][j + 1] {
			i += 1;
		} else {
			j += 1;
		}
	}
}

/// The length of the longest common run of `first` and each start of
/// `second`, by how many items that start holds.
fn common_lengths<'a, T: 'a + PartialEq>(
	first: impl Iterator<Item = &'a T>,
	second: impl ExactSizeIterator<Item = &'a T> + Clone,
) -> Vec<u32> {
	let mut lengths = vec![0u32; second.len() + 1];
	for item in first {
		let mut diagonal = 0;
		for (j, other) in second.clone().enumerate() {
			let above = lengths[j + 1];
			lengths[j + 1] = match item == other {
				true => diagonal + 1,
				false => above.max(lengths[j]),
			};
			diagonal = above;
		}
	}
	lengths
}

/// How alike `first` and `second` are, `1` where equal and `0` where they
/// share nothing: the part of both that lies in runs they share, the longest
/// taken first and then those either side of it, so what is scattered counts
/// for little. `None` below `floor`, mostly told without comparing.
///
/// ```
/// # use beet_core::prelude::*;
/// let words = |text: &'static str| text.split(' ').collect::<Vec<_>>();
/// diff_ext::likeness(&words("a red beet"), &words("a big red beet"), 0.5)
/// 	.unwrap()
/// 	.xpect_close(6. / 7.);
/// diff_ext::likeness(&words("a red beet"), &words("two green peas"), 0.5)
/// 	.xpect_none();
/// ```
pub fn likeness<T: Eq + Hash>(
	first: &[T],
	second: &[T],
	floor: f32,
) -> Option<f32> {
	let total = first.len() + second.len();
	if total == 0 {
		return Some(1.);
	}
	let ratio = |shared: usize| 2. * shared as f32 / total as f32;
	let reaches = |shared: usize| ratio(shared) >= floor;
	// no more can be shared than the shorter holds, or both hold in any order
	if !reaches(first.len().min(second.len())) {
		return None;
	}
	let mut places = HashMap::<&T, Vec<usize>>::default();
	for (j, item) in second.iter().enumerate() {
		places.entry(item).or_default().push(j);
	}
	let mut counts = HashMap::<&T, usize>::default();
	for item in first {
		*counts.entry(item).or_default() += 1;
	}
	let held = counts
		.iter()
		.map(|(item, count)| {
			places
				.get(*item)
				.map_or(0, |places| places.len().min(*count))
		})
		.sum::<usize>();
	if !reaches(held) {
		return None;
	}
	// the longest run, then the same of what is before it and after it
	let mut shared = 0;
	let mut ranges = vec![(0..first.len(), 0..second.len())];
	// the run ending at each item of `second`, for the last item of `first`
	let mut ending = vec![0usize; second.len() + 1];
	while let Some((in_first, in_second)) = ranges.pop() {
		let (mut start, mut length) =
			((in_first.start, in_second.start), 0usize);
		let mut written = Vec::<(usize, usize)>::new();
		for i in in_first.clone() {
			let runs = places
				.get(&first[i])
				.into_iter()
				.flatten()
				.copied()
				.filter(|j| in_second.contains(j))
				.map(|j| (j, ending[j] + 1))
				.collect::<Vec<_>>();
			for (j, _) in written.drain(..) {
				ending[j + 1] = 0;
			}
			for (j, run) in &runs {
				ending[j + 1] = *run;
				if *run > length {
					(start, length) = ((i + 1 - run, j + 1 - run), *run);
				}
			}
			written = runs;
		}
		for (j, _) in written {
			ending[j + 1] = 0;
		}
		if length > 0 {
			shared += length;
			ranges.push((in_first.start..start.0, in_second.start..start.1));
			ranges.push((
				start.0 + length..in_first.end,
				start.1 + length..in_second.end,
			));
		}
	}
	reaches(shared).then(|| ratio(shared))
}

/// How many lines `after` holds that `before` does not, and `before` that
/// `after` does not.
///
/// ```
/// # use beet_core::prelude::*;
/// diff_ext::line_counts("beets\nare\nred", "beets\nred\nand\nsweet")
/// 	.xpect_eq((2, 1));
/// ```
pub fn line_counts(before: &str, after: &str) -> (usize, usize) {
	let (first, second) = (
		before.lines().collect::<Vec<_>>(),
		after.lines().collect::<Vec<_>>(),
	);
	let kept = common(&first, &second).len();
	(second.len() - kept, first.len() - kept)
}

/// Where in `after` the line `line` of `before` stands, both from one: the
/// line itself where it was kept, else the one now where it was.
///
/// ```
/// # use beet_core::prelude::*;
/// let (before, after) = ("beets\nare\nred", "fresh\nbeets\nred");
/// diff_ext::line_after(before, after, 1).xpect_eq(2);
/// // gone, what follows it is there now
/// diff_ext::line_after(before, after, 2).xpect_eq(3);
/// ```
pub fn line_after(before: &str, after: &str, line: usize) -> usize {
	let (first, second) = (
		before.lines().collect::<Vec<_>>(),
		after.lines().collect::<Vec<_>>(),
	);
	let index = line.saturating_sub(1);
	let above = common(&first, &second)
		.into_iter()
		.take_while(|(old, _)| *old <= index)
		.last();
	match above {
		Some((old, new)) if old == index => new + 1,
		Some((_, new)) => (new + 2).min(second.len()),
		None => 1,
	}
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

	/// Two texts too long for a table keep every line they share.
	#[crate::test]
	fn long_texts_share_what_they_hold() {
		let first = (0..3000).collect::<Vec<_>>();
		let second = (0..3000)
			.filter(|item| item % 7 != 0)
			.flat_map(|item| [item, item + 10_000])
			.collect::<Vec<_>>();
		let pairs = diff_ext::common(&first, &second);
		pairs.len().xpect_eq(second.len() / 2);
		pairs
			.iter()
			.all(|(i, j)| first[*i] == second[*j])
			.xpect_true();
		pairs
			.windows(2)
			.all(|pair| pair[0].0 < pair[1].0 && pair[0].1 < pair[1].1)
			.xpect_true();
	}

	#[crate::test]
	fn likeness_is_of_runs() {
		let letters = |text: &str| text.chars().collect::<Vec<_>>();
		diff_ext::likeness(&letters("beet"), &letters("beet"), 1.)
			.xpect_eq(Some(1.));
		diff_ext::likeness(&letters(""), &letters("beet"), 0.1).xpect_none();
		// the same letters in another order
		diff_ext::likeness(&letters("abcd"), &letters("dcba"), 0.)
			.xpect_eq(Some(0.25));
		// either side of the longest run
		diff_ext::likeness(&letters("a-beet-b"), &letters("a+beet+b"), 0.5)
			.xpect_eq(Some(0.75));
	}
}
