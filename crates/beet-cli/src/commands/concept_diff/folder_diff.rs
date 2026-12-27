use super::*;
use beet::prelude::*;

/// What a change did to a [`SourceFolder`]: its symbols by module, and each
/// file that is no source.
#[derive(Default)]
pub(super) struct FolderDiff {
	pub outline: OutlineDiff,
	/// Prose and pages, each by title.
	pub documents: Vec<FileDiff>,
	/// What a program wrote, no snapshot among it.
	pub generated: Vec<FileDiff>,
	/// How many snapshots changed, by the module each is of and `None` for one
	/// of no module.
	pub snapshots: Vec<(Option<SmolStr>, DiffStatus, usize)>,
	/// The rest.
	pub others: Vec<FileDiff>,
	/// How many files changed.
	pub files: usize,
	/// How many lines they gained.
	pub gained: usize,
	/// How many they lost.
	pub lost: usize,
}

/// One file a change touched.
pub(super) struct FileDiff {
	/// Renamed where its path differs.
	pub status: DiffStatus,
	/// Its path, the one it had where it is gone.
	pub path: String,
	/// The path it had, where it was renamed.
	pub before: Option<String>,
	/// What it calls itself, empty where it does not.
	pub title: String,
	pub gained: usize,
	pub lost: usize,
}

/// What a file is, which decides how its change is told.
enum FileKind {
	Snapshot,
	Generated,
	Source,
	Document,
	Other,
}

impl FileKind {
	/// By the path of the file, then what `text` opens with.
	fn of(path: &str, text: &str) -> Self {
		let name = path.rsplit('/').next().unwrap_or(path);
		let extension = name.rsplit_once('.').map_or("", |(_, last)| last);
		let opening = text
			.char_indices()
			.nth(400)
			.map_or(text, |(end, _)| &text[..end]);
		let is_generated = extension == "lock"
			|| name == "package-lock.json"
			|| ["@generated", "DO NOT EDIT", "automatically generated"]
				.iter()
				.any(|mark| opening.contains(mark));
		if extension == "snap" || format!("/{path}").contains("/snapshots/") {
			Self::Snapshot
		} else if is_generated {
			Self::Generated
		} else {
			match extension {
				"rs" => Self::Source,
				"md" | "mdx" | "bsx" => Self::Document,
				_ => Self::Other,
			}
		}
	}
}

impl FolderDiff {
	/// The least the lines of two files share to be one renamed.
	const RENAMED: f32 = 0.5;

	pub fn new(before: &SourceFolder, after: &SourceFolder) -> Result<Self> {
		let mut diff = Self::default();
		let mut crates = SourceCrates::new(before, after);
		let mut sources = Vec::new();
		for (old, new) in Self::changed_paths(before, after)? {
			let text = |side: &SourceFolder, path: &Option<String>| {
				path.as_ref()
					.and_then(|path| side.read_text(path))
					.unwrap_or_default()
			};
			let (old_text, new_text) = (text(before, &old), text(after, &new));
			let (gained, lost) = diff_ext::line_counts(&old_text, &new_text);
			diff.files += 1;
			diff.gained += gained;
			diff.lost += lost;
			let status = match (&old, &new) {
				(None, _) => DiffStatus::Added,
				(_, None) => DiffStatus::Removed,
				(old, new) if old != new => DiffStatus::Renamed,
				_ => DiffStatus::Changed,
			};
			let Some(path) = new.clone().or(old.clone()) else {
				continue;
			};
			let current = match new.is_some() {
				true => &new_text,
				false => &old_text,
			};
			let kind = FileKind::of(&path, current);
			let file = |title: String| FileDiff {
				status,
				path: path.clone(),
				before: old.clone().filter(|_| status == DiffStatus::Renamed),
				title,
				gained,
				lost,
			};
			match kind {
				FileKind::Document => diff.documents.push(file(title(current))),
				FileKind::Generated => diff.generated.push(file(default())),
				FileKind::Other => diff.others.push(file(default())),
				FileKind::Snapshot => diff.count_snapshot(
					crates.snapshot_module(&path),
					match status {
						DiffStatus::Renamed => DiffStatus::Changed,
						status => status,
					},
				),
				FileKind::Source => {
					let mut read = |side: &SourceFolder,
					                path: Option<String>,
					                source: &str| {
						path.map(|path| OutlinedDocument {
							module: crates.module(&path),
							among_tests: crates.is_among_tests(side, &path),
							path: path.into(),
							outline: RustParser::outline(source),
							source: source.to_string(),
						})
					};
					sources.push(DocumentChange {
						before: read(before, old, &old_text),
						after: read(after, new, &new_text),
					});
				}
			}
		}
		diff.outline = OutlineDiff::new(sources);
		diff.xok()
	}

	fn count_snapshot(&mut self, module: Option<SmolStr>, status: DiffStatus) {
		match self
			.snapshots
			.iter_mut()
			.find(|(of, counted, _)| *of == module && *counted == status)
		{
			Some((_, _, count)) => *count += 1,
			None => self.snapshots.push((module, status, 1)),
		}
	}

	/// The path either side of every file that is not the same on both, by
	/// path, one renamed paired with what it was.
	fn changed_paths(
		before: &SourceFolder,
		after: &SourceFolder,
	) -> Result<Vec<(Option<String>, Option<String>)>> {
		let (old, new) = (before.files()?, after.files()?);
		let mut changes = old
			.intersection(&new)
			.filter(|path| before.read(path) != after.read(path))
			.map(|path| (Some(path.clone()), Some(path.clone())))
			.collect::<Vec<_>>();
		let read = |side: &SourceFolder, path: &String| {
			(path.clone(), side.read_text(path).unwrap_or_default())
		};
		let mut removed = old
			.difference(&new)
			.map(|path| read(before, path))
			.collect::<Vec<_>>();
		let mut added = new
			.difference(&old)
			.map(|path| read(after, path))
			.collect::<Vec<_>>();
		// each file gone against each new one of its extension
		let parts = |path: &str| -> (String, String) {
			let name = path.rsplit('/').next().unwrap_or(path);
			let extension = name.rsplit_once('.').map_or("", |(_, last)| last);
			(name.to_string(), extension.to_string())
		};
		let mut candidates = Vec::new();
		for (old, old_text) in &removed {
			let old_lines = old_text.lines().collect::<Vec<_>>();
			for (new, new_text) in &added {
				let (old_parts, new_parts) = (parts(old), parts(new));
				if old_parts.1 != new_parts.1 {
					continue;
				}
				let new_lines = new_text.lines().collect::<Vec<_>>();
				if let Some(score) =
					diff_ext::likeness(&old_lines, &new_lines, Self::RENAMED)
				{
					candidates.push((
						score,
						old_parts.0 == new_parts.0,
						old.clone(),
						new.clone(),
					));
				}
			}
		}
		// the likest first, and of those as like the one keeping its name
		candidates.sort_by(|first, second| {
			second.0.total_cmp(&first.0).then(second.1.cmp(&first.1))
		});
		for (_, _, old, new) in candidates {
			let is_open = removed.iter().any(|(path, _)| *path == old)
				&& added.iter().any(|(path, _)| *path == new);
			if is_open {
				removed.retain(|(path, _)| *path != old);
				added.retain(|(path, _)| *path != new);
				changes.push((Some(old), Some(new)));
			}
		}
		changes.extend(removed.into_iter().map(|(path, _)| (Some(path), None)));
		changes.extend(added.into_iter().map(|(path, _)| (None, Some(path))));
		changes.sort_by(|first, second| {
			let path = |change: &(Option<String>, Option<String>)| {
				change.1.clone().or(change.0.clone())
			};
			path(first).cmp(&path(second))
		});
		changes.xok()
	}
}

/// What a document calls itself: the `title` of its front matter, else its
/// first heading, markdown's or markup's.
fn title(text: &str) -> String {
	let front = ["+++", "---"].into_iter().find_map(|fence| {
		text.strip_prefix(fence)?
			.strip_prefix('\n')?
			.split_once(&format!("\n{fence}\n"))
			.map(|(front, _)| front)
	});
	front
		.and_then(|front| {
			front.lines().find_map(|line| {
				line.strip_prefix("title")?
					.trim_start()
					.strip_prefix(['=', ':'])?
					.trim()
					.trim_matches('"')
					.to_string()
					.xsome()
			})
		})
		.or_else(|| {
			text.lines()
				.find_map(|line| line.strip_prefix("# "))
				.map(|heading| heading.trim().to_string())
		})
		.or_else(|| {
			let (_, opened) = text.split_once("<h1")?;
			let (_, heading) = opened.split_once('>')?;
			heading.split('<').next()?.trim().to_string().xsome()
		})
		.unwrap_or_default()
}
