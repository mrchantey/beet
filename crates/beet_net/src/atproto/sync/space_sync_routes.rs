//! The two xrpc methods a registered syncer serves its spaces' hosts.
use crate::prelude::*;
use beet_core::prelude::*;

/// `<SpaceSyncRoutes/>`: `com.atproto.space.confirmRegistration` and
/// `com.atproto.space.notifySpaceUpdate`, mounted at a server's root so a
/// space's host reaches them under the endpoint a [`SpaceSyncer`]
/// registered. Each answers the syncer in the world keeping the space its
/// body names, refusing a token that is not that space's.
///
/// ```bsx
/// <Entity bx:cfg="feature:atproto"><SpaceSyncRoutes/></Entity>
/// ```
#[template]
pub fn SpaceSyncRoutes() -> impl Bundle {
	children![
		(
			PathPartial::new("xrpc/com.atproto.space.confirmRegistration"),
			SpaceConfirmRegistration
		),
		(
			PathPartial::new("xrpc/com.atproto.space.notifySpaceUpdate"),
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

/// Answer `method` through the syncers `world` holds.
async fn answer(
	world: AsyncWorld,
	request: Request,
	method: &str,
) -> Result<Response> {
	let syncers: Vec<SpaceSyncer> = world
		.with_state::<Query<&SpaceSyncer>, _>(|syncers| {
			syncers.iter().cloned().collect::<Vec<_>>()
		})
		.await;
	let body = request.deserialize::<Value>().await?;
	match SpaceSyncer::answer(&syncers, method, &body).await {
		Ok(answer) => Response::ok_text(answer.to_json_string())
			.with_content_type(MediaType::Json)
			.xok(),
		Err(err) => Response::from_status(StatusCode::BAD_REQUEST)
			.with_body(
				value!({ "error": "InvalidRequest", "message": (err.to_string()) })
					.to_json_string(),
			)
			.with_content_type(MediaType::Json)
			.xok(),
	}
}
