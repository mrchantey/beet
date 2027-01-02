//! How much memory this process has left to take ([`free`]), asked before work
//! whose size is known ahead: refusing it names what it needed, where running
//! out is a process killed with no reason given. And what a value takes, which
//! a cache is bounded by: [`text_bytes`] for text, a type's own `heap_bytes`
//! for the rest, ie [`Value::heap_bytes`](crate::prelude::Value::heap_bytes).

/// How many bytes this process may still take, the least of what the machine,
/// each control group holding the process and its address space limit leave
/// it, a cache the system gives back on demand counted as free. `None` where
/// the platform does not say, any but Linux.
///
/// It is true for the moment it is read, other processes taking and giving
/// back meanwhile.
pub fn free() -> Option<u64> {
	#[cfg(all(feature = "std", target_os = "linux"))]
	return linux::free();
	#[cfg(not(all(feature = "std", target_os = "linux")))]
	return None;
}

/// The heap `text` takes as a [`SmolStr`](crate::prelude::SmolStr), none where
/// it is short enough to be held inline.
pub fn text_bytes(text: &str) -> usize {
	/// The longest text held inline.
	const INLINE: usize = 23;
	/// The counts an `Arc<str>` keeps before its text.
	const COUNTS: usize = 2 * size_of::<usize>();
	match text.len() {
		0..=INLINE => 0,
		len => len + COUNTS,
	}
}

#[cfg(all(feature = "std", target_os = "linux"))]
mod linux {
	use crate::prelude::*;
	use std::path::Path;
	use std::path::PathBuf;

	const KIB: u64 = 1024;

	pub fn free() -> Option<u64> {
		let read = |path: &str| fs_ext::read_to_string(path).ok();
		let groups = read("/proc/self/cgroup")
			.map(|groups| MemoryGroup::holding(&groups))
			.unwrap_or_default();
		[
			read("/proc/meminfo").and_then(|text| machine(&text)),
			read("/proc/self/limits")
				.zip(read("/proc/self/status"))
				.and_then(|(limits, status)| address_space(&limits, &status)),
		]
		.into_iter()
		.chain(groups.iter().map(MemoryGroup::free))
		.flatten()
		.min()
	}

	/// The figure after `name` in `text`, a line of either.
	fn figure(text: &str, name: &str) -> Option<u64> {
		text.lines()
			.find_map(|line| line.strip_prefix(name))?
			.split_whitespace()
			.next()?
			.parse()
			.ok()
	}

	/// What `/proc/meminfo` says is available, swap included.
	pub fn machine(meminfo: &str) -> Option<u64> {
		let available = figure(meminfo, "MemAvailable:")?;
		let swap = figure(meminfo, "SwapFree:").unwrap_or_default();
		Some((available + swap) * KIB)
	}

	/// What the address space limit, `ulimit -v`, leaves, `None` where there
	/// is none.
	pub fn address_space(limits: &str, status: &str) -> Option<u64> {
		let limit = figure(limits, "Max address space")?;
		let used = figure(status, "VmSize:")? * KIB;
		Some(limit.saturating_sub(used))
	}

	/// A control group limiting memory, by its folder.
	pub struct MemoryGroup {
		folder: PathBuf,
		limit: &'static str,
		usage: &'static str,
		/// What `memory.stat` calls the pages of files, given back on demand.
		cache: &'static str,
	}

	impl MemoryGroup {
		const ROOT: &'static str = "/sys/fs/cgroup";

		/// Every group `/proc/self/cgroup` places the process in, each with
		/// those above it, whose limits hold it too.
		pub fn holding(groups: &str) -> Vec<Self> {
			groups
				.lines()
				.filter_map(|line| {
					let mut parts = line.splitn(3, ':').skip(1);
					let (controllers, path) = (parts.next()?, parts.next()?);
					let path = path.trim_start_matches('/');
					match controllers {
						"" => (Path::new(Self::ROOT).to_path_buf(), path, [
							"memory.max",
							"memory.current",
							"file",
						])
							.xsome(),
						"memory" => {
							(Path::new(Self::ROOT).join("memory"), path, [
								"memory.limit_in_bytes",
								"memory.usage_in_bytes",
								"total_cache",
							])
								.xsome()
						}
						_ => None,
					}
				})
				.flat_map(|(root, path, [limit, usage, cache])| {
					Path::new(path)
						.ancestors()
						.map(|path| Self {
							folder: root.join(path),
							limit,
							usage,
							cache,
						})
						.collect::<Vec<_>>()
				})
				.collect()
		}

		/// What the group's limit leaves, `None` where it sets none.
		pub fn free(&self) -> Option<u64> {
			let read = |name: &str| {
				fs_ext::read_to_string(self.folder.join(name)).ok()
			};
			let limit = read(self.limit)?.trim().parse::<u64>().ok()?;
			let usage = read(self.usage)?.trim().parse::<u64>().ok()?;
			let cache = read("memory.stat")
				.and_then(|stat| figure(&stat, &format!("{} ", self.cache)))
				.unwrap_or_default();
			limit.saturating_sub(usage.saturating_sub(cache)).xsome()
		}

		#[cfg(test)]
		pub fn folder(&self) -> &Path { &self.folder }
	}
}

#[cfg(all(test, feature = "std", target_os = "linux"))]
mod test {
	use super::linux;
	use crate::prelude::*;

	#[crate::test]
	fn reads_what_the_machine_leaves() {
		linux::machine(
			"MemTotal: 900 kB\nMemAvailable:   300 kB\nSwapFree:  20 kB\n",
		)
		.xpect_eq(Some(320 * 1024));
		// an unlimited address space limits nothing
		let limits = |limit: &str| {
			format!("Max address space         {limit}      unlimited bytes\n")
		};
		let status = "VmPeak:\t 90 kB\nVmSize:\t 10 kB\n";
		linux::address_space(&limits("unlimited"), status).xpect_none();
		linux::address_space(&limits("40960"), status).xpect_eq(Some(30720));
	}

	/// A group's limit holds every group within it, so each above is read.
	#[crate::test]
	fn reads_every_group_above() {
		let folders = |groups: &str| {
			linux::MemoryGroup::holding(groups)
				.iter()
				.map(|group| group.folder().to_string_lossy().into_owned())
				.collect::<Vec<_>>()
		};
		folders("0::/user.slice/shell\n").xpect_eq(vec![
			"/sys/fs/cgroup/user.slice/shell".to_string(),
			"/sys/fs/cgroup/user.slice".to_string(),
			"/sys/fs/cgroup/".to_string(),
		]);
		folders("4:memory:/box\n1:cpu:/\n").xpect_eq(vec![
			"/sys/fs/cgroup/memory/box".to_string(),
			"/sys/fs/cgroup/memory/".to_string(),
		]);
	}

	#[crate::test]
	fn this_process_has_some_left() {
		memory_ext::free().unwrap().xpect_greater_than(0);
	}
}
