//! The compile's check of the accounts a package's documents declare.
use super::*;
use crate::load::SceneSet;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;

impl PackageCompiler {
	/// Refuse an `<AtprotoAccount/>` of any of `documents` saying who it is
	/// neither or both ways, by an actor or by the [`AtprotoIdentity`] spread
	/// beside it, and one whose actor holds none, answering the authority of
	/// each account the entry declares: its handle reversed.
	///
	/// An actor among `warnings` as failing is refused too, though its last
	/// good version stands: an account is part of what a deploy publishes and
	/// a runtime signs in as, so an outdated one is never passed for current.
	/// An actor a document takes as a prop is known only as it is built, and
	/// checked there.
	pub(super) fn check_accounts(
		documents: &[Arc<CompiledDocument>],
		scenes: &SceneSet,
		entry: &FwdPath,
		warnings: &CompileWarnings,
	) -> Result<Vec<String>> {
		let account_def = DefId::of::<AtprotoAccount>();
		let mut authorities = Vec::new();
		for document in documents
			.iter()
			.filter(|document| document.types.contains(&account_def))
		{
			let body =
				MediaType::Postcard.deserialize::<SceneBody>(&document.blob)?;
			for (key, entity) in &body.entities {
				let Ok(account) = entity.get(account_def.as_str()) else {
					continue;
				};
				let place = document.position(key);
				let actor =
					account.get("actor").filter(|actor| !actor.is_null());
				let spread = entity
					.contains_typed::<AtprotoIdentity>()
					.then(|| entity.get_typed::<AtprotoIdentity>())
					.transpose()?;
				let identity = match (actor, spread) {
					(None, None) => bevybail!(
						"{place}: an `<AtprotoAccount/>` says nobody: name \
						 the document of its `actor`, or spread its \
						 `AtprotoIdentity`"
					),
					(Some(_), Some(_)) => bevybail!(
						"{place}: an `<AtprotoAccount/>` says who it is \
						 twice, by its `actor` and by an `AtprotoIdentity` \
						 beside it: keep one"
					),
					(None, Some(identity)) => identity,
					(Some(actor), None) => {
						let Ok(actor) = actor.as_str() else {
							continue;
						};
						let actor =
							DocPath::parse(actor)?.resolve(&document.path)?;
						if let Some((reason, _)) =
							warnings.failed_document(&actor)
						{
							bevybail!(
								"{place}: an account names the actor \
								 `{actor}`, which does not compile: {reason}"
							);
						}
						scenes.meta::<AtprotoIdentity>(&actor)?.ok_or_else(
							|| {
								bevyhow!(
									"{place}: an account names the actor \
									 `{actor}`, whose frontmatter holds no \
									 `[AtprotoIdentity]`"
								)
							},
						)?
					}
				};
				if document.path == *entry {
					authorities.push(identity.authority());
				}
			}
		}
		authorities.xok()
	}
}

#[cfg(all(test, feature = "bsx", feature = "markdown"))]
mod test {
	use super::package_compiler::test::*;
	use super::*;

	const ACTOR: &str = "+++\n[AtprotoIdentity]\nhandle = \
	                     \"beetmania.beet.org\"\ndid = \
	                     \"did:plc:7bxw2ljdoqcny4rio7oiqsru\"\n+++\n";
	const SPREAD: &str = r#"{AtprotoIdentity{handle:"beetmania.beet.org", did:"did:plc:7bxw2ljdoqcny4rio7oiqsru"}}"#;

	/// An account written as `account`, beside the actor document `actor`, is
	/// refused for `reason` in the entry and beneath it alike.
	async fn refuses(account: &str, actor: &str, reason: &str) {
		let account = format!("<main>{account}</main>");
		for files in [vec![("todos/main.bsx", account.as_str())], vec![
			("todos/main.bsx", r#"<Instance document="Social.bsx"/>"#),
			("todos/Social.bsx", account.as_str()),
		]] {
			compile_err(
				&[files, vec![("todos/actors/beetmania.md", actor)]].concat(),
			)
			.await
			.xpect_contains(reason);
		}
	}

	#[beet_core::test]
	async fn refuses_an_account_that_is_nobodys() {
		refuses(
			r#"<AtprotoAccount secret="SESSION"/>"#,
			ACTOR,
			"says nobody",
		)
		.await;
	}

	#[beet_core::test]
	async fn refuses_an_account_said_twice() {
		refuses(
			&format!(
				r#"<AtprotoAccount actor="actors/beetmania.md" {SPREAD}/>"#
			),
			ACTOR,
			"twice",
		)
		.await;
	}

	#[beet_core::test]
	async fn refuses_an_actor_with_no_account() {
		refuses(
			r#"<AtprotoAccount actor="actors/beetmania.md"/>"#,
			"# Beetmania",
			"holds no `[AtprotoIdentity]`",
		)
		.await;
	}

	/// An actor that does not compile is refused with its own reason, though
	/// the version before it stands in for its page.
	#[beet_core::test]
	async fn refuses_an_actor_that_does_not_compile() {
		let account = r#"<AtprotoAccount actor="actors/beetmania.md"/>"#;
		let broken = ACTOR.replace("did = ", "did ");
		refuses(account, &broken, "does not compile").await;
		let source = source(&[
			("todos/main.bsx", account),
			("todos/actors/beetmania.md", ACTOR),
		])
		.await;
		compile(&source).await.unwrap();
		source
			.insert(&fwd_path!("todos/actors/beetmania.md"), broken)
			.await
			.unwrap();
		compile(&source)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("does not compile");
	}
}
