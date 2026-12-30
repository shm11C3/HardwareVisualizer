/*
This file includes code adapted from Tauri documentation:

- Repository: tauri-apps/tauri-docs (MIT)
- Source: tauri-docs/src/content/docs/plugin/updater.mdx (6b2a2ecc631b69fedaa4187f895a5d632f6b4ed0)

Copyright (c) 2020-2023 Tauri Programme within the Commons Conservancy
Licensed under the MIT License. See THIRD_PARTY_NOTICES.md for the full text.

*/

pub mod app_updates {
  use crate::services::update_service;
  use crate::{log_debug, log_error, log_info};
  use hardviz_core::utils::sync::lock_unpoisoned;
  use serde::Serialize;
  use specta;
  use std::future::Future;
  use std::sync::Mutex;
  use tauri;
  use tauri::utils::{config::BundleType, platform::bundle_type};
  use tauri_plugin_updater::{Update, UpdaterExt};

  #[derive(Debug, Serialize, specta::Type)]
  pub enum UpdaterError {
    NoPendingUpdate,
    Updater(String),
    RestartRequired(String),
  }

  impl std::fmt::Display for UpdaterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      match self {
        UpdaterError::NoPendingUpdate => write!(f, "there is no pending update"),
        UpdaterError::Updater(msg) => write!(f, "{msg}"),
        UpdaterError::RestartRequired(msg) => write!(f, "{msg}"),
      }
    }
  }

  impl std::error::Error for UpdaterError {}

  impl From<tauri_plugin_updater::Error> for UpdaterError {
    fn from(e: tauri_plugin_updater::Error) -> Self {
      UpdaterError::Updater(e.to_string())
    }
  }
  #[derive(Clone, Serialize, specta::Type)]
  #[serde(tag = "event", content = "data", rename_all = "camelCase")]
  pub enum DownloadEvent {
    #[serde(rename_all = "camelCase")]
    Started {
      content_length: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Progress {
      chunk_length: String,
    },
    Finished,
  }

  #[derive(Debug, Serialize, specta::Type)]
  #[serde(rename_all = "camelCase")]
  pub struct UpdateMetadata {
    version: String,
    current_version: String,
    notes: Option<String>,
    pub_date: Option<String>,
  }

  pub struct PendingUpdate(pub Mutex<Option<Update>>);

  /// Whether pacman owns the installed files. The updater plugin has no pacman
  /// installer: it would fall back to the AppImage and overwrite the packaged
  /// executable with it.
  fn is_pacman_managed(bundle: Option<BundleType>) -> bool {
    bundle == Some(BundleType::Pacman)
  }

  ///
  /// Fetch available update metadata
  ///
  #[tauri::command]
  pub async fn fetch_update(
    app: tauri::AppHandle,
    pending: tauri::State<'_, PendingUpdate>,
  ) -> Result<Option<UpdateMetadata>, UpdaterError> {
    // Avoid updater popups/noise during development.
    // In debug builds we skip the updater check entirely.
    if cfg!(debug_assertions) {
      *lock_unpoisoned(&pending.0) = None;
      return Ok(None);
    }

    if is_pacman_managed(bundle_type()) {
      log_info!("skipped: managed by pacman", "fetch_update", None::<&str>);
      *lock_unpoisoned(&pending.0) = None;
      return Ok(None);
    }

    let update = app
      .updater_builder()
      .endpoints(update_service::update_endpoints(&app))?
      .build()?
      .check()
      .await?;

    let meta = update.as_ref().map(|u| UpdateMetadata {
      version: u.version.clone(),
      current_version: u.current_version.clone(),
      notes: u.body.clone(),
      pub_date: u.date.map(|d| d.to_string()),
    });

    log_debug!(
      "get metadata",
      "fetch_update",
      meta.as_ref().map(|m| format!("{:?}", m)).as_deref()
    );

    *lock_unpoisoned(&pending.0) = update;
    Ok(meta)
  }

  /// Whether 2.x runs on this system. Where it does not, 1.x is the last version.
  #[tauri::command]
  pub fn is_v2_supported() -> bool {
    update_service::system_supports_v2()
  }

  ///
  /// Install the pending update
  ///
  #[tauri::command]
  pub async fn install_update(
    _app_handle: tauri::AppHandle,
    pending_update: tauri::State<'_, PendingUpdate>,
    on_event: tauri::ipc::Channel<DownloadEvent>,
  ) -> Result<(), UpdaterError> {
    log_info!("start", "install_update", None::<&str>);

    let Some(update) = lock_unpoisoned(&pending_update.0).take() else {
      log_error!("no_pending_update", "install_update", None::<&str>);
      return Err(UpdaterError::NoPendingUpdate);
    };

    let mut started = false;

    let bytes = update
      .download(
        |chunk_length, content_length| {
          if !started {
            log_info!(
              "started",
              "install_update",
              content_length.map(|c| c.to_string())
            );

            let _ = on_event.send(DownloadEvent::Started {
              content_length: content_length.map(|c| c.to_string()), // Specta does not support u64
            });
            started = true;
          }

          let _ = on_event.send(DownloadEvent::Progress {
            chunk_length: chunk_length.to_string(),
          });
        },
        || {
          log_info!("finished", "install_update", None::<&str>);
          let _ = on_event.send(DownloadEvent::Finished);
        },
      )
      .await?;

    // Windows exits the process as soon as the installer starts. Ask the App
    // lifecycle owner to drain producers and close the native owner before handoff.
    let shutdown = async {
      #[cfg(target_os = "windows")]
      crate::lifecycle::prepare_for_update_install(&_app_handle)
        .await
        .map_err(UpdaterError::Updater)?;
      Ok::<(), UpdaterError>(())
    };
    install_after_shutdown(
      shutdown,
      || update_service::install_update(&update, &bytes).map_err(UpdaterError::Updater),
      cfg!(target_os = "windows"),
    )
    .await?;

    Ok(())
  }

  async fn install_after_shutdown<Shutdown, Install>(
    shutdown: Shutdown,
    install: Install,
    workers_stopped_before_handoff: bool,
  ) -> Result<(), UpdaterError>
  where
    Shutdown: Future<Output = Result<(), UpdaterError>>,
    Install: FnOnce() -> Result<(), UpdaterError>,
  {
    shutdown.await.map_err(|error| {
      UpdaterError::after_handoff_failure(
        "app shutdown failed",
        error,
        workers_stopped_before_handoff,
      )
    })?;
    install().map_err(|error| {
      UpdaterError::after_handoff_failure(
        "installer handoff failed",
        error,
        workers_stopped_before_handoff,
      )
    })
  }

  impl UpdaterError {
    fn after_handoff_failure(
      stage: &str,
      error: Self,
      workers_stopped_before_handoff: bool,
    ) -> Self {
      let message = format!("{stage}: {error}");
      if workers_stopped_before_handoff {
        Self::RestartRequired(message)
      } else {
        Self::Updater(message)
      }
    }
  }

  #[cfg(test)]
  mod install_tests {
    use super::{UpdaterError, install_after_shutdown, is_pacman_managed};
    use tauri::utils::config::BundleType;
    use tokio::sync::oneshot;

    #[test]
    fn only_a_pacman_install_skips_the_updater() {
      assert!(is_pacman_managed(Some(BundleType::Pacman)));
      for bundle in [
        Some(BundleType::AppImage),
        Some(BundleType::Deb),
        Some(BundleType::Rpm),
        Some(BundleType::Msi),
        None,
      ] {
        assert!(!is_pacman_managed(bundle));
      }
    }

    #[tokio::test]
    async fn waits_for_shutdown_before_handing_off_to_the_installer() {
      let (shutdown_started_tx, shutdown_started_rx) = oneshot::channel();
      let (finish_shutdown_tx, finish_shutdown_rx) = oneshot::channel();
      let (installer_handoff_tx, installer_handoff_rx) = oneshot::channel();

      let install = install_after_shutdown(
        async move {
          let _ = shutdown_started_tx.send(());
          let _ = finish_shutdown_rx.await;
          Ok(())
        },
        move || {
          let _ = installer_handoff_tx.send(());
          Ok(())
        },
        true,
      );
      tokio::pin!(install);
      tokio::pin!(installer_handoff_rx);

      tokio::select! {
        shutdown_started = shutdown_started_rx => {
          shutdown_started.expect("shutdown should start before installation");
        }
        result = &mut install => panic!("installer returned before shutdown started: {result:?}"),
        handoff = &mut installer_handoff_rx => {
          panic!("installer ran before shutdown started: {handoff:?}");
        }
      }
      assert!(installer_handoff_rx.as_mut().get_mut().try_recv().is_err());

      finish_shutdown_tx
        .send(())
        .expect("shutdown should still be waiting");
      assert!(install.await.is_ok());
      installer_handoff_rx
        .await
        .expect("installer should run after shutdown completes");
    }

    #[tokio::test]
    async fn shutdown_failure_requires_restart_and_refuses_installer_handoff() {
      let mut installer_called = false;
      let result = install_after_shutdown(
        async { Err(UpdaterError::Updater("database close failed".into())) },
        || {
          installer_called = true;
          Ok(())
        },
        true,
      )
      .await;

      assert!(matches!(
        result,
        Err(UpdaterError::RestartRequired(message))
          if message == "app shutdown failed: database close failed"
      ));
      assert!(!installer_called);
    }

    #[tokio::test]
    async fn installer_failure_requires_restart_after_workers_stopped() {
      let result = install_after_shutdown(
        async { Ok(()) },
        || Err(UpdaterError::Updater("installer launch failed".into())),
        true,
      )
      .await;

      assert!(matches!(
        result,
        Err(UpdaterError::RestartRequired(message))
          if message == "installer handoff failed: installer launch failed"
      ));
    }

    #[tokio::test]
    async fn installer_failure_without_stopped_workers_does_not_require_restart() {
      let result = install_after_shutdown(
        async { Ok(()) },
        || Err(UpdaterError::Updater("installer launch failed".into())),
        false,
      )
      .await;

      assert!(matches!(
        result,
        Err(UpdaterError::Updater(message))
          if message == "installer handoff failed: installer launch failed"
      ));
    }
  }
}

#[cfg(test)]
mod tests {
  /// Keys `tauri-plugin-updater` reads. The plugin ignores unknown keys, so a
  /// misspelled or Tauri v1 key silently falls back to the plugin default
  /// (#2212). Update these lists when a plugin upgrade adds a key we use.
  const UPDATER_KEYS: &[&str] = &[
    "allowDowngrades",
    "dangerousAcceptInvalidCerts",
    "dangerousAcceptInvalidHostnames",
    "dangerousInsecureTransportProtocol",
    "endpoints",
    "pubkey",
    "requireSignedVersion",
    "windows",
  ];
  const UPDATER_WINDOWS_KEYS: &[&str] = &["installMode", "installerArgs"];

  fn updater_config() -> serde_json::Value {
    let config: serde_json::Value =
      serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    config["plugins"]["updater"].clone()
  }

  #[test]
  fn updater_config_only_uses_keys_the_plugin_reads() {
    let updater = updater_config();
    for key in updater.as_object().expect("plugins.updater").keys() {
      assert!(
        UPDATER_KEYS.contains(&key.as_str()),
        "plugins.updater.{key} is not read by tauri-plugin-updater"
      );
    }
    for key in updater["windows"]
      .as_object()
      .expect("plugins.updater.windows")
      .keys()
    {
      assert!(
        UPDATER_WINDOWS_KEYS.contains(&key.as_str()),
        "plugins.updater.windows.{key} is not read by tauri-plugin-updater"
      );
    }
  }

  /// Updates stay passive: the MSI runs without its UI sequence, so an update
  /// never offers or runs External Component Setup (ADR 0024).
  #[test]
  fn updater_installs_windows_updates_in_passive_mode() {
    let config: tauri_plugin_updater::Config =
      serde_json::from_value(updater_config()).expect("plugin parses the config");
    let windows = config.windows.expect("plugins.updater.windows");
    assert_eq!(format!("{:?}", windows.install_mode), "Passive");
    assert_eq!(updater_config()["windows"]["installMode"], "passive");
  }
}
