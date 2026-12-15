//! `permissions/list` and `permissions/revoke`: the permissions the user
//! authorized each package for collections of theirs outside its own space.
use beet::prelude::*;

/// Lists the permissions the user authorized packages
/// ([`Authorizations::list`]), one line per permission, the package then
/// the atproto permission string, as a permission prompt's Allow wrote
/// them. Read from the home this runtime designates ([`HomeTableStore`]):
///
/// ```sh
/// beet permissions/list
/// ```
#[action(route = "permissions/list")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PermissionsList(
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let authorizations = authorizations(&cx).await?.list().await?;
	if authorizations.is_empty() {
		return "no package is authorized\n".to_string().xok();
	}
	authorizations
		.iter()
		.flat_map(|authorization| {
			authorization.permissions.iter().map(move |permission| {
				format!("{} {permission}\n", authorization.package)
			})
		})
		.collect::<String>()
		.xok()
}

/// Revokes a package's permissions ([`Authorizations::revoke`]): one
/// collection's where `--collection` names it, otherwise every one, so the
/// package's next read or write of it is refused and prompts again:
///
/// ```sh
/// beet permissions/revoke @did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/shop --collection=org.beet.profile
/// ```
#[action(route = "permissions/revoke/*package")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn PermissionsRevoke(
	/// The collection whose permissions are revoked, every one the package
	/// holds when absent.
	#[param]
	collection: Option<Nsid>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let package = crate::commands::path_arg(&cx.input, "package", "package")?
		.xmap(|package| PackageAddress::parse(&package))
		.map_err(|err| HttpError::bad_request(err.to_string()))?;
	let revoked = authorizations(&cx)
		.await?
		.revoke(&package, collection.as_ref())
		.await?;
	match (revoked, &collection) {
		(true, Some(collection)) => {
			format!("revoked `{package}`'s permissions for `{collection}`\n")
				.xok()
		}
		(true, None) => {
			format!("revoked every permission of `{package}`\n").xok()
		}
		(false, Some(collection)) => Err(HttpError::bad_request(format!(
			"`{package}` holds no permission for `{collection}` to revoke, \
			 `beet permissions/list` lists them"
		))
		.into()),
		(false, None) => Err(HttpError::bad_request(format!(
			"`{package}` holds no permission to revoke, `beet \
			 permissions/list` lists them"
		))
		.into()),
	}
}

/// The authorizations in the home designated nearest the verb.
async fn authorizations(
	cx: &ActionContext<RequestParts>,
) -> Result<Authorizations> {
	cx.caller
		.with_state::<NearestTablesQuery<HomeTableStore>, _>(|entity, homes| {
			Authorizations::nearest(&homes, entity)
		})
		.await?
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::commands::compile::test::*;

	/// The verbs over a home authorizing a shop for the user's profile and
	/// public posts: listed, one collection revoked, then the rest, a revoke
	/// of nothing refused, and a runtime designating no home refused.
	#[beet::test]
	async fn lists_and_revokes_permissions() {
		let mut world = crate::commands::render_world();
		let home = TableStore::new(InMemoryTableStore::new());
		let shop = "@did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/shop";
		let profile = Permission::parse(
			"space:org.beet.space.home?collection=org.beet.profile&action=read&action=update",
		)
		.unwrap();
		let posts =
			Permission::parse("repo:app.bsky.feed.post?action=create").unwrap();
		Authorizations::new(home.clone())
			.authorize(&PackageAddress::parse(shop).unwrap(), &[
				profile.clone(),
				posts.clone(),
			])
			.await
			.unwrap();
		let host = world
			.spawn((home, HomeTableStore, Router, children![
				PermissionsList,
				PermissionsRevoke
			]))
			.id();
		run(&mut world, host, "permissions/list")
			.await
			.xpect_contains(&format!("{shop} {profile}\n"))
			.xpect_contains(&format!("{shop} {posts}\n"));

		run(
			&mut world,
			host,
			&format!("permissions/revoke {shop} --collection=org.beet.profile"),
		)
		.await
		.xpect_contains("permissions for `org.beet.profile`");
		run(&mut world, host, "permissions/list")
			.await
			.xpect_contains("app.bsky.feed.post")
			.xnot()
			.xpect_contains("org.beet.profile");
		let refused = call(
			&mut world,
			host,
			&format!("permissions/revoke {shop} --collection=org.beet.profile"),
		)
		.await;
		refused.status().xpect_eq(StatusCode::BAD_REQUEST);
		refused
			.text()
			.await
			.unwrap()
			.xpect_contains("no permission for `org.beet.profile` to revoke");

		run(&mut world, host, &format!("permissions/revoke {shop}"))
			.await
			.xpect_contains(&format!("revoked every permission of `{shop}`"));
		run(&mut world, host, "permissions/list")
			.await
			.xpect_contains("no package is authorized");

		// a runtime designating no home has no authorizations to read
		let homeless = world.spawn((Router, children![PermissionsList])).id();
		call(&mut world, homeless, "permissions/list")
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains("designates the user's home");
	}
}
