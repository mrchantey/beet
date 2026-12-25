//! [`SmtpMail`]: mail through a provider's own server, RFC 5321.
use crate::prelude::*;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use beet_core::prelude::*;
use futures_lite::AsyncRead;
use futures_lite::AsyncReadExt;
use futures_lite::AsyncWrite;
use futures_lite::AsyncWriteExt;
use futures_rustls::TlsConnector;
use futures_rustls::rustls::pki_types::ServerName;
use std::net::TcpStream;
use std::sync::Arc;

/// Sends mail through whichever provider a person already uses, over the
/// submission every one of them offers. Natively alone: it dials.
///
/// ```bsx
/// <SmtpMail host="smtp.example.com" user="accounts@pds.example" from="accounts@pds.example"/>
/// ```
///
/// Its password is the record [`password`](Self::password) names in the
/// nearest [`SecretStore`]. It is never sent, nor any message, before the
/// connection is encrypted: at once on port 465, and on any other once the
/// server agrees to (`STARTTLS`), a server that does not being refused.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = hook_ext::entity_hook(SmtpMail::land))]
pub struct SmtpMail {
	/// The provider's server.
	pub host: SmolStr,
	/// The port it takes mail to be sent at.
	#[reflect(default = "SmtpMail::default_port")]
	pub port: u16,
	/// Who it knows this runtime as.
	pub user: SmolStr,
	/// The record of the password it knows them by.
	#[reflect(default = "SmtpMail::default_password")]
	pub password: SmolStr,
	/// The address it sends from.
	pub from: SmolStr,
}

impl Default for SmtpMail {
	fn default() -> Self {
		Self {
			host: default(),
			port: Self::default_port(),
			user: default(),
			password: Self::default_password(),
			from: default(),
		}
	}
}

/// A [`SmtpMail`] and its password.
struct SmtpSender {
	mail: SmtpMail,
	password: StoredSecret,
	trust: PeerTrust,
}

impl SmtpMail {
	/// The port encrypted from its first byte, RFC 8314.
	const TLS_PORT: u16 = 465;
	/// How long a message may take to hand on.
	const TIMEOUT: Duration = Duration::from_secs(30);

	fn default_port() -> u16 { Self::TLS_PORT }
	fn default_password() -> SmolStr { "SMTP_PASSWORD".into() }

	fn land(entity: &mut EntityCommands) {
		entity.queue(|mut entity: EntityWorldMut| {
			let Some(mail) = entity.get::<Self>().cloned() else {
				return;
			};
			let (id, label) = (entity.id(), mail.password.clone());
			let password = entity
				.world_scope(|world| StoredSecret::nearest(world, id, &label));
			entity.insert(MailSender::new(SmtpSender {
				password: password.required(format!(
					"`beet secrets/set {label} --role=env_var`"
				)),
				mail,
				trust: PeerTrust::PublicRoots,
			}));
		});
	}
}

impl MailProvider for SmtpSender {
	fn describe(&self) -> String {
		format!("{} as {}", self.mail.host, self.mail.from)
	}

	fn send(&self, mail: Mail) -> SendBoxedFuture<Result> {
		let (smtp, password) = (self.mail.clone(), self.password.clone());
		let trust = self.trust.clone();
		Box::pin(async move {
			let password = password
				.get()
				.await?
				.ok_or_else(|| bevyhow!("no password for {}", smtp.host))?;
			async_ext::timeout(
				SmtpMail::TIMEOUT,
				smtp.submit(&password, &trust, &mail),
			)
			.await
			.map_err(|_| {
				bevyhow!(
					"{} did not take a message within {:?}",
					smtp.host,
					SmtpMail::TIMEOUT
				)
			})?
		})
	}
}

impl SmtpMail {
	/// Hand `mail` to the provider over a connection of its own.
	async fn submit(
		&self,
		password: &SecretValue,
		trust: &PeerTrust,
		mail: &Mail,
	) -> Result {
		let from = MailAddress::parse(&self.from)?;
		let connector =
			TlsConnector::from(Arc::new(trust.rustls_client_config()?));
		let name = ServerName::try_from(self.host.to_string())?;
		let address = (self.host.to_string(), self.port);
		let address = blocking::unblock(move || {
			std::net::ToSocketAddrs::to_socket_addrs(&address)?
				.next()
				.ok_or_else(|| bevyhow!("`{}` has no address", address.0))
		})
		.await?;
		let stream = async_io::Async::<TcpStream>::connect(address).await?;
		let mut session = match self.port {
			Self::TLS_PORT => {
				let stream = connector.connect(name, stream).await?;
				SmtpSession::open(stream).await?
			}
			_ => {
				let mut plain = SmtpSession::open(stream).await?;
				let offered = plain.command("EHLO beet", 250).await?;
				if !offered.lines().any(|line| line.trim() == "STARTTLS") {
					bevybail!(
						"{}:{} does not encrypt, so it is sent nothing",
						self.host,
						self.port
					);
				}
				plain.command("STARTTLS", 220).await?;
				// what came in the clear is never read as the encrypted
				// server's word
				if !plain.unread.is_empty() {
					bevybail!("{} spoke before it encrypted", self.host);
				}
				let stream = connector.connect(name, plain.stream).await?;
				SmtpSession {
					stream,
					unread: Vec::new(),
				}
			}
		};
		session
			.deliver(&self.user, password.expose(), &from, mail)
			.await
	}
}

/// One conversation with a server.
struct SmtpSession<S> {
	stream: S,
	/// What it said past the last reply read.
	unread: Vec<u8>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> SmtpSession<S> {
	/// The longest reply read.
	const MAX_REPLY: usize = 64 * 1024;

	/// Begin on a connection, the server speaking first.
	async fn open(stream: S) -> Result<Self> {
		let mut this = Self {
			stream,
			unread: Vec::new(),
		};
		this.reply("the greeting", 220).await?;
		this.xok()
	}

	async fn deliver(
		&mut self,
		user: &str,
		password: &str,
		from: &MailAddress,
		mail: &Mail,
	) -> Result {
		self.command("EHLO beet", 250).await?;
		let login = STANDARD.encode(format!("\0{user}\0{password}"));
		self.say(&format!("AUTH PLAIN {login}")).await?;
		self.reply("AUTH PLAIN", 235).await?;
		self.command(&format!("MAIL FROM:<{from}>"), 250).await?;
		self.command(&format!("RCPT TO:<{}>", mail.to), 250).await?;
		self.command("DATA", 354).await?;
		self.say(&mail.to_message(from, Timestamp::now())?).await?;
		self.reply("the message", 250).await?;
		// it has the message, however it says goodbye
		self.say("QUIT").await.ok();
		OK
	}

	/// Send `command` and read its reply, which is to be `code`.
	async fn command(&mut self, command: &str, code: u16) -> Result<String> {
		self.say(command).await?;
		self.reply(command, code).await
	}

	async fn say(&mut self, line: &str) -> Result {
		self.stream.write_all(line.as_bytes()).await?;
		self.stream.write_all(b"\r\n").await?;
		self.stream.flush().await?;
		OK
	}

	/// The text of the next reply, a line each, `asked` what it answers.
	async fn reply(&mut self, asked: &str, code: u16) -> Result<String> {
		let mut text = String::new();
		loop {
			let line = self.line().await?;
			let (found, rest) = line
				.split_at_checked(3)
				.and_then(|(found, rest)| {
					Some((found.parse::<u16>().ok()?, rest))
				})
				.ok_or_else(|| bevyhow!("the server said `{line}`"))?;
			text.push_str(rest.get(1..).unwrap_or_default());
			text.push('\n');
			if rest.starts_with('-') {
				continue;
			}
			if found != code {
				bevybail!(
					"the server answered `{asked}` with {found}: {}",
					text.trim()
				);
			}
			return text.xok();
		}
	}

	async fn line(&mut self) -> Result<String> {
		loop {
			if let Some(end) =
				self.unread.iter().position(|byte| *byte == b'\n')
			{
				let line = self.unread.drain(..=end).collect::<Vec<_>>();
				return String::from_utf8_lossy(&line)
					.trim_end()
					.to_string()
					.xok();
			}
			let mut chunk = [0; 1024];
			let read = self.stream.read(&mut chunk).await?;
			if read == 0 || self.unread.len() > Self::MAX_REPLY {
				bevybail!("the server hung up mid sentence");
			}
			self.unread.extend_from_slice(&chunk[..read]);
		}
	}
}

impl Mail {
	/// The message as a server takes it, RFC 5322, through the lone dot that
	/// ends one.
	fn to_message(&self, from: &MailAddress, now: Timestamp) -> Result<String> {
		let domain =
			from.as_str().rsplit_once('@').map_or("", |(_, last)| last);
		let id = digest_ext::to_hex(&SecureRandom::new()?.bytes::<16>());
		let subject = match self.subject.is_ascii() {
			true => self.subject.clone(),
			// RFC 2047, a word at a time as each is at most 75 characters
			false => self
				.subject
				.chars()
				.collect::<Vec<_>>()
				.chunks(10)
				.map(|letters| {
					let word = letters.iter().collect::<String>();
					format!("=?UTF-8?B?{}?=", STANDARD.encode(word))
				})
				.collect::<Vec<_>>()
				.join("\r\n "),
		};
		// base64 holds no line that is a dot, nor one longer than is taken
		let text = STANDARD.encode(self.text.replace('\n', "\r\n"));
		let text = text
			.as_bytes()
			.chunks(76)
			.map(String::from_utf8_lossy)
			.collect::<Vec<_>>()
			.join("\r\n");
		format!(
			"Date: {}\r\nFrom: <{from}>\r\nTo: <{}>\r\nSubject: {subject}\r\n\
			 Message-ID: <{id}@{domain}>\r\nMIME-Version: 1.0\r\n\
			 Content-Type: text/plain; charset=utf-8\r\n\
			 Content-Transfer-Encoding: base64\r\n\r\n{text}\r\n.",
			now.format_rfc2822(),
			self.to,
		)
		.xok()
	}
}

#[cfg(all(test, feature = "secure"))]
mod test {
	use super::*;
	use beet_core::exports::futures_lite::future;
	use futures_rustls::TlsAcceptor;
	use futures_rustls::rustls;
	use rcgen::PublicKeyData;

	/// A provider's server taking one message, answering its port, the pin
	/// of its key and everything it was told once encrypted. One that does
	/// not `encrypt` never offers to.
	fn serve(
		encrypt: bool,
	) -> (u16, PeerTrust, std::thread::JoinHandle<Vec<String>>) {
		let made = rcgen::generate_simple_self_signed(vec!["localhost".into()])
			.unwrap();
		let trust = PeerTrust::PinnedKey(PublicKeyPin::of_spki(
			&made.signing_key.subject_public_key_info(),
		));
		let config = rustls::ServerConfig::builder_with_provider(
			rustls_ext::ring_provider(),
		)
		.with_safe_default_protocol_versions()
		.unwrap()
		.with_no_client_auth()
		.with_single_cert(
			vec![made.cert.der().to_vec().into()],
			rustls::pki_types::PrivateKeyDer::Pkcs8(
				made.signing_key.serialize_der().into(),
			),
		)
		.unwrap();
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let port = listener.local_addr().unwrap().port();
		let thread = std::thread::spawn(move || {
			future::block_on(async move {
				let (stream, _) = listener.accept().unwrap();
				let stream = async_io::Async::new(stream).unwrap();
				let mut plain = SmtpSession {
					stream,
					unread: Vec::new(),
				};
				plain.say("220 smtp.example").await.unwrap();
				plain.line().await.unwrap().xpect_eq("EHLO beet");
				if !encrypt {
					plain.say("250 smtp.example").await.unwrap();
					return vec![plain.line().await.unwrap_or_default()];
				}
				plain.say("250-smtp.example\r\n250 STARTTLS").await.unwrap();
				plain.line().await.unwrap().xpect_eq("STARTTLS");
				plain.say("220 go on").await.unwrap();
				let Ok(stream) = TlsAcceptor::from(Arc::new(config))
					.accept(plain.stream)
					.await
				else {
					return Vec::new();
				};
				let mut session = SmtpSession {
					stream,
					unread: Vec::new(),
				};
				let mut told = Vec::new();
				let mut in_message = false;
				while let Ok(line) = session.line().await {
					let answer = match line.as_str() {
						"QUIT" => break,
						"." => {
							in_message = false;
							"250 taken"
						}
						_ if in_message => "",
						"DATA" => {
							in_message = true;
							"354 go on"
						}
						line if line.starts_with("AUTH") => "235 welcome",
						_ => "250 ok",
					};
					told.push(line);
					if !answer.is_empty() {
						session.say(answer).await.unwrap();
					}
				}
				told
			})
		});
		(port, trust, thread)
	}

	fn mail(port: u16) -> SmtpMail {
		SmtpMail {
			host: "localhost".into(),
			port,
			user: "ada".into(),
			from: "accounts@pds.example".into(),
			..default()
		}
	}

	fn message() -> Mail {
		Mail::new(
			MailAddress::parse("bob@example.com").unwrap(),
			"Votre code, très bientôt",
			"123456\n.\nbye",
		)
	}

	/// A message reaches a server that encrypts, whole and as it was
	/// written, a line holding a lone dot among it.
	#[beet_core::test]
	async fn delivers_a_message() {
		let (port, trust, server) = serve(true);
		mail(port)
			.submit(&SecretValue::new("hunter2"), &trust, &message())
			.await
			.unwrap();
		let told = server.join().unwrap();
		told[1].xpect_eq(format!(
			"AUTH PLAIN {}",
			STANDARD.encode("\0ada\0hunter2")
		));
		told[2]
			.as_str()
			.xpect_eq("MAIL FROM:<accounts@pds.example>");
		told[3].as_str().xpect_eq("RCPT TO:<bob@example.com>");
		let blank = told.iter().position(String::is_empty).unwrap();
		let body = told[blank + 1..told.len() - 1].concat();
		String::from_utf8(STANDARD.decode(body).unwrap())
			.unwrap()
			.xpect_eq("123456\r\n.\r\nbye");
	}

	/// A server that does not encrypt is told no password and no message.
	#[beet_core::test]
	async fn says_nothing_in_the_clear() {
		let (port, trust, server) = serve(false);
		mail(port)
			.submit(&SecretValue::new("hunter2"), &trust, &message())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("does not encrypt");
		server.join().unwrap().xpect_eq(vec![String::new()]);
	}

	/// The wrong key is never told the password.
	#[beet_core::test]
	async fn refuses_another_server() {
		let (port, _, server) = serve(true);
		mail(port)
			.submit(
				&SecretValue::new("hunter2"),
				&PeerTrust::PinnedKey(PublicKeyPin::of_spki(b"another")),
				&message(),
			)
			.await
			.unwrap_err();
		server.join().unwrap().xpect_empty();
	}
}
