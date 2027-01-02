//! The two xrpc methods a registered syncer serves its spaces' hosts.
use crate::prelude::*;
use beet_core::prelude::*;

/// `<SpaceSyncRoutes/>`: `com.atproto.space.confirmRegistration` and
/// `com.atproto.space.notifySpaceUpdate`, mounted at a server's root so a
/// space's host reaches them under the endpoint a [`SpaceSyncer`] or a
/// [`SpaceWatch`] registered. Each answers the one in the world registered
/// for the space its body names, refusing a token that is not that space's.
/// A server whose package grants a group's members or roles anything watches
/// the group by them, so a role given or taken holds at the next call.
///
/// ```bsx
/// <Entity bx:cfg="feature:atproto"><SpaceSyncRoutes/></Entity>
/// ```
#[template]
pub fn SpaceSyncRoutes() -> impl Bundle {
	children![
		(
			PathPartial::new(Nsid::xrpc_path(
				SpaceSyncer::CONFIRM_REGISTRATION
			)),
			SpaceConfirmRegistration
		),
		(
			PathPartial::new(Nsid::xrpc_path(SpaceSyncer::NOTIFY_SPACE_UPDATE)),
			SpaceNotifySpaceUpdate
		)
	]
}

/// The host's check before it registers a syncer: the challenge echoed.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn SpaceConfirmRegistration(
	cx: ActionContext<Request>,
) -> Result<Response> {
	answer(cx.world(), cx.take(), SpaceSyncer::CONFIRM_REGISTRATION).await
}

/// One write, removal, deletion or lapse in a space a syncer keeps.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn SpaceNotifySpaceUpdate(
	cx: ActionContext<Request>,
) -> Result<Response> {
	answer(cx.world(), cx.take(), SpaceSyncer::NOTIFY_SPACE_UPDATE).await
}

/// Answer `method` through the watches and syncers `world` holds.
async fn answer(
	world: AsyncWorld,
	request: Request,
	method: &str,
) -> Result<Response> {
	let (watches, syncers) = world
		.with_state::<(Query<&SpaceWatch>, Query<&SpaceSyncer>), _>(
			|(watches, syncers)| {
				(
					watches.iter().cloned().collect::<Vec<_>>(),
					syncers.iter().cloned().collect::<Vec<_>>(),
				)
			},
		)
		.await;
	let body = request.deserialize::<Value>().await?;
	let answered = match SpaceWatch::answer(&watches, method, &body).await {
		Ok(Some(answer)) => Ok(answer),
		Ok(None) => SpaceSyncer::answer(&syncers, method, &body).await,
		Err(err) => Err(err),
	};
	match answered {
		Ok(answer) => Response::ok_text(answer.to_json_string())
			.with_content_type(MediaType::Json)
			.xok(),
		Err(err) => Response::from_status(StatusCode::BAD_REQUEST)
			.with_body(
				value!({ "error": "InvalidRequest", "message": (BevyhowError::unlocated(&err.to_string())) })
					.to_json_string(),
			)
			.with_content_type(MediaType::Json)
			.xok(),
	}
}
