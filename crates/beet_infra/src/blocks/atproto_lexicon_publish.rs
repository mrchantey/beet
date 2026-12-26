//! `<AtprotoLexiconPublish/>`: beet's lexicons converged into their
//! publisher's public repo.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Converge every `<AtprotoLexiconBlock/>`'s lexicons in this stack into its
/// publisher's public repo, one `com.atproto.lexicon.schema` record per
/// lexicon at its id, so a stranger reading a record resolves its `$type`.
/// Each line is the converge's, `created`, `updated` or `unchanged`, so a
/// second run is `unchanged` throughout.
///
/// ```html
/// <Route path="publish" {ExchangeSequence}>
/// 	<AtprotoLexiconPublish/>
/// </Route>
/// ```
///
/// A lexicon under the block's authority that beet no longer generates is
/// an orphan, reported, and deleted under `--prune-lexicons`, as is a def of
/// one it still does, kept until then; a lexicon of any other authority in
/// the same repo is never touched. The records are the publisher's whatever
/// the stage, so every stage publishes them, where only the owning stage
/// publishes the `_lexicon` DNS records.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn AtprotoLexiconPublish(
	/// Run against a dry repo, writing nothing: each line says what a run
	/// would do, ie `would create`.
	#[param]
	dry_run: bool,
	/// Delete the lexicons under each block's authority that beet no longer
	/// generates, rather than only reporting them, and their defs.
	#[param]
	prune_lexicons: bool,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let ActionContext { caller, mut input } = cx;
	let declared = caller.with_world(AtprotoLexiconQuery::declared).await??;
	if declared.is_empty() {
		bevybail!(
			"no lexicons are declared in this stack, so the publish would \
			 write nothing: declare an <AtprotoLexiconBlock/> naming their \
			 publisher"
		);
	}
	for lexicons in declared {
		let pds =
			DryRunRepos::resolve(&mut input, lexicons.pds.clone(), dry_run);
		for line in lexicons
			.publish(&pds, prune_lexicons)
			.await?
			.to_string()
			.lines()
		{
			info!("{line}");
		}
	}
	Ok(Pass(input))
}

impl DeclaredLexicons {
	/// Converge the lexicons into `pds`, answering what it did: each at its
	/// id, scoped to this authority, its orphans deleted under `prune`, as is
	/// each def beet no longer generates of a lexicon it does.
	pub async fn publish(
		&self,
		pds: &Pds,
		prune: bool,
	) -> Result<ConvergeReport> {
		let mut lexicons = self.lexicons.clone();
		if !prune {
			let ids = lexicons
				.docs()
				.map(|doc| Rkey::parse(doc.id.as_str()))
				.collect::<Result<Vec<_>>>()?;
			for id in ids {
				let published = pds.get::<LexiconDoc>(&id).await?;
				lexicons.keep_defs(published.map(|entry| entry.value));
			}
		}
		let wanted = lexicons
			.docs()
			.map(LexiconDoc::rkeyed)
			.collect::<Result<Vec<_>>>()?;
		let prefix = format!("{}.", self.authority);
		pds.converge(
			wanted,
			&Converge::default().with_prune(prune).with_scope(
				move |doc: &LexiconDoc| doc.id.as_str().starts_with(&prefix),
			),
		)
		.await
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	fn rehearsal(pds: Pds) -> DeclaredLexicons {
		DeclaredLexicons {
			lexicons: LexiconSet::beet(
				"beetmania.beet.org",
				AnalyticsStore::collections(),
			)
			.unwrap(),
			authority: "org.beet.beetmania".into(),
			did: pds.did().clone(),
			pds,
			owned: true,
		}
	}

	/// The lexicons publish once and a second run writes nothing, a dry run
	/// reads as a run would and writes nothing, and a stranger's lexicon in
	/// the same repo is never an orphan.
	#[beet_core::test]
	async fn publishes_twice_unchanged() {
		let pds = Pds::temp();
		let stranger = LexiconDoc::new(nsid!("com.example.note"));
		pds.put(&stranger.rkeyed().unwrap()).await.unwrap();
		let lexicons = rehearsal(pds.clone());
		let count = lexicons.lexicons.docs().count();

		let dry = lexicons.publish(&pds.dry(), false).await.unwrap();
		dry.created.len().xpect_eq(count);
		dry.to_string().xpect_contains("would create");
		pds.list::<LexiconDoc>().await.unwrap().len().xpect_eq(1);

		let first = lexicons.publish(&pds, false).await.unwrap();
		first.created.len().xpect_eq(count);
		first.orphans.xpect_empty();
		let second = lexicons.publish(&pds, false).await.unwrap();
		second.is_noop().xpect_true();
		second.unchanged.len().xpect_eq(count);
		// each published at its id, read back as it was generated
		let doc = lexicons.lexicons.get("org.beet.beetmania.scene").unwrap();
		pds.get::<LexiconDoc>(&doc.rkeyed().unwrap().rkey().clone())
			.await
			.unwrap()
			.unwrap()
			.value
			.xpect_eq(doc.clone());
	}

	/// A repo holding a record no lexicon reads, under an id beet does not
	/// generate, is published to beside it.
	#[beet_core::test]
	async fn publishes_beside_an_unreadable_lexicon() {
		let pds = Pds::temp();
		pds.put_record(
			&LexiconDoc::COLLECTION,
			Rkeyed::new(
				Rkey::parse("com.example.newer").unwrap(),
				AtprotoValue::from_serde(&value!({
					"$type": "com.atproto.lexicon.schema",
					"lexicon": 1,
					"id": "com.example.newer",
					"defs": { "main": { "type": "hologram" } }
				}))
				.unwrap(),
			),
		)
		.await
		.unwrap();
		pds.list::<LexiconDoc>().await.unwrap_err();
		let lexicons = rehearsal(pds.clone());
		lexicons
			.publish(&pds, false)
			.await
			.unwrap()
			.created
			.len()
			.xpect_eq(lexicons.lexicons.docs().count());
	}

	/// A lexicon under the authority that beet no longer generates is an
	/// orphan, deleted only under `prune`, as is a def of one it does.
	#[beet_core::test]
	async fn prunes_a_lexicon_beet_no_longer_generates() {
		let pds = Pds::temp();
		let stale = LexiconDoc::new(nsid!("org.beet.beetmania.retired"));
		pds.put(&stale.rkeyed().unwrap()).await.unwrap();
		let lexicons = rehearsal(pds.clone());
		let mut core = lexicons
			.lexicons
			.get("org.beet.beetmania.core")
			.unwrap()
			.clone();
		core.defs
			.insert("retired".into(), LexiconSchema::unknown(""));
		pds.put(&core.rkeyed().unwrap()).await.unwrap();
		let keeps_def = async || {
			pds.get::<LexiconDoc>(core.rkeyed().unwrap().rkey())
				.await
				.unwrap()
				.unwrap()
				.value
				.defs
				.contains_key("retired")
		};
		lexicons
			.publish(&pds, false)
			.await
			.unwrap()
			.orphans
			.len()
			.xpect_eq(1);
		keeps_def().await.xpect_true();
		lexicons
			.publish(&pds, true)
			.await
			.unwrap()
			.removed
			.len()
			.xpect_eq(1);
		keeps_def().await.xpect_false();
		pds.list::<LexiconDoc>()
			.await
			.unwrap()
			.len()
			.xpect_eq(lexicons.lexicons.docs().count());
	}
}
