//! [`HomeSync`]: a user's home on this device kept the same as their
//! account's, [`HomeUnsynced`], what of it their account's server refuses, and
//! [`DeviceOffer`], what this device held before they signed in, offered to it.
use crate::instance::SpaceVerbs;
use crate::prelude::*;
#[cfg(all(target_arch = "wasm32", feature = "std"))]
use beet_core::exports::futures_lite::future;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// On a [`HomeTableStore`] while its account's home is synced with the one
/// the account keeps ([`AccountHomeTables`]): once as it lands, after each
/// write to it here, and each time a browser's page is shown again or back
/// online. Dropped with the entity's account, which ends it.
///
/// The device's copy is the one read and written, so signed out, offline or
/// refused by the account's server the home goes on working, what is written
/// meanwhile synced at the next of these. How two devices' changes meet is
/// [`LayerSync`]'s.
#[derive(Debug, Component)]
pub(crate) struct HomeSync {
	/// Held for its drop, which ends the sync.
	_task: AsyncTask,
}

impl HomeSync {
	/// Keep `account`, the home's tables here, the same as `upstream` for as
	/// long as this is on `entity`, syncing after each of `writes`, and offer
	/// what `visitor`'s home holds once the first sync says what the
	/// account's own does. With no `upstream`, a sign in granted no home, or
	/// where the account is a group, which keeps none, only the offer is made.
	pub(crate) fn start(
		entity: &mut EntityWorldMut,
		pds: Pds,
		offer: DeviceOffer,
		local: TableStore,
		writes: TableWrites,
		upstream: Option<TableStore>,
	) {
		let task = entity.run_task_local(async move |entity| -> Result {
			match upstream {
				Some(upstream) => {
					Self::follow(&entity, pds, offer, local, writes, upstream)
						.await
				}
				None => offer.raise(&entity).await,
			}
		});
		entity.insert(Self { _task: task });
	}

	async fn follow(
		entity: &AsyncEntity,
		pds: Pds,
		offer: DeviceOffer,
		local: TableStore,
		writes: TableWrites,
		upstream: TableStore,
	) -> Result {
		let mut offer = Some(offer);
		let sync = LayerSync::new(local, upstream);
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		let mut shown = js_runtime::environment()
			.is_browser()
			.then(document_ext::shown_listener);
		loop {
			let mut report = LayerSyncReport::default();
			let synced = Self::sync(&pds, &sync, &mut report).await;
			// one that failed may have written some of it here
			if report.is_pulled() {
				RecordsChannel::announce();
				entity.world().with(SpaceVerbs::read_again).await;
			}
			for (table, key, reason) in &report.refused {
				warn!(
					"`{table}/{key}` of the user's home was not synced: \
					 {reason}"
				);
			}
			HomeUnsynced::tell(entity, &report, synced.is_ok()).await?;
			if report.is_pulled() {
				LostWork::read(entity).await?;
			}
			match synced {
				Ok(is_kept) => {
					if let Some(offer) = offer.take() {
						offer.raise(entity).await?;
					}
					if !is_kept {
						return OK;
					}
				}
				Err(err) => {
					warn!("the user's home was not synced: {err}");
				}
			}
			let written = writes.next();
			#[cfg(all(target_arch = "wasm32", feature = "std"))]
			let written = future::or(written, async {
				match &mut shown {
					Some(shown) => shown.next_event().await.is_some(),
					None => future::pending().await,
				}
			});
			// parked on the next reason to, so a settle reads it idle
			if !AsyncSpawner::idle(written).await {
				return OK;
			}
		}
	}

	/// Sync once with the home of the account `pds` is signed in to, made
	/// where it has none, answering whether it keeps one.
	async fn sync(
		pds: &Pds,
		sync: &LayerSync,
		report: &mut LayerSyncReport,
	) -> Result<bool> {
		let is_kept = pds.create_home_space().await?;
		if is_kept {
			sync.sync_all_into(report).await?;
		}
		is_kept.xok()
	}
}

/// On a [`HomeTableStore`] while any record of its account's home is on this
/// device alone, the account's server refusing it as it is: kept here and
/// shown as ever, and on no other device of the user's. Gone once each is
/// synced, and with the account.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub struct HomeUnsynced {
	/// Why, each reason once.
	reasons: BTreeSet<SmolStr>,
}

impl HomeUnsynced {
	/// Why any is on this device alone, each reason once.
	pub fn reasons(&self) -> impl Iterator<Item = &SmolStr> {
		self.reasons.iter()
	}

	/// Say on `entity` what the sync of `report` left here, one that
	/// `is_whole` having tried every record, and one cut off taking back
	/// nothing said before.
	async fn tell(
		entity: &AsyncEntity,
		report: &LayerSyncReport,
		is_whole: bool,
	) -> Result {
		let mut reasons = report
			.refused
			.iter()
			.map(|(_, _, reason)| reason.clone())
			.collect::<BTreeSet<_>>();
		entity
			.with(move |mut entity: EntityWorldMut| {
				let told = entity.get::<Self>();
				if let Some(told) = told.filter(|_| !is_whole) {
					reasons.extend(told.reasons.iter().cloned());
				}
				if told.is_some_and(|told| told.reasons == reasons) {
					return;
				}
				match reasons.is_empty() {
					true => entity.remove::<Self>(),
					false => entity.insert(Self { reasons }),
				};
			})
			.await
	}
}

/// What this device held for nobody, offered to the account that signed in,
/// on the [`HomeTableStore`] or the [`DeviceTables`] holding it: taken along
/// only as they agree ([`AccountTables`]), since the device may be shared and
/// what is there someone else's. Asked once an account and device of each,
/// whichever the answer.
#[derive(Debug, Clone, Component)]
pub struct DeviceOffer {
	/// What is offered.
	held: DeviceHeld,
	/// Nobody's tables.
	visitor: TableStore,
	/// The account's.
	account: TableStore,
}

/// What a [`DeviceOffer`] offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeviceHeld {
	/// A home, what applies in every package.
	Settings,
	/// What was saved for the package open.
	Saves,
}

impl DeviceOffer {
	/// The table of an account's here saying it was asked, no collection's
	/// and so never synced.
	const ANSWERED: &'static str = "home_offer_answered";

	/// What `visitor`'s tables hold offered to `account`'s.
	pub(crate) fn new(
		held: DeviceHeld,
		visitor: TableStore,
		account: TableStore,
	) -> Self {
		Self {
			held,
			visitor,
			account,
		}
	}

	/// Ask on `entity`, where there is anything to ask about.
	async fn raise(self, entity: &AsyncEntity) -> Result {
		if self.is_due().await? {
			entity.insert(self).await?;
		}
		OK
	}

	/// Whether the account was never asked, and nobody's tables hold a
	/// record its own do not.
	async fn is_due(&self) -> Result<bool> {
		if self
			.account
			.get(Self::ANSWERED, TableKey::from(Rkey::SELF))
			.await?
			.is_some()
		{
			return Ok(false);
		}
		for table in self.visitor.tables().await? {
			if Nsid::parse(&table).is_err() {
				continue;
			}
			for row in self.visitor.scan_all(table.as_str(), default()).await? {
				let held =
					self.account.get(table.as_str(), row.key().clone()).await?;
				if held.is_none() {
					return Ok(true);
				}
			}
		}
		Ok(false)
	}

	/// Remember the answer, never asking this account here again.
	async fn answered(&self) -> Result {
		self.account
			.put(
				Self::ANSWERED,
				StoredRow::new(
					Rkey::SELF,
					Row::from_value(value!({ "answered": true }))?,
				)?,
				Precondition::Any,
			)
			.await
	}

	/// Answer the offer on `entity`, moving what nobody's tables hold to the
	/// account's first where they are `is_taken`.
	fn answer(entity: &mut EntityCommands, is_taken: bool) {
		entity.queue_async(async move |entity: AsyncEntity| -> Result {
			let Some(offer) = entity
				.with(|mut entity: EntityWorldMut| entity.take::<Self>())
				.await?
			else {
				return OK;
			};
			if is_taken
				&& AccountTables::bring(&offer.visitor, &offer.account).await?
			{
				RecordsChannel::announce();
				entity.world().with(SpaceVerbs::read_again).await;
			}
			offer.answered().await
		});
	}
}

impl UserRequest for DeviceOffer {
	const CLASS: &'static str = "device-prompt";
	const AGREE: &'static str = "Take it along";
	const DECLINE: &'static str = "Leave it here";
	fn summary(&self) -> String {
		match self.held {
			DeviceHeld::Settings => {
				"This device holds settings made while nobody was signed in. \
				 Take them along to your account?"
			}
			DeviceHeld::Saves => {
				"This device holds what was saved here while nobody was signed \
				 in. Take it along to your account?"
			}
		}
		.to_string()
	}
	fn agree(entity: &mut EntityCommands) { Self::answer(entity, true); }
	fn decline(entity: &mut EntityCommands) { Self::answer(entity, false); }
}

#[cfg(test)]
mod test {
	use super::*;

	const THEME: Nsid = nsid!("org.beet.ui.theme");
	const ADA: &str = "did:plc:xfhml5eyathkdgloyiresv4d";
	const GRACE: &str = "did:plc:7bxw2ljdoqcny4rio7oiqsru";

	/// An account's home as its own server keeps it, one repo however many
	/// devices reach it.
	fn upstream() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	/// One device: a runtime opened over the home it keeps.
	struct Device(World);

	impl Device {
		async fn new(home: &TableStore) -> Self {
			let mut world = (
				AsyncPlugin,
				TemplatePlugin,
				ScenePlugin,
				RecordPlugin,
				SceneStorePlugin,
			)
				.into_world();
			world.global_mut().insert((home.clone(), HomeTableStore));
			Self(world).settled().await
		}

		async fn settled(mut self) -> Self {
			AsyncRunner::settle_async_tasks(&mut self.0).await;
			self
		}

		/// Sign `did` in as a sign in lands it, its home at its own server
		/// `upstream`, `None` for one that cannot be reached.
		async fn sign_in(
			self,
			did: &str,
			upstream: Option<&TableStore>,
		) -> Self {
			self.sign_in_to(Pds::new(EmulatorPds::temp()), did, upstream)
				.await
		}

		/// [`sign_in`](Self::sign_in) to the account `pds` reaches.
		async fn sign_in_to(
			mut self,
			pds: Pds,
			did: &str,
			upstream: Option<&TableStore>,
		) -> Self {
			let mut global = self.0.global_mut();
			global.remove::<AccountHomeTables>();
			global.insert(pds);
			if let Some(upstream) = upstream {
				global.insert(AccountHomeTables(upstream.clone()));
			}
			global.insert(UserAccount {
				did: Did::parse(did).unwrap().xsome(),
				..default()
			});
			self.0
				.global_mut()
				.trigger(|entity| UserAccountChanged { entity });
			self.0.flush();
			self.settled().await
		}

		async fn sign_out(mut self) -> Self {
			let mut global = self.0.global_mut();
			global.remove::<(Pds, AccountHomeTables)>();
			global.insert(UserAccount::default());
			self.0
				.global_mut()
				.trigger(|entity| UserAccountChanged { entity });
			self.0.flush();
			self.settled().await
		}

		fn home(&self) -> TableStore {
			self.0.global().get::<TableStore>().unwrap().clone()
		}

		fn records(&self) -> Records {
			Records::user(TableStore::new(InMemoryTableStore::new()))
				.with_home(self.home())
		}

		async fn set(self, theme: Value) -> Self {
			self.records().put_home(&THEME, theme).await.unwrap();
			self.settled().await
		}

		async fn theme(&self) -> Option<Value> {
			self.records().home(&THEME).await.unwrap()
		}

		fn is_offered(&self) -> bool {
			self.0.global().contains::<DeviceOffer>()
		}

		async fn answer(mut self, agree: bool) -> Self {
			let global = self.0.global().id();
			let mut commands = self.0.commands();
			let mut entity = commands.entity(global);
			match agree {
				true => DeviceOffer::agree(&mut entity),
				false => DeviceOffer::decline(&mut entity),
			}
			self.0.flush();
			self.settled().await
		}
	}

	/// What a user sets everywhere on one device is on their other as it
	/// opens, two devices' changes of one record both land, and with their
	/// server out of reach the home works on.
	#[beet_core::test]
	async fn a_home_follows_its_account() {
		let account = upstream();
		let laptop = Device::new(&upstream())
			.await
			.sign_in(ADA, Some(&account))
			.await
			.set(value!({ "scheme": "Dark", "contrast": 0.5 }))
			.await;
		let phone = Device::new(&upstream())
			.await
			.sign_in(ADA, Some(&account))
			.await;
		phone
			.theme()
			.await
			.unwrap()
			.xpect_eq(value!({ "scheme": "Dark", "contrast": 0.5 }));
		phone.is_offered().xpect_false();

		// each changes one field with their server out of reach
		let laptop = laptop
			.sign_in(ADA, None)
			.await
			.set(value!({ "scheme": "Dark", "contrast": 1.0 }))
			.await;
		let phone = phone
			.sign_in(ADA, None)
			.await
			.set(value!({ "scheme": "Light", "contrast": 0.5 }))
			.await;
		let laptop = laptop.sign_in(ADA, Some(&account)).await;
		let phone = phone.sign_in(ADA, Some(&account)).await;
		let laptop = laptop.sign_in(ADA, Some(&account)).await;
		for device in [&laptop, &phone] {
			device
				.theme()
				.await
				.unwrap()
				.xpect_eq(value!({ "scheme": "Light", "contrast": 1.0 }));
		}
	}

	/// An old laptop opened again puts back the setting it changed in the
	/// morning, over the phone's of the evening, which it keeps for its user
	/// and shows nobody else.
	#[beet_core::test]
	async fn keeps_the_setting_an_old_device_replaced() {
		let account = upstream();
		let scheme = async |device: &Device| {
			device.theme().await.unwrap()["scheme"].clone()
		};
		let lost = async |device: &Device| {
			let mut lost = Vec::new();
			for change in LostChanges::new(device.home()).list().await.unwrap()
			{
				lost.extend(change.lost_fields().unwrap());
			}
			lost
		};
		let laptop = Device::new(&upstream())
			.await
			.sign_in(ADA, Some(&account))
			.await
			.set(value!({ "scheme": "System" }))
			.await;
		let phone = Device::new(&upstream())
			.await
			.sign_in(ADA, Some(&account))
			.await;

		// morning, the laptop out of reach of the server, then closed
		let laptop = laptop
			.sign_in(ADA, None)
			.await
			.set(value!({ "scheme": "Dark" }))
			.await;
		// evening
		let phone = phone.set(value!({ "scheme": "Light" })).await;
		lost(&phone).await.xpect_empty();
		// days later the laptop is opened, and nothing is pressed
		let laptop = laptop.sign_in(ADA, Some(&account)).await;
		scheme(&laptop).await.xpect_eq(Value::str("Dark"));
		let kept = vec![("scheme".into(), Value::str("Light"))];
		lost(&laptop).await.xpect_eq(kept);

		let laptop = laptop.sign_out().await;
		lost(&laptop).await.xpect_empty();
	}

	/// Signed in as a group, what a moderator sets stays on their device,
	/// where the group's others would else wear it.
	#[beet_core::test]
	async fn a_group_keeps_no_home() {
		let account = upstream();
		let pds = Pds::new(EmulatorPds::temp());
		pds.create_home_space().await.unwrap().xpect_true();
		let group = Pds::new(EmulatorPds::temp());
		group
			.group_members(group.did())
			.unwrap()
			.create_space()
			.await
			.unwrap();
		group.create_home_space().await.unwrap().xpect_false();
		let device = Device::new(&upstream())
			.await
			.sign_in_to(group, ADA, Some(&account))
			.await
			.set(value!({ "scheme": "Dark" }))
			.await;
		device.theme().await.xpect_some();
		account.tables().await.unwrap().xpect_empty();
	}

	/// A second account on one device sees none of the first's, nor does
	/// whoever uses it signed out.
	#[beet_core::test]
	async fn keeps_accounts_apart_on_one_device() {
		let (ada, grace) = (upstream(), upstream());
		let device = Device::new(&upstream())
			.await
			.sign_in(ADA, Some(&ada))
			.await
			.set(value!({ "scheme": "Dark" }))
			.await
			.sign_in(GRACE, Some(&grace))
			.await;
		device.theme().await.xpect_none();
		device.is_offered().xpect_false();
		grace
			.scan_all(THEME.as_str(), default())
			.await
			.unwrap()
			.xpect_empty();
		let device = device.sign_out().await;
		device.theme().await.xpect_none();
		device
			.sign_in(ADA, Some(&ada))
			.await
			.theme()
			.await
			.unwrap()
			.xpect_eq(value!({ "scheme": "Dark" }));
	}

	/// What nobody's home holds is offered and never taken unasked: left, it
	/// stays there and the account is asked no more; taken, it goes along and
	/// reaches their server.
	#[beet_core::test]
	async fn offers_what_nobodys_holds() {
		let (ada, grace) = (upstream(), upstream());
		let dark = value!({ "scheme": "Dark" });
		let device = Device::new(&upstream())
			.await
			.set(dark.clone())
			.await
			.sign_in(ADA, Some(&ada))
			.await;
		device.is_offered().xpect_true();
		device.theme().await.xpect_none();
		ada.scan_all(THEME.as_str(), default())
			.await
			.unwrap()
			.xpect_empty();

		let device = device.answer(false).await;
		device.is_offered().xpect_false();
		let device = device.sign_out().await;
		device.theme().await.unwrap().xpect_eq(dark.clone());
		let device = device.sign_in(ADA, Some(&ada)).await;
		device.is_offered().xpect_false();

		let device = device.sign_in(GRACE, Some(&grace)).await;
		device.is_offered().xpect_true();
		let device = device.answer(true).await;
		device.is_offered().xpect_false();
		device.theme().await.unwrap().xpect_eq(dark);
		grace
			.scan_all(THEME.as_str(), default())
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
		// the device's own answer is no record of theirs
		grace
			.tables()
			.await
			.unwrap()
			.into_iter()
			// what the sync itself keeps there
			.filter(|table| table != "org.beet.core.receipt")
			.collect::<Vec<_>>()
			.xpect_eq(vec![SmolStr::from(THEME.as_str())]);
		device.sign_out().await.theme().await.xpect_none();
	}

	/// A permission given on one device is asked for on no other, and revoked
	/// it is refused on both.
	#[beet_core::test]
	async fn permissions_follow_their_account() {
		let account = upstream();
		let shop = PackageAddress::parse("@did:plc:beet/shop").unwrap();
		let profile = Nsid::parse("org.beet.profile").unwrap();
		let permission = Permission::new(&profile, CollectionSource::Home, &[
			PermissionAction::Read,
		])
		.unwrap();
		let laptop = Device::new(&upstream())
			.await
			.sign_in(ADA, Some(&account))
			.await;
		Authorizations::new(laptop.home())
			.authorize(&shop, &[permission.clone()])
			.await
			.unwrap();
		let laptop = laptop.settled().await;
		let phone = Device::new(&upstream())
			.await
			.sign_in(ADA, Some(&account))
			.await;
		Authorizations::new(phone.home())
			.get(&shop)
			.await
			.unwrap()
			.unwrap()
			.permissions
			.xpect_eq(vec![permission]);

		Authorizations::new(phone.home())
			.revoke(&shop, None)
			.await
			.unwrap();
		phone.settled().await;
		let laptop = laptop.sign_in(ADA, Some(&account)).await;
		Authorizations::new(laptop.home())
			.get(&shop)
			.await
			.unwrap()
			.xpect_none();
	}
}
