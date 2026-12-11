//! `secrets/rm`: one record removed, its group re-sealed.

use super::DocumentParams;
use crate::prelude::*;
use beet_core::prelude::*;

/// Remove one record from a document and re-seal its group. The old
/// ciphertext lives on in git history, so a removed secret its readers should
/// no longer hold is rolled at its source as well.
///
/// ```sh
/// beet secrets/rm OPENAI_API_KEY
/// beet secrets/rm dkim-example-com --document=mail-prod
/// ```
#[action(route = "rm/:name")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn SecretsRm(
	/// The record, ie `OPENAI_API_KEY`.
	#[param]
	name: String,
	document: Params<DocumentParams>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let handle = document.resolve(&cx.caller).await?;
	let mut document = handle.read().await?;
	let (group, _) = document.remove(&AgeIdentityFile::require()?, &name)?;
	handle.write(&document).await?;
	Response::ok_text(format!(
		"removed `{name}` from group `{group}` of {} ({} record(s) remain)\n",
		handle.describe(),
		document.record_count()
	))
	.xok()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::vault::test_support::VerbWorld;
	use beet_core::prelude::*;

	#[beet_core::test]
	async fn removes_a_record() {
		let mut fixture = VerbWorld::new();
		fixture.set("A", "1", default()).await;
		fixture.set("B", "2", default()).await;
		fixture
			.call_str(SecretsRm, Request::get("/").with_capture("name", "A"))
			.await
			.unwrap()
			.xpect_contains("removed `A` from group `default`")
			.xpect_contains("1 record(s) remain");
		let document = fixture.document().await;
		document.contains("A").xpect_false();
		document
			.open(&fixture.identities())
			.unwrap()
			.get("B")
			.unwrap()
			.value
			.expose()
			.xpect_eq("2");
		fixture
			.call(SecretsRm, Request::get("/").with_capture("name", "A"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no record `A`");
	}
}
