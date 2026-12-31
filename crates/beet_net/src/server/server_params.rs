//! The bind knobs a booting server reads off its start request.
use crate::prelude::*;
use beet_core::prelude::*;
use core::net::IpAddr;

/// The bind knobs a booting server overlays onto its own declared config, read
/// from the start request.
///
/// The request alone, never the environment: env already fed each server's
/// [`Default`] through [`BootstrapConfig::get`], and a markup-declared field
/// out-ranks env, so consulting it again here would invert that precedence. A
/// start request is not a process launch, so this is a plain params type rather
/// than a second [`BootstrapConfig`]; `server_params_match_bootstrap_knobs` pins
/// its names to the flags a deploy renders, and `request_rank_is_what_servers_read`
/// to the knobs [`BootstrapConfig::strip`] leaves in the process request.
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
pub struct ServerParams {
	/// The address to bind, overriding the declared host.
	pub host: Option<String>,
	/// The http listener port, overriding the declared port.
	pub port: Option<u16>,
	/// The ssh listener port, overriding the declared port.
	pub ssh_port: Option<u16>,
	/// The route a freshly-opened tui/ssh surface navigates to, overriding the
	/// request path.
	pub path: Option<String>,
	/// Force a declared `Tls` on or off, overriding the managed-platform
	/// detection.
	pub tls: Option<bool>,
	/// Where a declared `Tls` caches its generated dev certificate.
	pub tls_dir: Option<SmolPath>,
}

/// The boot selection every server reads off its start request, declared beside
/// its own params so a strict url space accepts `--server`.
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
pub struct BootParams {
	/// Which of the entry's servers to start, ie `cli,http`.
	pub server: Option<ServerFilter>,
}

impl BootParams {
	/// Whether the server `name` boots for the start `request`: the command
	/// line's alone where it [names a route](RouteCommand), else what
	/// `--server` selects ([`ServerFilter::selects`]), else its own
	/// `default_boot`.
	pub fn selects(request: &Request, name: &str, default_boot: bool) -> bool {
		match request.extensions.get::<RouteCommand>() {
			Some(_) => name == RouteCommand::SERVER,
			None => ServerFilter::selects(request.params(), name, default_boot),
		}
	}
}

/// Marks a start request whose command line names a route and no server, ie
/// `beet list`: the [`CliServer`](crate::prelude::CliServer) answers it and no
/// server beside it starts, so a command runs beside a process already serving
/// the same entry. A `beet` naming no route starts them all.
///
/// It marks the start alone, never what the
/// [`CliServer`](crate::prelude::CliServer) dispatches, so a route holding
/// servers of its own, ie `serve`, starts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteCommand;

impl RouteCommand {
	/// The one server a route command starts.
	pub const SERVER: &'static str = "cli";

	/// `request` marked, where it is such a command.
	pub fn stamp(mut request: Request) -> Request {
		let names_server = request.has_param(ServerFilter::PARAM)
			|| BootstrapConfig::get().server.is_some();
		if env_ext::is_command_line()
			&& request.arrived_by() == ArrivedBy::CommandLine
			&& !request.path().is_empty()
			&& !names_server
		{
			request.extensions.insert(Self);
		}
		request
	}
}

impl ServerParams {
	/// The bind knobs `request` carries.
	pub fn from_request(request: &Request) -> Result<Self> {
		Self::from_parts(request.request_parts())
	}

	/// The bind knobs `parts` carry, for a facet that kept the start request's
	/// parts rather than the request itself.
	pub fn from_parts(parts: &RequestParts) -> Result<Self> {
		parts.parse_params()
	}

	/// The `--host` override as IPv4 octets, the form the server components hold.
	/// A malformed address errors; an IPv6 one warns and yields `None`, per
	/// [`BootstrapConfig::ipv4_octets`].
	pub fn host_octets(&self) -> Result<Option<[u8; 4]>> {
		self.host
			.as_deref()
			.map(|host| {
				host.parse::<IpAddr>().map_err(|err| {
					ParamError::invalid(
						"host",
						format!("`{host}` is no address, {err}"),
					)
				})
			})
			.transpose()?
			.and_then(BootstrapConfig::ipv4_octets)
			.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The knobs left in the process request are exactly those a server reads
	/// at request rank: its bind knobs and the boot selection.
	#[beet_core::test]
	fn request_rank_is_what_servers_read() {
		let mut read =
			ParamsDeclaration::new::<ServerParams, (BootParams, ServerParams)>(
			)
			.fields()
			.map(|field| field.flag().to_string())
			.collect::<Vec<_>>();
		read.sort();
		let mut rank = BootstrapConfig::REQUEST_RANK
			.map(ToString::to_string)
			.to_vec();
		rank.sort();
		read.xpect_eq(rank);
	}

	/// The invariant that lets a start read plain params instead of a second
	/// [`BootstrapConfig`]: every flag the deploy renders for a bind knob is a
	/// flag [`ServerParams`] reads back. A renamed knob fails here rather than
	/// silently leaving a deployed server on the wrong port.
	#[beet_core::test]
	fn server_params_match_bootstrap_knobs() {
		let argv = BootstrapConfig {
			host: Some("0.0.0.0".parse().unwrap()),
			port: Some(9090),
			ssh_port: Some(2222),
			path: Some("docs/form".into()),
			..default()
		}
		.to_argv()
		.unwrap();
		let request = Request::from_cli_args(CliArgs::parse_tokens(argv));
		ServerParams::from_request(&request)
			.unwrap()
			.xpect_eq(ServerParams {
				host: Some("0.0.0.0".into()),
				port: Some(9090),
				ssh_port: Some(2222),
				path: Some("docs/form".into()),
				..default()
			});
	}
}
