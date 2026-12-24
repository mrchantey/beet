//! The package path against the test org's own PDS, Bluesky's hosted one:
//! the example compiled into the org's space, released, published as its
//! home and booted three ways, and a dependent refusing a release rewritten
//! there. Ignored by default, since they write to the test org: `just
//! test-atproto-live` opts in, and each returns early where this machine
//! holds no test org session (`XrpcPds::test_org`). Every case converges, so
//! a second run writes nothing.
use beet::prelude::*;

/// The example compiled into the test org's space for `beetmania`, a second
/// compile writing nothing, released at its next version and published as
/// the org's home, a second publish unchanged, then booted by the launch's
/// one loader three ways: from the space with the org's credential,
/// anonymously from the public repo's latest release, and through
/// `--package=at://<did>/beetmania`.
#[ignore = "live: writes to the test org"]
#[beet::test(timeout_ms = 1_200_000)]
async fn rehearses_the_package_path() {
	let Some(org) = XrpcPds::test_org() else {
		return;
	};
	let dir = AbsPath::new_workspace_rel("examples/beetmania").unwrap();
	let source = BlobStore::new(FsStore::new(dir));
	let compiler = compiler(&org);
	let parsers = DocParsers::of(&mut crate::commands::render_world());
	let entry = PackageCompiler::entry_in(
		&parsers,
		&source,
		&FwdPath::new(".").unwrap(),
	)
	.await
	.unwrap();
	let (root, entry) = PackageCompiler::package_root(&source, &entry);
	compiler.compile(&root, &entry).await.unwrap();
	let compiled = compiler.compile(&root, &entry).await.unwrap();
	compiled
		.to_string()
		.xpect_contains("0 written")
		.xpect_contains("0 blobs uploaded");
	let releaser = PackageReleaser::new(org.clone())
		.with_directory(PdsDirectory::network_or_offline());
	let released = releaser.release(&compiled.package_record).await.unwrap();
	releaser.publish(&released.record, true).await.unwrap();
	releaser
		.publish(&released.record, true)
		.await
		.unwrap()
		.is_noop()
		.xpect_true();
	let (name, main) = PackageVariant::parse("beetmania#main").unwrap();
	let anonymous = Pds::new(XrpcPds::new(org.did().clone())).public().unwrap();
	let uri =
		StoreUri::parse(&format!("at://{}/beetmania", org.did())).unwrap();
	for resolved in [
		ResolvedEntry::records(PdsStore::new(
			org.package_space(name.as_str()).unwrap(),
			name.clone(),
			main,
		)),
		ResolvedEntry::records(PdsStore::new(
			anonymous,
			name.clone(),
			PackageVariant::Latest,
		)),
		entry_build::resolve_entry(Some(&uri), None, None)
			.await
			.unwrap(),
	] {
		boots(resolved).await;
	}
}

/// A dependent pinning the test org's `widgets@=1.0.0` refuses that release
/// once `1.1.0`'s body is written over it on the PDS, naming both cids, and
/// the release is put back as it was, its cid the original's.
#[ignore = "live: writes to the test org"]
#[beet::test(timeout_ms = 600_000)]
async fn a_pinned_dependent_refuses_a_rewritten_release() {
	let Some(org) = XrpcPds::test_org() else {
		return;
	};
	for version in ["1.0.0", "1.1.0"] {
		publish_widgets(&org, version).await;
	}
	let public = org.public().unwrap();
	let release =
		|version: &str| Rkey::parse(&format!("widgets:{version}")).unwrap();
	let original = public
		.get_record(&ReleaseRecord::COLLECTION, &release("1.0.0"))
		.await
		.unwrap()
		.unwrap();
	let other = public
		.get_record(&ReleaseRecord::COLLECTION, &release("1.1.0"))
		.await
		.unwrap()
		.unwrap();
	// a dependent in a local repo, reading the org through the network
	let dependent = Pds::new(EmulatorPds::new(
		Did::parse("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
		BlobStore::temp(),
	));
	let source = sources(&[(
		"todos/main.bsx",
		&format!(
			r#"<Package name="todos" version="1.0.0"><Dependency package="@{}/widgets@=1.0.0"/></Package>
<p/>"#,
			XrpcPds::TEST_ORG_HANDLE
		),
	)])
	.await;
	let compile = async || {
		compiler(&dependent)
			.compile(&source, &fwd_path!("todos/main.bsx"))
			.await
	};
	compile().await.unwrap();
	let rewritten = public
		.put_record(
			&ReleaseRecord::COLLECTION,
			Rkeyed::new(release("1.0.0"), other.value),
		)
		.await
		.unwrap();
	let refused = compile().await;
	// put back before any assertion, so a failure leaves the org as it was
	let restored = public
		.put_record(
			&ReleaseRecord::COLLECTION,
			Rkeyed::new(release("1.0.0"), original.value),
		)
		.await
		.unwrap();
	restored.cid.xpect_eq(original.cid.clone());
	refused
		.unwrap_err()
		.to_string()
		.xpect_contains("rewritten since it was pinned")
		.xpect_contains(original.cid.as_str())
		.xpect_contains(rewritten.cid.as_str());
}

/// A compiler into `pds`, reading other accounts through the network as a
/// launch does, with the parsers the binary registers.
fn compiler(pds: &Pds) -> PackageCompiler {
	let mut world = crate::commands::render_world();
	PackageCompiler::new(DocParsers::of(&mut world), pds.clone())
		.with_directory(PdsDirectory::network_or_offline())
		.with_registration(CrateRegistration::primary(&mut world))
}

/// `files` in a store of their own.
async fn sources(files: &[(&str, &str)]) -> BlobStore {
	let store = BlobStore::temp();
	for (path, text) in files {
		store
			.insert(&FwdPath::new(path).unwrap(), text.to_string())
			.await
			.unwrap();
	}
	store
}

/// A package `widgets` at `version`, a card it exports, compiled into the
/// test org, released and published, left alone where it already is: a
/// release behind the newest is never made again.
async fn publish_widgets(org: &Pds, version: &str) {
	if org
		.public()
		.unwrap()
		.get_record(
			&ReleaseRecord::COLLECTION,
			&Rkey::parse(&format!("widgets:{version}")).unwrap(),
		)
		.await
		.unwrap()
		.is_some()
	{
		return;
	}
	let source = sources(&[
		(
			"widgets/main.bsx",
			&format!(
				r#"<Package name="widgets" version="{version}"><Export path="ui/Card.bsx"/></Package>"#
			),
		),
		("widgets/ui/Card.bsx", &format!("<section>widgets v{version}</section>")),
	])
	.await;
	let compiled = compiler(org)
		.compile(&source, &fwd_path!("widgets/main.bsx"))
		.await
		.unwrap();
	let releaser = PackageReleaser::new(org.clone())
		.with_directory(PdsDirectory::network_or_offline());
	let released = releaser.release(&compiled.package_record).await.unwrap();
	releaser.publish(&released.record, false).await.unwrap();
}

/// Boot `resolved` as a launch does, its entry building with no error and
/// its files read through its records.
async fn boots(resolved: ResolvedEntry) {
	resolved.package_store.id().xpect_eq(PdsStore::ID);
	let mut world = crate::commands::render_world();
	let launched = resolved.clone();
	let root = world
		.run_async_local_then(async move |world| {
			entry_build::load_launch(
				&world,
				&launched,
				BlobCache::new(BlobStore::temp()),
				false,
			)
			.await
		})
		.await
		.unwrap();
	TemplatePending::settle_owned(&mut world).await;
	world.get::<TemplateError>(root).xpect_none();
	resolved
		.package_store
		.get(&fwd_path!("main.bsx"))
		.await
		.unwrap()
		.is_empty()
		.xpect_false();
}
