//! A file's size is no bound on the memory moving it takes: every allocation
//! is counted while a file is indexed, compiled, pulled, copied, uploaded and
//! served, and a file three times larger must take no more.
//!
//! A binary of its own, since it counts a whole process.
beet_core::test_main!();

// the server it moves a file through is a native one
#[cfg(not(target_arch = "wasm32"))]
mod test {
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use beet_scene::prelude::*;
	use beet_ui::prelude::*;
	use std::alloc::GlobalAlloc;
	use std::alloc::Layout;
	use std::alloc::System;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering::Relaxed;

	const MIB: usize = 1024 * 1024;

	/// The system's allocator, counting the bytes it holds.
	struct CountingAllocator {
		/// How many bytes are held.
		live: AtomicUsize,
		/// The most held at once since [`CountingAllocator::measure`] began.
		peak: AtomicUsize,
	}

	#[global_allocator]
	static ALLOCATOR: CountingAllocator = CountingAllocator {
		live: AtomicUsize::new(0),
		peak: AtomicUsize::new(0),
	};

	impl CountingAllocator {
		/// What `work` answers, and the most bytes held at once while it ran over
		/// what was held as it began.
		async fn measure<Out>(
			&self,
			work: impl Future<Output = Result<Out>>,
		) -> Result<(Out, usize)> {
			let before = self.live.load(Relaxed);
			self.peak.store(before, Relaxed);
			let out = work.await?;
			(out, self.peak.load(Relaxed).saturating_sub(before)).xok()
		}

		fn grew(&self, size: usize) {
			let live = self.live.fetch_add(size, Relaxed) + size;
			self.peak.fetch_max(live, Relaxed);
		}
	}

	// Safety: every call is the system allocator's own, its size counted.
	unsafe impl GlobalAlloc for CountingAllocator {
		unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
			self.grew(layout.size());
			unsafe { System.alloc(layout) }
		}

		unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
			self.grew(layout.size());
			unsafe { System.alloc_zeroed(layout) }
		}

		unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
			self.live.fetch_sub(layout.size(), Relaxed);
			unsafe { System.dealloc(pointer, layout) }
		}

		unsafe fn realloc(
			&self,
			pointer: *mut u8,
			layout: Layout,
			size: usize,
		) -> *mut u8 {
			self.live.fetch_sub(layout.size(), Relaxed);
			self.grew(size);
			unsafe { System.realloc(pointer, layout, size) }
		}
	}

	/// A writable mount over `store` on a port of its own, its url.
	fn serve(store: BlobStore) -> String {
		let (mut server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_mini_on);
		server.canonical = false;
		let url = server.local_url();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), RouterPlugin))
				.spawn((server, on_spawn, store, children![(
					Router::default(),
					children![
						ServeBlobs {
							prefix: "files".into(),
							cache: default(),
							write: true,
						}
						.into_snippet_bundle()
					]
				)]))
				.run();
		});
		format!("{url}/files")
	}

	/// The most memory each operation held over a file of `size` bytes.
	async fn peaks(size: usize) -> Result<Vec<(&'static str, usize)>> {
		let mut peaks = Vec::new();
		let folder = TempDir::new()?;
		let root = BlobStore::new(FsStore::new(folder.path().clone()));
		let film = fwd_path!("assets/film.bin");
		root.insert(&fwd_path!("main.bsx"), "<Entity/>").await?;
		fs_ext::create_dir_all(folder.path().join("assets"))?;
		// sparse, so writing it takes neither memory nor disk
		std::fs::File::create(folder.path().join(film.as_str()))?
			.set_len(size as u64)?;

		// 1. described, as a file is indexed
		let (stat, peak) = ALLOCATOR.measure(root.stat(&film)).await?;
		stat.unwrap().size.xpect_eq(size as u64);
		peaks.push(("index", peak));
		// what holding it whole counts as, so a bound below is known to bind
		let (_, peak) = ALLOCATOR.measure(root.get(&film)).await?;
		peak.xpect_greater_or_equal_to(size);

		// 2. compiled into a space, then pulled out of it as onto a device that
		// has neither the file nor a sync to say it had
		let world = (AsyncPlugin, BsxDefaultsPlugin, RouterPlugin).into_world();
		let parsers = DocParsers::of(&world);
		let pds = PackageLoader::writable_pds(&root)?;
		let compiler = PackageCompiler::new(parsers, pds.clone());
		let entry = fwd_path!("main.bsx");
		let (compiled, peak) =
			ALLOCATOR.measure(compiler.compile(&root, &entry)).await?;
		peaks.push(("compile", peak));
		let space = pds.package_space(compiled.package.name.as_str())?;
		root.remove(&film).await?;
		root.remove_folder(&FwdPath::new(SourceSync::FOLDER)?)
			.await?;
		let (sync, _) = compiler.sync(&root, &entry).await?;
		let ((), peak) = ALLOCATOR
			.measure(async { sync.pull(&space).await?.xmap(drop).xok() })
			.await?;
		root.size(&film).await?.xpect_eq(Some(size as u64));
		peaks.push(("pull", peak));

		// 3. copied between stores
		let copies = TempDir::new()?;
		let copies = BlobStore::new(FsStore::new(copies.path().clone()));
		let source = BlobSource::open(&root, &film).await?;
		let ((), peak) =
			ALLOCATOR.measure(copies.insert_from(&film, source)).await?;
		peaks.push(("copy", peak));

		// 4. up through a server, and down again, both ends counted
		let served = TempDir::new()?;
		let served = BlobStore::new(FsStore::new(served.path().clone()));
		let mount = BlobStore::new(HttpStore::new(serve(served.clone())));
		let source = BlobSource::open(&root, &film).await?;
		let ((), peak) =
			ALLOCATOR.measure(mount.insert_from(&film, source)).await?;
		served.size(&film).await?.xpect_eq(Some(size as u64));
		peaks.push(("upload", peak));
		let source = BlobSource::open(&mount, &film).await?;
		let ((), peak) = ALLOCATOR
			.measure(copies.insert_from(&fwd_path!("served.bin"), source))
			.await?;
		peaks.push(("serve", peak));
		peaks.xok()
	}

	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_larger_file_takes_no_more_memory() {
		const SMALL: usize = 32 * MIB;
		const LARGE: usize = 96 * MIB;
		let small = peaks(SMALL).await.unwrap();
		let large = peaks(LARGE).await.unwrap();
		for ((name, small), (_, large)) in small.into_iter().zip(large) {
			// a part more or less in flight, never the file
			if large > small + BlobSource::PART_SIZE as usize {
				panic!(
					"{name} held {} MiB over a file of {} MiB, and {} MiB over \
					 one of {} MiB",
					small / MIB,
					SMALL / MIB,
					large / MIB,
					LARGE / MIB,
				);
			}
		}
	}
}
