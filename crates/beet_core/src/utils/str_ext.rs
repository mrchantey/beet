//! String helpers with no natural home on a beet type.
use alloc::vec::Vec;

/// The trimmed, non-empty items of a comma separated list, the shape a
/// list-valued flag takes (`--only=a,b`, `--recipients=age1..,age1..`).
///
/// Trimming is the part a caller has to want: a flag whose items may carry
/// significant leading space parses its own list.
///
/// ```rust
/// # use beet_core::prelude::*;
/// str_ext::csv(" a, ,b ").collect::<Vec<_>>().xpect_eq(vec!["a", "b"]);
/// ```
pub fn csv(list: &str) -> impl Iterator<Item = &str> {
	list.split(',')
		.map(str::trim)
		.filter(|item| !item.is_empty())
}

/// The edit distance between `a` and `b`: the fewest single-char
/// insertions, deletions, substitutions and swaps of two adjacent chars
/// turning one into the other (optimal string alignment), so a transposed
/// pair, the commonest typo, costs one edit.
///
/// ```rust
/// # use beet_core::prelude::*;
/// str_ext::edit_distance("elevate", "elevated").xpect_eq(1);
/// str_ext::edit_distance("stage", "stag").xpect_eq(1);
/// str_ext::edit_distance("titel", "title").xpect_eq(1);
/// str_ext::edit_distance("", "abc").xpect_eq(3);
/// ```
pub fn edit_distance(a: &str, b: &str) -> usize {
	let a = a.chars().collect::<Vec<_>>();
	let b = b.chars().collect::<Vec<_>>();
	// the dynamic programming table's last two rows and the one being filled
	let mut before = Vec::new();
	let mut row = (0..=b.len()).collect::<Vec<_>>();
	for (i, a_char) in a.iter().enumerate() {
		let mut next = alloc::vec![i + 1; b.len() + 1];
		for (j, b_char) in b.iter().enumerate() {
			let substitution = row[j] + usize::from(a_char != b_char);
			let mut distance =
				substitution.min(row[j + 1] + 1).min(next[j] + 1);
			if i > 0 && j > 0 && *a_char == b[j - 1] && a[i - 1] == *b_char {
				distance = distance.min(before[j - 1] + 1);
			}
			next[j + 1] = distance;
		}
		before = core::mem::replace(&mut row, next);
	}
	row[b.len()]
}

/// The candidate `target` most plausibly misspells, for a "did you mean"
/// hint: the nearest by [`edit_distance`] within a third of the longer
/// length (at least two edits), the first listed on a tie. `None` when
/// nothing is that close.
///
/// ```rust
/// # use beet_core::prelude::*;
/// str_ext::closest("elevate", ["roll", "elevated", "dry-run"])
/// 	.xpect_eq(Some("elevated"));
/// str_ext::closest("titel", ["time", "title"]).xpect_eq(Some("title"));
/// str_ext::closest("verbose", ["roll", "elevated"]).xpect_none();
/// ```
pub fn closest<'a>(
	target: &str,
	candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
	candidates
		.into_iter()
		.map(|candidate| (edit_distance(target, candidate), candidate))
		.filter(|(distance, candidate)| {
			*distance <= (target.len().max(candidate.len()) / 3).max(2)
		})
		.min_by_key(|(distance, _)| *distance)
		.map(|(_, candidate)| candidate)
}

/// `a` against `b` in [natural sort order](https://blog.codinghorror.com/sorting-for-humans-natural-sort-order/):
/// a run of digits compares as the number it spells, so `page2` comes before
/// `page10`, and everything else char by char.
///
/// ```rust
/// # use beet_core::prelude::*;
/// let mut pages = vec!["page10", "page1", "page2"];
/// pages.sort_by(|a, b| str_ext::natural_cmp(a, b));
/// pages.xpect_eq(vec!["page1", "page2", "page10"]);
/// ```
pub fn natural_cmp(a: &str, b: &str) -> core::cmp::Ordering {
	use core::cmp::Ordering;
	let (mut a, mut b) = (a, b);
	loop {
		let (Some(char_a), Some(char_b)) = (a.chars().next(), b.chars().next())
		else {
			return a.len().cmp(&b.len());
		};
		if char_a.is_ascii_digit() && char_b.is_ascii_digit() {
			let digits = |text: &str| {
				text.find(|c: char| !c.is_ascii_digit())
					.unwrap_or(text.len())
			};
			let (run_a, rest_a) = a.split_at(digits(a));
			let (run_b, rest_b) = b.split_at(digits(b));
			// the same number however many leading zeros it is written with
			let (num_a, num_b) =
				(run_a.trim_start_matches('0'), run_b.trim_start_matches('0'));
			match num_a.len().cmp(&num_b.len()).then(num_a.cmp(num_b)) {
				Ordering::Equal => (a, b) = (rest_a, rest_b),
				other => return other,
			}
		} else {
			match char_a.cmp(&char_b) {
				Ordering::Equal => {
					(a, b) = (&a[char_a.len_utf8()..], &b[char_b.len_utf8()..])
				}
				other => return other,
			}
		}
	}
}

/// `text` with each link to a symbol or to no web page as its text, its
/// target meaning nothing outside the docs it was written in.
///
/// ```
/// # use beet_core::prelude::*;
/// str_ext::unlinked("A [`Beet`](super::Beet) of [the web](https://beet.org)")
/// 	.xpect_eq("A `Beet` of [the web](https://beet.org)");
/// ```
pub fn unlinked(text: &str) -> alloc::string::String {
	let mut out = alloc::string::String::new();
	let mut rest = text;
	while let Some(open) = rest.find('[') {
		out.push_str(&rest[..open]);
		rest = &rest[open..];
		let Some(close) = rest.find(']') else { break };
		let (label, after) = (&rest[1..close], &rest[close + 1..]);
		// what the label names, in brackets of either kind
		let target = match after.chars().next() {
			Some('(') => after.find(')'),
			Some('[') => after.find(']'),
			_ => None,
		}
		.map(|end| &after[..=end]);
		let is_code =
			label.len() > 2 && label.starts_with('`') && label.ends_with('`');
		let is_local = target.is_some_and(|target| {
			target.starts_with('(')
				&& !target.starts_with("(http:")
				&& !target.starts_with("(https:")
		});
		match is_code || is_local {
			true => {
				out.push_str(label);
				rest = &after[target.map_or(0, str::len)..];
			}
			false => {
				out.push('[');
				rest = &rest[1..];
			}
		}
	}
	out.push_str(rest);
	out
}

/// A doc comment as reflection holds it, ie `" One line.\n Two."`, as its
/// author wrote it: the one space each `///` line keeps after the slashes
/// removed, and the whole trimmed, so a markdown render reads it as prose.
///
/// ```rust
/// # use beet_core::prelude::*;
/// str_ext::doc_comment(" A theme.\n\n Its `color`\n   indented.\n")
/// 	.xpect_eq("A theme.\n\nIts `color`\n  indented.");
/// ```
pub fn doc_comment(docs: &str) -> alloc::string::String {
	docs.lines()
		.map(|line| line.strip_prefix(' ').unwrap_or(line))
		.collect::<Vec<_>>()
		.join("\n")
		.trim()
		.into()
}

/// The first sentence of a doc comment, on one line and naming each symbol it
/// links as its text: what a listing says of a thing its docs describe in
/// full.
///
/// ```rust
/// # use beet_core::prelude::*;
/// str_ext::first_sentence(" Reads a [`Record`],\n once. Then waits.\n\n More.")
/// 	.xpect_eq("Reads a `Record`, once.");
/// str_ext::first_sentence("Opens `main.bsx`").xpect_eq("Opens `main.bsx`");
/// ```
pub fn first_sentence(docs: &str) -> alloc::string::String {
	let paragraph = docs
		.trim()
		.lines()
		.map(str::trim)
		.take_while(|line| !line.is_empty())
		.collect::<Vec<_>>()
		.join(" ");
	let end = paragraph
		.find(". ")
		.map_or(paragraph.len(), |position| position + 1);
	unlinked(&paragraph[..end])
}
