//! [`PageCaller`]: who a page is for.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// On the root of every page, whoever renders it: who it is for, by whose
/// grants the package's own records are read beneath it ([`Records`]), so a
/// page shows nobody what its records route would refuse them.
///
/// A page is [anyone's](Self::ANYONE) until a request proves otherwise, so a
/// feed, a search index or any other drawing of one with no reader shows what
/// anyone may read. Only whoever runs this process is shown what the package
/// itself reads ([`PACKAGE`](Self::PACKAGE)), and that is said, never assumed.
/// A page shown to somebody connected is its user's ([`UserSurfaceRef`]),
/// whatever this says.
#[derive(Debug, Clone, PartialEq, Eq, Deref, Component)]
pub struct PageCaller(Caller);

impl Default for PageCaller {
	fn default() -> Self { Self::ANYONE }
}

impl From<Caller> for PageCaller {
	fn from(caller: Caller) -> Self { Self(caller) }
}

impl PageCaller {
	/// A page for anyone at all.
	pub const ANYONE: Self = Self(Caller::Anonymous);
	/// A page for whoever runs this process, which holds every grant.
	pub const PACKAGE: Self = Self(Caller::Package);

	/// Who a request of `parts` and `extensions` is made by: whoever runs this
	/// process where it is the [`Operator`]'s or was typed at the command line,
	/// the [`Caller`] or the [`Requester`] a middleware proved, and else
	/// anyone, a request made in process no exception.
	///
	/// ## Example
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let caller = |request: Request| {
	/// 	PageCaller::of(request.parts(), &request.extensions)
	/// };
	/// caller(Request::get("/")).xpect_eq(PageCaller::ANYONE);
	/// caller(Request::from_cli_str("notes")).xpect_eq(PageCaller::PACKAGE);
	/// let served = || Arrival::now().stamp(Request::get("/"));
	/// caller(served()).xpect_eq(PageCaller::ANYONE);
	/// caller(Operator::stamp(served())).xpect_eq(PageCaller::PACKAGE);
	/// let ada = Requester::new("did:web:ada.example").stamp(served());
	/// caller(ada).did().unwrap().to_string().xpect_eq("did:web:ada.example");
	/// ```
	pub fn of(parts: &RequestParts, extensions: &Extensions) -> Self {
		if extensions.get::<Operator>().is_some()
			|| parts.arrived_by() == ArrivedBy::CommandLine
		{
			return Self::PACKAGE;
		}
		if let Some(caller) = extensions.get::<Caller>() {
			return Self(caller.clone());
		}
		extensions
			.get::<Requester>()
			// one known by anything but an account holds no account's grant
			.and_then(|requester| Did::parse(requester.as_str()).ok())
			.map_or(Self::ANYONE, |did| Self(Caller::Account(did)))
	}

	/// Whether the page is for somebody in particular, so what it shows may
	/// be theirs alone and no cache may keep it.
	pub fn is_proven(&self) -> bool { *self != Self::ANYONE }
}

/// Who what an entity shows is shown to, the one answer everything reading on
/// a page's behalf is judged by: the package's records beneath it
/// ([`RecordsQuery`]) and the documents of its folders
/// ([`DocCaller`](crate::prelude::DocCaller)).
#[derive(SystemParam)]
pub struct PageReaderQuery<'w, 's> {
	/// The nearest page built whole: a layout around one is a surface's own,
	/// though its scope is the page's.
	page: AncestorQuery<
		'w,
		's,
		(Has<UserlessPage>, Option<&'static PageCaller>),
		Or<(With<UserlessPage>, With<UserSurfaceRef>, With<PageCaller>)>,
	>,
	surface: AncestorQuery<
		'w,
		's,
		(Has<ConnectedUser>, Option<&'static UserAccount>),
		With<SurfaceUserTables>,
	>,
}

impl PageReaderQuery<'_, '_> {
	/// Who sees `entity`: the account somebody connected signed in as, nobody
	/// in particular on a page many share, whoever a page is for
	/// ([`PageCaller`]), and on no page this process itself.
	pub fn caller(&self, entity: Entity) -> Caller {
		let (is_shared, page) = self.page.get(entity).unwrap_or((false, None));
		let (is_connected, account) =
			self.surface.get(entity).unwrap_or((false, None));
		PageCaller::reader(is_connected, is_shared, account, page)
	}
}

impl PageCaller {
	/// Who reads a page of `page`, on a surface somebody of `account` is
	/// connected to where `is_connected`, or shared by many.
	pub(crate) fn reader(
		is_connected: bool,
		is_shared: bool,
		account: Option<&UserAccount>,
		page: Option<&PageCaller>,
	) -> Caller {
		match (is_shared, is_connected) {
			(true, _) => Caller::Anonymous,
			(false, true) => account
				.and_then(|account| account.did.clone())
				.map(Caller::Account)
				.unwrap_or_default(),
			(false, false) => {
				page.map_or(Caller::Package, |caller| (**caller).clone())
			}
		}
	}
}
