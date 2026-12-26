//! The assertion that every lexicon this stack declares resolves the way a
//! stranger resolves it.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// `<AtprotoLexiconProbe/>`: resolve every lexicon of each
/// `<AtprotoLexiconBlock/>` this stage publishes through DNS and its
/// publisher's public repo ([`LexiconResolver`]), asserting each names the
/// declared account and holds every def beet generates, as it generates it.
///
/// The check an apply and a publish cannot make: a `_lexicon` record that
/// is missing, names another account or sits at a parent domain resolves
/// nothing, and a lexicon published before its types changed is stale. Each
/// fails silently until a stranger reads a record. Read only and
/// unauthenticated, failing on the first lexicon that does not resolve.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn AtprotoLexiconProbe(
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let declared = cx
		.caller
		.with_world(AtprotoLexiconQuery::declared)
		.await??
		.into_iter()
		.filter(|lexicons| lexicons.owned)
		.collect::<Vec<_>>();
	if declared.is_empty() {
		bevybail!(
			"no lexicons are published by this stage, so the probe would \
			 assert nothing: declare an <AtprotoLexiconBlock/>, or run the \
			 probe from the stage its `stage` names"
		);
	}
	let resolver = LexiconResolver::default();
	let mut count = 0;
	for lexicons in &declared {
		for doc in lexicons.lexicons.docs() {
			let (did, resolved) =
				resolver.resolve(&doc.id).await.map_err(|err| {
					bevyhow!(
						"{err}: the record is missing, has not propagated, or \
						 the lexicons are not published yet (the publish step)"
					)
				})?;
			if did != lexicons.did {
				bevybail!(
					"`{}` resolves to {did}, not the declared {}: another \
					 record answers for `{}`",
					doc.id,
					lexicons.did,
					doc.id.lexicon_record()
				);
			}
			if !resolved.holds(doc) {
				bevybail!(
					"`{}` resolves to a lexicon other than the one beet \
					 generates: publish the lexicons again",
					doc.id
				);
			}
			info!("{} -> {did}", doc.id);
			count += 1;
		}
	}
	info!("atproto lexicon probe passed: {count} lexicon(s) resolve");
	Ok(Pass(cx.input))
}
