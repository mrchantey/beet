//! What a [`PdsHost`] writes to whoever is behind an account: the codes that
//! prove an address is theirs, and what they are for.
use super::account_login::*;
use super::pds_host::*;
use super::sign_ins::CopiedText;
use crate::prelude::*;
use beet_core::prelude::*;

/// Where an account's host writes to whoever is behind it, a row of the
/// account's partition, each address sealed with the host's secret.
#[derive(
	Debug, Default, Clone, PartialEq, Serialize, Deserialize, TypePath,
)]
pub struct HostedEmail {
	address: Option<Value>,
	pending: Option<Value>,
}

impl HostedEmail {
	/// The key of the one row.
	pub const KEY: &'static str = "self";
}

impl TableStoreRow for HostedEmail {
	fn table_name() -> SmolStr { "pds_email".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

/// The account a confirmed address is of, a row of the host's partition kept
/// under the address's MAC, so two accounts never have one and the rows
/// alone name nobody.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedMailbox {
	/// The address's MAC.
	pub mac: SmolStr,
	/// The account.
	pub did: Did,
}

impl TableStoreRow for HostedMailbox {
	fn table_name() -> SmolStr { "pds_mailbox".into() }
	fn key(&self) -> TableKey { self.mac.clone().into() }
}

/// Where an account is written to.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AccountEmail {
	/// The address a code sent there proved is theirs.
	pub address: Option<MailAddress>,
	/// One they gave and have not proven yet, which nothing is done by.
	pub pending: Option<MailAddress>,
}

/// An account as a person asks for it.
#[derive(Default, Clone)]
pub struct SignUp {
	/// The handle it takes.
	pub handle: SmolStr,
	/// The address it is written to at, and the code sent there
	/// ([`PdsHost::send_sign_up`]).
	pub email: Option<(MailAddress, String)>,
	/// What it is signed in to with.
	pub password: Option<String>,
	/// Its invitation, where the host asks for one.
	pub invite: Option<String>,
}

impl PdsHost {
	/// Groups of letters in a code a person copies out of a message: sixty
	/// bits, good for minutes.
	const MAILED: usize = 3;

	/// The account `name` is: a handle, a did, or an address one confirmed.
	pub async fn find_person(&self, name: &str) -> Result<Did> {
		let name = name.trim();
		match name.find('@').is_some_and(|at| at > 0) {
			true => self
				.find_mailbox(&MailAddress::parse(name)?)
				.await?
				.ok_or_else(Self::no_sign_in),
			false => self.find(name).await,
		}
	}

	async fn find_mailbox(&self, address: &MailAddress) -> Result<Option<Did>> {
		self.rows()
			.table::<HostedMailbox>()
			.get(self.mailbox_mac(address).as_str())
			.await?
			.map(|row| row.did)
			.xok()
	}

	fn mailbox_mac(&self, address: &MailAddress) -> SmolStr {
		// one mailbox however its name is written, as every provider has it
		let address = address.as_str().to_lowercase();
		Es256Key::encode(
			&self
				.options()
				.secret
				.mac(HostSecretUse::Email, address.as_bytes()),
		)
		.into()
	}

	/// Where `did` is written to.
	pub async fn email(&self, did: &Did) -> Result<AccountEmail> {
		let row = self
			.account(did)
			.await?
			.rows()
			.table::<HostedEmail>()
			.get(HostedEmail::KEY)
			.await?
			.unwrap_or_default();
		let open = |sealed: Option<Value>| -> Result<Option<MailAddress>> {
			let Some(sealed) = sealed else {
				return Ok(None);
			};
			let address = self.options().secret.open(
				HostSecretUse::Email,
				did.as_str(),
				sealed.as_bytes()?,
			)?;
			MailAddress::parse(core::str::from_utf8(&address)?)?
				.xsome()
				.xok()
		};
		AccountEmail {
			address: open(row.address)?,
			pending: open(row.pending)?,
		}
		.xok()
	}

	async fn put_email(&self, did: &Did, email: &AccountEmail) -> Result {
		let seal = |address: &Option<MailAddress>| -> Result<Option<Value>> {
			address
				.as_ref()
				.map(|address| {
					self.options().secret.seal(
						HostSecretUse::Email,
						did.as_str(),
						address.as_str().as_bytes(),
					)
				})
				.transpose()?
				.map(Value::Bytes)
				.xok()
		};
		self.account(did)
			.await?
			.rows()
			.table()
			.put(HostedEmail {
				address: seal(&email.address)?,
				pending: seal(&email.pending)?,
			})
			.await?;
		OK
	}

	/// Whether this host sends mail.
	pub fn sends_mail(&self) -> bool { self.options().mail.is_some() }

	/// Send `text` to `to`, no more often than is of use to anyone.
	async fn send(
		&self,
		to: &MailAddress,
		subject: &str,
		text: String,
	) -> Result {
		let sender = self.options().mail.as_ref().ok_or_else(|| {
			PdsRefusal::invalid("this host sends no mail, ask whoever runs it")
		})?;
		self.count_try(TryLimit::MAIL, &to.as_str().to_lowercase())
			.await?;
		sender
			.send(Mail::new(to.clone(), subject, text))
			.await
			.map_err(|err| {
				error!("{} sent nothing: {err}", sender.describe());
				PdsRefusal::new(
					"MailNotSent",
					"the message could not be sent, try again soon",
				)
				.with_status(StatusCode::BAD_GATEWAY)
				.into()
			})
	}

	/// The words around a `code` sent for `what`.
	fn code_text(&self, what: &str, code: &str) -> String {
		format!(
			"{what}\n\n    {code}\n\nIt is good for {} minutes and works \
			 once. Nobody from {} will ever ask you for it. If this was not \
			 you, do nothing: without the code nothing happens.\n",
			HostedCode::LIFETIME.as_secs() / 60,
			self.name(),
		)
	}

	/// The host as a person is told of it, ie `pds.example`.
	pub fn name(&self) -> &str {
		self.url()
			.split_once("://")
			.map_or(self.url(), |(_, name)| name)
	}

	/// Send `did` a code for `purpose`, to the address it confirmed.
	///
	/// ## Errors
	/// Errors where it confirmed none, or the host sends no mail.
	pub async fn send_code(&self, did: &Did, purpose: CodePurpose) -> Result {
		let what = match purpose {
			CodePurpose::SignIn => "Your code to sign in is",
			CodePurpose::Identity => {
				"A change was asked for to your account's identity, ie to \
				 move it to another host or to add a key of your own. Only go \
				 on if you asked for that. Your code is"
			}
			CodePurpose::Delete => {
				"Your account, with everything in it, is about to be deleted \
				 for good. Your code to go ahead is"
			}
			CodePurpose::Email => {
				"Another address was asked for on your account. Your code to \
				 let it be changed is"
			}
			CodePurpose::Confirm | CodePurpose::Reset | CodePurpose::SignUp => {
				bevybail!("a code to {purpose:?} is sent as it is asked for")
			}
		};
		let to = self.email(did).await?.address.ok_or_else(|| {
			PdsRefusal::invalid(format!(
				"this account has no address here to send a code to: whoever \
				 runs {} gives one",
				self.name()
			))
		})?;
		let code = self.create_code(did, purpose).await?;
		self.send(
			&to,
			&format!("Your code for {}", self.name()),
			self.code_text(what, &code),
		)
		.await
	}

	/// Take `address` as one `did` gives, sending a code there that
	/// [`confirm_email`](Self::confirm_email) takes. The address it had
	/// stands until then.
	pub async fn ask_email(&self, did: &Did, address: &MailAddress) -> Result {
		let mut email = self.email(did).await?;
		email.pending = Some(address.clone());
		self.put_email(did, &email).await?;
		self.send_confirmation(did).await
	}

	/// Send another code to the address `did` gave last.
	pub async fn send_confirmation(&self, did: &Did) -> Result {
		let to = self.email(did).await?.pending.ok_or_else(|| {
			PdsRefusal::invalid("this account has no address to confirm")
		})?;
		let code = self
			.keep_code(self.account(did).await?.rows(), HostedCode {
				address: Some(self.mailbox_mac(&to)),
				..HostedCode::new(CodePurpose::Confirm)
			})
			.await?;
		self.send(
			&to,
			&format!("Confirm your address for {}", self.name()),
			self.code_text("Your code to confirm this address is", &code),
		)
		.await
	}

	/// Write to `did` at the address it gave last from now on, `code` having
	/// reached them there.
	///
	/// ## Errors
	/// Errors where the code is another address's, or the address another
	/// account's.
	pub async fn confirm_email(&self, did: &Did, code: &str) -> Result {
		let mut email = self.email(did).await?;
		let address = email.pending.take().ok_or_else(|| {
			PdsRefusal::invalid("this account has no address to confirm")
		})?;
		let account = self.account(did).await?;
		let mac = self.mailbox_mac(&address);
		let spent = self
			.spend_code(account.rows(), code, CodePurpose::Confirm)
			.await?;
		if spent.address.as_ref() != Some(&mac) {
			return Err(PdsRefusal::new(
				"InvalidToken",
				"the code was sent to another address",
			)
			.into());
		}
		self.claim_mailbox(did, &address).await?;
		let old = email.address.replace(address.clone());
		self.put_email(did, &email).await?;
		if let Some(old) = old
			&& self.mailbox_mac(&old) != mac
		{
			self.rows()
				.table::<HostedMailbox>()
				.remove(self.mailbox_mac(&old).as_str())
				.await?;
			self.send(
				&old,
				&format!("Your address for {} was changed", self.name()),
				format!(
					"Your account at {} is written to at another address from \
					 now on. If this was not you, someone else can sign in to \
					 it: write to whoever runs {} at once.\n",
					self.name(),
					self.name()
				),
			)
			.await
			// it was changed all the same
			.ok();
		}
		OK
	}

	/// Take `address` as `did`'s in the host's rows.
	async fn claim_mailbox(&self, did: &Did, address: &MailAddress) -> Result {
		let table = self.rows().table::<HostedMailbox>();
		let row = HostedMailbox {
			mac: self.mailbox_mac(address),
			did: did.clone(),
		};
		match table.put_if(row.clone(), Precondition::Absent).await {
			Err(err) if TableError::is_conflict(&err) => {
				match table.get(row.key()).await? {
					Some(held) if held == row => OK,
					_ => Err(Self::mailbox_taken()),
				}
			}
			Err(err) => Err(err),
			Ok(_) => OK,
		}
	}

	fn mailbox_taken() -> BevyError {
		PdsRefusal::new(
			"EmailNotAvailable",
			"another account here has that address",
		)
		.into()
	}

	/// Let go of the address `did` confirmed, its account deleted.
	pub(super) async fn forget_email(&self, did: &Did) -> Result {
		if let Some(address) = self.email(did).await?.address {
			self.rows()
				.table::<HostedMailbox>()
				.remove(self.mailbox_mac(&address).as_str())
				.await?;
		}
		OK
	}

	/// Send whoever reads `address` a code to begin an account with, or
	/// where they have one, its name: which of the two is told to them
	/// alone.
	pub async fn send_sign_up(&self, address: &MailAddress) -> Result {
		if let Some(did) = self.find_mailbox(address).await? {
			let handle = self.listing(&did).await?.handle;
			return self
				.send(
					address,
					&format!("You have an account at {}", self.name()),
					format!(
						"Someone, likely you, asked for an account at {} with \
						 this address, which has one already: {}. Sign in \
						 with that name, or ask for a new password if you no \
						 longer know yours.\n",
						self.name(),
						handle.as_deref().unwrap_or(did.as_str()),
					),
				)
				.await;
		}
		let code = self
			.keep_code(self.rows(), HostedCode {
				address: Some(self.mailbox_mac(address)),
				..HostedCode::new(CodePurpose::SignUp)
			})
			.await?;
		self.send(
			address,
			&format!("Your code for {}", self.name()),
			self.code_text(
				&format!("Your code to begin an account at {} is", self.name()),
				&code,
			),
		)
		.await
	}

	/// Begin the account `asked`, whole or not at all.
	///
	/// ## Errors
	/// Errors, nothing spent, where the handle, the password, the invitation
	/// or the code is refused.
	pub async fn sign_up(&self, asked: &SignUp) -> Result<Did> {
		// what costs nothing to refuse is, before anything is spent
		let login = asked
			.password
			.as_deref()
			.map(|password| self.password_login(password))
			.transpose()?;
		let spent = match &asked.email {
			Some((address, code)) => {
				let mac = self.mailbox_mac(address);
				let spent = self
					.spend_code(self.rows(), code, CodePurpose::SignUp)
					.await?;
				if spent.address.as_ref() != Some(&mac) {
					self.rows().table().put(spent).await?;
					return Err(PdsRefusal::new(
						"InvalidToken",
						"the code was sent to another address",
					)
					.into());
				}
				// two codes may have gone to one address before either began
				// an account, and only its reader is told it has one
				if self.find_mailbox(address).await?.is_some() {
					return Err(Self::mailbox_taken());
				}
				Some(spent)
			}
			None => None,
		};
		let begun = self
			.by_invitation(asked.invite.as_deref().unwrap_or_default(), async {
				self.create_account(&asked.handle, Vec::new()).await
			})
			.await;
		let did = match begun {
			Ok(did) => did,
			Err(err) => {
				// a name refused is asked for again with the code in hand
				if let Some(spent) = spent
					&& PdsRefusal::of(&err).is_some()
				{
					self.rows().table().put(spent).await?;
				}
				return Err(err);
			}
		};
		if let Some(login) = login {
			self.set_login(&did, login, None).await?;
		}
		if let Some((address, _)) = &asked.email {
			self.claim_mailbox(&did, address).await?;
			self.put_email(&did, &AccountEmail {
				address: Some(address.clone()),
				pending: None,
			})
			.await?;
		}
		did.xok()
	}

	/// Send whoever has an account here by `address` a code for a new
	/// password. Nothing says whether anyone does, neither the answer nor how
	/// long it takes: the message goes as the host
	/// [settles](Self::settle_owed).
	pub async fn send_password_reset(&self, address: &MailAddress) -> Result {
		if !self.sends_mail() {
			return Err(PdsRefusal::invalid(
				"this host sends no mail, ask whoever runs it",
			)
			.into());
		}
		let mut resets = lock(&self.memory.resets);
		if resets.len() < HostMemory::MOST {
			resets.push(address.clone());
		}
		OK
	}

	/// Send each reset asked for since the last time.
	pub(super) async fn send_resets(&self) -> Result {
		let asked = core::mem::take(&mut *lock(&self.memory.resets));
		for address in asked {
			let Some(did) = self.find_mailbox(&address).await? else {
				continue;
			};
			let code = self
				.keep_code(self.rows(), HostedCode {
					did: Some(did),
					..HostedCode::new(CodePurpose::Reset)
				})
				.await?;
			let sent = self
				.send(
					&address,
					&format!("A new password for {}", self.name()),
					self.code_text(
						"Your code to choose a new password is",
						&code,
					),
				)
				.await;
			if let Err(err) = sent {
				debug!("a reset was not sent: {err}");
			}
		}
		OK
	}

	/// Sign in with `password` from now on to the account `code` was sent
	/// for, answering it. Every sign in to it ends.
	pub async fn reset_password(
		&self,
		code: &str,
		password: &str,
	) -> Result<Did> {
		// refused before the code is spent
		let login = self.password_login(password)?;
		let did = self
			.spend_code(self.rows(), code, CodePurpose::Reset)
			.await?
			.did
			.ok_or_else(|| bevyhow!("a reset is of an account"))?;
		self.set_login(&did, login, None).await?;
		self.tell_password_changed(&did).await;
		did.xok()
	}

	/// Tell `did` its password is another, so one who did not change it
	/// knows.
	pub(super) async fn tell_password_changed(&self, did: &Did) {
		let told = async {
			let Some(to) = self.email(did).await?.address else {
				return OK;
			};
			self.send(
				&to,
				&format!("Your password for {} was changed", self.name()),
				format!(
					"Your account at {} has a new password, and everything \
					 signed in to it was signed out. If this was not you, ask \
					 for another password at once: only this address can.\n",
					self.name()
				),
			)
			.await
		}
		.await;
		if let Err(err) = told {
			debug!("a changed password was not told of: {err}");
		}
	}

	/// Keep `code` in `rows` under text made here, answering the text.
	pub(super) async fn keep_code(
		&self,
		rows: &TableStore,
		mut code: HostedCode,
	) -> Result<String> {
		let text = CopiedText::generate(Self::MAILED)?;
		code.mac = self.password_mac(&text);
		rows.table().put(code).await?;
		text.xok()
	}
}
