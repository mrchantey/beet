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
	/// What else the redirect carried, ie QuickBooks' `realmId`, the company
	/// the person chose.
	pub params: BTreeMap<SmolStr, SmolStr>,
}

impl AuthorizationCode {
	/// The code the redirect `url` carries, ie one the operator pasted from
	/// the browser's address bar, its state checked against `state`.
	pub fn from_redirect(url: &str, state: &OAuthState) -> Result<Self> {
		AuthorizationAnswer::of_redirect(url).into_code(state)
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
	pub params: BTreeMap<SmolStr, SmolStr>,
}

impl AuthorizationAnswer {
	/// The answer the redirect `url` carries, in its fragment where the
	/// server answered there (`response_mode=fragment`), else its query.
	pub fn of_redirect(url: &str) -> Self {
		let url = url.trim();
		url.split_once('#')
			.map(|(_, fragment)| {
				Self::read(Url::from(format!("/?{fragment}")).params())
			})
			.filter(|answer| answer.state.is_some())
			.unwrap_or_else(|| Self::read(Url::from(url).params()))
	}

	/// The answer a redirect's query carries.
	pub fn read(params: &RequestParams) -> Self {
		let mut params = params
			.keys()
			.into_iter()
			.filter_map(|key| {
				(key.clone(), SmolStr::new(params.get(key)?)).xsome()
			})
			.collect::<BTreeMap<_, _>>();
		Self {
			code: params.remove("code"),
			state: params.remove("state"),
			error: params.remove("error"),
			issuer: params.remove("iss"),
			params,
		}
	}

	/// The code, once the state checks and the server refused nothing.
	pub fn into_code(self, state: &OAuthState) -> Result<AuthorizationCode> {
		if let Some(error) = self.error {
			match self.params.get("error_description") {
				Some(why) => {
					bevybail!("the sign in was refused: {error}, {why}")
				}
				None => bevybail!("the sign in was refused: {error}"),
			}
		}
		state.check(self.state.as_deref())?;
		AuthorizationCode {
			code: self.code.ok_or_else(|| {
				bevyhow!("the redirect carried no authorization code")
			})?,
			issuer: self.issuer,
			params: self.params,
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
			"https://beet.example/oauth/callback?code=abc&state={}&iss=https%3A%2F%2Fpds.example&realmId=42",
			state.as_str()
		);
		let code = AuthorizationCode::from_redirect(&url, &state).unwrap();
		code.code.as_str().xpect_eq("abc");
		code.issuer.as_deref().xpect_eq(Some("https://pds.example"));
		code.params
			.xpect_eq([("realmId".into(), "42".into())].into_iter().collect());
		AuthorizationCode::from_redirect(&url.replacen('?', "#", 1), &state)
			.unwrap()
			.xpect_eq(code);
		AuthorizationCode::from_redirect(
			"https://beet.example/oauth/callback?code=abc&state=forged",
			&state,
		)
		.unwrap_err();
		AuthorizationCode::from_redirect(
			&format!(
				"https://beet.example/oauth/callback?error=access_denied&error_description=not+today&state={}",
				state.as_str()
			),
			&state,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("access_denied, not today");
	}
}
