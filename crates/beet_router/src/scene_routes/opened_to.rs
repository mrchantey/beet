//! [`OpenedTo`], who may use what is the machine's own over a route.
use super::CallerAccessResolver;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Who may use a route handing its caller something of the runtime's machine,
/// ie a shell or a program with windows, which then answers that caller alone.
///
/// The person of the process ([`SoleUser`]) always may, and nobody else
/// unless granted, so what serves anyone else is refused by default.
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
#[reflect(Default)]
pub struct OpenedTo(Vec<Grantee>);

impl OpenedTo {
	/// Those `open` names in the words a collection grants a verb, comma
	/// separated: `signed-in`, `members`, `role:<name>`, `action:<path>` or
	/// `nobody`. `None` names nobody.
	///
	/// ## Errors
	/// Errors where one names no owner, ie `anyone`.
	pub fn parse(open: Option<&str>) -> Result<Self> {
		let grants = open
			.map(Grantee::parse_list)
			.transpose()?
			.unwrap_or_default();
		if let Some(grantee) = grants.iter().find(|grantee| {
			matches!(grantee, Grantee::Anyone | Grantee::Author)
		}) {
			bevybail!(
				"a route handing its caller something of the machine answers \
				 that caller alone, and `{grantee}` names none: write \
				 `signed-in`, `members` or a role"
			);
		}
		Self(grants).xok()
	}

	/// Whoever sends `request` to `route`, where it is theirs to use: who the
	/// exchange carries in its extensions ([`Caller`]), else the sole user,
	/// else anonymous.
	///
	/// ## Errors
	/// Errors with a `403` for anyone it is not opened to and for a request
	/// of another site's page ([`SameOrigin`]).
	pub async fn admit(
		&self,
		route: &AsyncEntity,
		request: &Request,
	) -> Result<Caller> {
		SameOrigin::check(request.parts())?;
		let caller = match request.extensions.get::<Caller>() {
			Some(caller) => caller.clone(),
			None => {
				route
					.world()
					.with_state::<SoleUser, _>(|user| match user.is_served() {
						true => Caller::Package,
						false => Caller::Anonymous,
					})
					.await
			}
		};
		let access = match self.0.iter().any(Grantee::needs_access) {
			true => {
				CallerAccessResolver::resolve(
					&CallerAccessResolver::space(route).await?,
					&caller,
				)
				.await?
			}
			false => CallerAccess::None,
		};
		let cx = GrantContext {
			caller: &caller,
			author: None,
			access: &access,
		};
		match caller == Caller::Package
			|| self.0.iter().any(|grantee| grantee.admits(&cx))
		{
			true => caller.xok(),
			false => Err(HttpError::new(
				StatusCode::FORBIDDEN,
				format!("{caller} may not use this"),
			)
			.into()),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;


	/// A shell opened to whoever asks would answer nobody.
	#[beet_core::test]
	fn refuses_an_ownerless_grant() {
		for open in ["anyone", "role:admin, author"] {
			OpenedTo::parse(Some(open))
				.unwrap_err()
				.to_string()
				.xpect_contains("names none");
		}
		OpenedTo::parse(None).unwrap().xpect_eq(OpenedTo::default());
	}
}
