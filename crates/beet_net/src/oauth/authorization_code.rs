use crate::prelude::*;
use beet_core::prelude::*;

/// What an authorization redirect answered: the code to redeem, and the
/// issuer that answered where the server names it (RFC 9207), which a client
/// compares against the server it asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizationCode {
	/// The code the token request redeems.
	pub code: SmolStr,
	/// The redirect's `iss`, `None` when the server sent none.
	pub issuer: Option<SmolStr>,
}

impl AuthorizationCode {
	/// The code the redirect `url` carries, ie one the operator pasted from
	/// the browser's address bar, its state checked against `state`.
	pub fn from_redirect(url: &str, state: &OAuthState) -> Result<Self> {
		let request = Request::get(url.trim());
		AuthorizationAnswer::read(|name| {
			request.get_param(name).map(SmolStr::new)
		})
		.into_code(state)
	}
}

/// The parameters an authorization redirect carries, read before they are
/// checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuthorizationAnswer {
	pub code: Option<SmolStr>,
	pub state: Option<SmolStr>,
	pub error: Option<SmolStr>,
	pub issuer: Option<SmolStr>,
}

impl AuthorizationAnswer {
	/// The answer `param` reads from a redirect's query.
	pub fn read(param: impl Fn(&str) -> Option<SmolStr>) -> Self {
		Self {
			code: param("code"),
			state: param("state"),
			error: param("error"),
			issuer: param("iss"),
		}
	}

	/// The code, once the state checks and the server refused nothing.
	pub fn into_code(self, state: &OAuthState) -> Result<AuthorizationCode> {
		if let Some(error) = self.error {
			bevybail!("the sign in was refused: {error}");
		}
		state.check(self.state.as_deref())?;
		AuthorizationCode {
			code: self.code.ok_or_else(|| {
				bevyhow!("the redirect carried no authorization code")
			})?,
			issuer: self.issuer,
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A pasted redirect yields its code and issuer once its state checks.
	#[beet_core::test]
	fn reads_a_pasted_redirect() {
		let state = OAuthState::new().unwrap();
		let url = format!(
			"https://beet.example/oauth/callback?code=abc&state={}&iss=https%3A%2F%2Fpds.example",
			state.as_str()
		);
		let code = AuthorizationCode::from_redirect(&url, &state).unwrap();
		code.code.as_str().xpect_eq("abc");
		code.issuer.as_deref().xpect_eq(Some("https://pds.example"));
		AuthorizationCode::from_redirect(
			"https://beet.example/oauth/callback?code=abc&state=forged",
			&state,
		)
		.unwrap_err();
		AuthorizationCode::from_redirect(
			&format!(
				"https://beet.example/oauth/callback?error=access_denied&state={}",
				state.as_str()
			),
			&state,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("access_denied");
	}
}
