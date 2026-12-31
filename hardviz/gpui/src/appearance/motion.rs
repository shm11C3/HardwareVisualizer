//! Whether the user turned animations off for the whole system.
//!
//! gpui-base reads it when it is initialized and follows a change on some desktops of
//! Linux. This does the rest: it reads again when the user comes back to the app, and
//! asks the desktops that gpui-base does not understand.

use gpui::{App, Global};

/// The tests have none, because they must not depend on this machine.
struct Followed;

impl Global for Followed {}

pub fn start(cx: &mut App) {
  cx.set_global(Followed);
  #[cfg(target_os = "linux")]
  desktop::read(cx);
}

/// The settings of the system are another window, so the user has just come back from
/// there when something changed.
pub fn read_again(cx: &mut App) {
  if !cx.has_global::<Followed>() {
    return;
  }
  gpui_base::apply_system_reduce_motion(cx);
  #[cfg(target_os = "linux")]
  desktop::read(cx);
}

/// The desktop portal has a key for less motion since version 1.21, which gpui-base
/// follows. Ubuntu 24.04 and older have only the switch for animations of GNOME.
#[cfg(target_os = "linux")]
mod desktop {
  use std::time::Duration;

  use gpui::App;
  use zbus::{OwnedVariant, Variant, connection::Builder};

  const PORTAL: &str = "org.freedesktop.portal.Desktop";

  pub fn read(cx: &App) {
    let animates = cx.background_executor().spawn(async { animates() });
    cx.spawn(async move |cx| match animates.await {
      Ok(Some(animates)) => cx.update(|cx| cx.set_reduce_motion(!animates)),
      Ok(None) => {}
      Err(error) => tracing::info!(%error, "this desktop has no switch for animations"),
    })
    .detach();
  }

  /// `None` where gpui-base reads the newer key.
  fn animates() -> zbus::Result<Option<bool>> {
    zbus::block_on(async {
      let session = Builder::session()
        .method_timeout(Duration::from_secs(2))
        .build()
        .await?;
      let read = async |namespace: &str, key: &str| {
        let interface = Some("org.freedesktop.portal.Settings");
        let path = "/org/freedesktop/portal/desktop";
        let answer = session
          .call_method(Some(PORTAL), path, interface, "Read", &(namespace, key))
          .await?;
        answer.body().deserialize::<OwnedVariant>()
      };
      if read("org.freedesktop.appearance", "reduced-motion")
        .await
        .is_ok()
      {
        return Ok(None);
      }
      let animates = read("org.gnome.desktop.interface", "enable-animations").await?;
      Ok(switch(&animates))
    })
  }

  /// The portal wraps a value once more than it says.
  fn switch(value: &Variant) -> Option<bool> {
    match value {
      Variant::Variant(inner) => switch(inner),
      Variant::Bool(is_on) => Some(*is_on),
      _ => None,
    }
  }

  #[cfg(test)]
  mod tests {
    use zbus::{fdo, interface};

    use super::*;

    struct Portal {
      knows_reduced_motion: bool,
    }

    #[interface(name = "org.freedesktop.portal.Settings")]
    impl Portal {
      fn read(&self, namespace: &str, key: &str) -> fdo::Result<Variant<'static>> {
        match (namespace, key) {
          ("org.freedesktop.appearance", "reduced-motion")
            if self.knows_reduced_motion =>
          {
            Ok(Variant::Variant(Box::new(Variant::U32(1))))
          }
          ("org.gnome.desktop.interface", "enable-animations") => {
            Ok(Variant::Variant(Box::new(Variant::Bool(false))))
          }
          _ => Err(fdo::Error::Failed("Requested setting not found".into())),
        }
      }
    }

    #[test]
    fn an_older_portal_is_asked_for_the_switch_of_gnome() {
      assert!(animates().is_err());
      for (knows_reduced_motion, expected) in [(false, Some(false)), (true, None)] {
        let portal = Portal {
          knows_reduced_motion,
        };
        let desktop = Builder::session()
          .name(PORTAL)
          .serve_at("/org/freedesktop/portal/desktop", portal);
        let _desktop = zbus::block_on(desktop.build()).unwrap();
        assert_eq!(animates().unwrap(), expected);
      }
    }
  }
}
