use crate::commands::AccountParams;
use crate::commands::CompileRun;
use beet::prelude::*;

/// Says a package went to another account, a person's to a group ie, once it
/// is released there ([`MovedRecord`]): a runtime opening the old address
/// opens the new one, a dependent compiled again takes its releases from
/// there, and each user is asked before what they saved for it goes with it.
/// Written in the package's space, and in the public repo where it was
/// published. Every release stays where it is, readable, and `--to` its own
/// address says it came back:
///
/// ```sh
/// beet move site --account=ada.example --to=@garden.example/site
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn MovePackage(
	/// The package, a path in the package store: its entry document, or the
	/// folder holding one.
	#[param(path, rest)]
	package: FwdPath,
	/// Where the package is now, `@<account>/<name>`, by handle or did.
	#[param]
	to: PackageAddress,
	/// Report what would be written, writing nothing.
	#[param]
	dry_run: bool,
	/// Whose package it was.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run =
		CompileRun::of_account(&cx, &package, &account, None, dry_run).await?;
	let space = run.package_space().await?;
	let (sync, _) = run.compiler.sync(&run.root, &run.entry).await?;
	let name = sync.branch().package.clone();
	let resolver = run.compiler.resolver();
	let Some(there) = to.parts().name.filter(|_| to == to.unpinned()) else {
		bevybail!(
			"`{to}` is where the whole package went, `@<account>/{name}`, \
			 never a version or branch of it"
		);
	};
	// by did, so a handle let go of is nobody's to take the package with
	let did = resolver.did(&to).await?;
	let moved =
		MovedRecord::new(PackageAddress::parse(&format!("@{did}/{there}"))?)?;

	let here = PackageAddress::parse(&format!("@{}/{name}", run.pds.did()))?;
	if moved.package != here {
		resolver.resolve(&moved.package).await.map_err(|err| {
			bevyhow!(
				"`{here}` has nowhere to go until a release of `{}` reads \
				 there, `beet publish --account`: {err}",
				moved.package
			)
		})?;
	}

	let public = run.pds.public()?;
	let latest = PackageVariant::Latest.rkey(&name);
	let is_published = public
		.get_record(&ReleaseRecord::COLLECTION, &latest)
		.await?
		.is_some();
	let mut lines = String::new();
	for pds in [Some(space), is_published.then_some(public)]
		.into_iter()
		.flatten()
	{
		let rkey = MovedRecord::rkey(&name);
		let uri = pds.uri(&MovedRecord::COLLECTION, &rkey);
		let verb = match pds.get::<MovedRecord>(&rkey).await? {
			Some(held) if held.value.package == moved.package => {
				ConvergeVerb::Unchanged
			}
			Some(_) => ConvergeVerb::Updated,
			None => ConvergeVerb::Created,
		};
		if verb != ConvergeVerb::Unchanged {
			pds.put(&Rkeyed::new(rkey, moved.clone())).await?;
		}
		lines.push_str(&verb.line(dry_run, uri));
		lines.push('\n');
	}
	format!("{here} is at {}\n{lines}", moved.package).xok()
}

#[cfg(test)]
mod test {
	use crate::commands::compile::test::*;
	use beet::prelude::*;

	/// A package goes nowhere until it is released there, and is then found
	/// there from its old address, a second run writing nothing, until it
	/// comes back.
	#[beet::test]
	async fn moves_a_package_once_it_is_released_there() {
		let dir = TempDir::new().unwrap();
		let publish = async |name: &str| {
			fs_ext::write(
				dir.path().join("main.bsx"),
				format!(r#"<Package name="{name}" version="1.0.0"/><p>hi</p>"#),
			)
			.unwrap();
			let (mut world, host) = package_world(dir.path());
			run(&mut world, host, "publish .").await;
			(world, host)
		};
		const THERE: &str = "move . --to=@did:web:localhost/garden";
		let (mut world, host) = publish("site").await;
		call(&mut world, host, THERE)
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("has nowhere to go until a release of");
		drop(world);
		drop(publish("garden").await);

		let (mut world, host) = publish("site").await;
		run(&mut world, host, &format!("{THERE} --dry-run"))
			.await
			.xpect_contains("would create");
		// in its space and in the public repo it was published to
		run(&mut world, host, THERE)
			.await
			.xpect_starts_with(
				"@did:web:localhost/site is at @did:web:localhost/garden\n",
			)
			.matches("created")
			.count()
			.xpect_eq(2);
		run(&mut world, host, THERE)
			.await
			.matches("unchanged")
			.count()
			.xpect_eq(2);
		run(&mut world, host, "move . --to=@did:web:localhost/site")
			.await
			.matches("updated")
			.count()
			.xpect_eq(2);
		call(&mut world, host, &format!("{THERE}@1.0.0"))
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("never a version or branch");
	}
}
