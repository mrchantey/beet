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
pub struct OpenedTo {
	grants: Vec<Grantee>,
	/// Whether a page of this machine's is its person's, see
	/// [`THIS_MACHINE`](Self::THIS_MACHINE).
	this_machine: bool,
}

impl OpenedTo {
	/// The word opening a route to whoever asks from this machine by one of
	/// its own names, ie a browser at `http://localhost:8340`, taken for the
	/// person of the process.
	///
	/// It is said and never implied, since the server cannot tell them from
	/// another account of the machine's, nor from a proxy on it that forwards
	/// without a word: it is for a machine of one person's, serving them alone.
	pub const THIS_MACHINE: &'static str = "this-machine";

	/// Those `open` names in the words a collection grants a verb, comma
	/// separated: `signed-in`, `members`, `role:<name>`, `action:<path>` or
	/// `nobody`, and [`THIS_MACHINE`](Self::THIS_MACHINE) beside them. `None`
	/// names nobody.
	///
	/// ## Errors
	/// Errors where one names no owner, ie `anyone`.
	pub fn parse(open: Option<&str>) -> Result<Self> {
		let (machine, named): (Vec<_>, Vec<_>) = open
			.unwrap_or_default()
			.split(',')
			.map(str::trim)
			.filter(|word| !word.is_empty())
			.partition(|word| *word == Self::THIS_MACHINE);
		let grants = match named.is_empty() {
			// a word of nothing but commas is refused as it ever was
			true if machine.is_empty() => open
				.map(Grantee::parse_list)
				.transpose()?
				.unwrap_or_default(),
			true => default(),
			false => Grantee::parse_list(&named.join(","))?,
		};
		if let Some(grantee) = grants.iter().find(|grantee| {
			matches!(grantee, Grantee::Anyone | Grantee::Author)
		}) {
			bevybail!(
				"a route handing its caller something of the machine answers \
				 that caller alone, and `{grantee}` names none: write \
				 `signed-in`, `members` or a role"
			);
		}
		Self {
			grants,
			this_machine: !machine.is_empty(),
		}
		.xok()
	}

	/// Whether it is open to whoever asks from this machine.
	pub fn is_to_this_machine(&self) -> bool { self.this_machine }

	/// Whether it is open to anyone who signs in to prove who they are.
	pub fn is_to_accounts(&self) -> bool {
		self.grants
			.iter()
			.any(|grantee| *grantee != Grantee::Nobody)
	}

	/// Whoever sends `request` to `route`, where it is theirs to use: who the
	/// exchange carries in its extensions ([`Caller`]), else one of this machine
	/// where it is open to them, else the sole user asking in process, else
	/// anonymous.
	///
	/// ## Errors
	/// Errors with a `403` for anyone it is not opened to and for a request
	/// of another site's page ([`SameOrigin`]), and with a `503` where they may
	/// be a member it is opened to and who is one cannot be read now.
	pub async fn admit(
		&self,
		route: &AsyncEntity,
		request: &Request,
	) -> Result<Caller> {
		SameOrigin::check(request.parts())?;
		let caller = match request.extensions.get::<Caller>() {
			Some(caller) => caller.clone(),
			None if self.this_machine
				&& SameOrigin::is_from_this_machine(request) =>
			{
				Caller::Package
			}
			// a client's, whatever else the process serves
			None if PeerAddr::of(request).is_some() => Caller::Anonymous,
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
		let access = match self.grants.iter().any(Grantee::needs_access) {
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
		match (
			caller == Caller::Package
				|| self.grants.iter().any(|grantee| grantee.admits(&cx)),
			&access,
		) {
			(true, _) => caller.xok(),
			(false, CallerAccess::Unread { why }) => Err(HttpError::new(
				StatusCode::SERVICE_UNAVAILABLE,
				format!("whether {caller} may use this cannot be read: {why}"),
			)
			.into()),
			(false, _) => Err(HttpError::new(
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
	use beet_net::prelude::*;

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
		let both = OpenedTo::parse(Some("this-machine, signed-in")).unwrap();
		both.is_to_this_machine().xpect_true();
		both.is_to_accounts().xpect_true();
		OpenedTo::parse(Some("this-machine"))
			.unwrap()
			.is_to_accounts()
			.xpect_false();
	}

	/// Whoever browses from the machine itself is its own person, and nobody
	/// else is: not a remote, nor one a proxy passed on, nor a page that names
	/// the machine by another host.
	#[beet_core::test]
	async fn this_machine_admits_its_own_alone() {
		let local = ([127, 0, 0, 1], 9000);
		for (peer, headers, admitted) in [
			(local, vec![("host", "127.0.0.1:8337")], true),
			(local, vec![("host", "localhost:8337")], true),
			(
				([10, 77, 0, 2], 9000),
				vec![("host", "10.77.0.1:8337")],
				false,
			),
			(
				([10, 77, 0, 2], 9000),
				vec![("host", "127.0.0.1:8337")],
				false,
			),
			(
				local,
				vec![
					("host", "127.0.0.1:8337"),
					("x-forwarded-for", "10.77.0.2"),
				],
				false,
			),
			(local, vec![("host", "elsewhere.example")], false),
		] {
			let request = headers.iter().fold(
				PeerAddr(StreamAddr::from(peer))
					.stamp(Request::get("/shell/attach")),
				|request, (key, value)| request.with_header_raw(key, value),
			);
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let route = world.spawn_empty().id();
			world
				.run_async_local_then(async move |world| {
					let route = world.entity(route);
					OpenedTo::parse(Some("this-machine, signed-in"))
						.unwrap()
						.admit(&route, &request)
						.await
						.is_ok()
				})
				.await
				.xpect_eq(admitted);
		}
	}
}
