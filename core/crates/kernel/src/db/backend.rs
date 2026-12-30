use std::sync::{Arc, Mutex};
#[cfg(test)]
use std::time::Instant;

use super::DbHandle;

mod adapter;
mod core_task;
#[cfg(test)]
mod selective_sync_policy_tests;

pub struct SqliteStorageBackend {
    pub(in crate::db) db: DbHandle,
    device_id: Arc<Mutex<String>>,
    selective_profile: Arc<Mutex<Option<::domain::selective_sync::SelectiveSyncProfile>>>,
    /// Content files being downloaded now, from any peer.
    incoming_files: Arc<Mutex<std::collections::HashSet<String>>>,
    #[cfg(test)]
    test_owner: Option<Arc<tokio::sync::Mutex<super::command::DbOwner>>>,
    /// Stands still where a test put it, so no disk speed ages a file grant.
    #[cfg(test)]
    test_clock: Mutex<Option<Instant>>,
}

impl SqliteStorageBackend {
    /// Opens the production writer actor for file-backed integration tests.
    #[cfg(test)]
    pub async fn open_for_test(db_path: impl Into<String>) -> Result<Self, String> {
        let (db, owner) = DbHandle::open(db_path.into())
            .await
            .map_err(|error| error.to_string())?;
        let mut backend = Self::with_db_handle(db);
        backend.test_owner = Some(Arc::new(tokio::sync::Mutex::new(owner)));
        Ok(backend)
    }

    #[cfg(test)]
    pub async fn shutdown_for_test(&self, deadline: Instant) -> Result<(), String> {
        let owner = self
            .test_owner
            .as_ref()
            .ok_or_else(|| "test backend has no database owner".to_owned())?;
        owner
            .lock()
            .await
            .shutdown(deadline)
            .await
            .map_err(|error| error.to_string())
    }

    #[cfg(test)]
    pub(crate) async fn load_or_generate_iroh_secret_key_for_test(
        &self,
    ) -> Result<::net::iroh::SecretKey, String> {
        crate::iroh_transport::load_or_generate_secret_key_via_actor(&self.db).await
    }

    #[cfg(test)]
    pub(crate) fn set_clock_for_test(&self, now: Instant) {
        *self.test_clock.lock().unwrap() = Some(now);
    }

    fn now(&self) -> std::time::Instant {
        #[cfg(test)]
        if let Some(now) = *self.test_clock.lock().unwrap() {
            return now;
        }
        std::time::Instant::now()
    }

    pub(crate) fn with_db_handle(db: DbHandle) -> Self {
        Self {
            db,
            device_id: Arc::new(Mutex::new(String::new())),
            selective_profile: Arc::new(Mutex::new(None)),
            incoming_files: Default::default(),
            #[cfg(test)]
            test_owner: None,
            #[cfg(test)]
            test_clock: Mutex::new(None),
        }
    }

    /// Set the device id used to stamp HLCs on entities that don't yet carry
    /// one in the version vector. Matches the TS `DelphiStorage` behaviour
    /// (`HLC.now(deviceId)` when `vector[id]` is missing).
    pub fn set_device_id(&self, device_id: &str) -> Result<(), String> {
        // Poison recovery: device_id вЂ” РїСЂРѕСЃС‚РѕР№ String, poison РЅРµРІРѕР·РјРѕР¶РµРЅ РѕС‚
        // sane code path, РЅРѕ Р·Р°С‰РёС‚Р° cheap Рё СЃРѕРіР»Р°СЃРѕРІР°РЅР° СЃ РѕСЃС‚Р°Р»СЊРЅС‹РјРё
        // SqliteStorageBackend lock'Р°РјРё (СЃРј. load_entities / apply_entity).
        let mut guard = self.device_id.lock().unwrap_or_else(|e| e.into_inner());
        *guard = device_id.to_string();
        Ok(())
    }

    pub fn device_id(&self) -> String {
        self.device_id
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}
