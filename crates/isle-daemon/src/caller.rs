// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use zbus::message::Header;
use zbus::names::BusName;
use zbus::proxy::CacheProperties;
use zbus::{Connection, fdo};

const SHELL: &str = "org.gnome.Shell";
const ISLAND: &str = "io.github.zickrian.isle.Island";

/// Refuses the call unless it comes from GNOME Shell or the standalone Linux island (`isle-xfce`).
pub async fn shell_only(connection: &Connection, header: &Header<'_>) -> fdo::Result<()> {
    let sender = header.sender().map(|s| s.as_str().to_owned());
    let shell = bus_owner(connection, SHELL).await;
    let island = bus_owner(connection, ISLAND).await;
    if allowed(sender.as_deref(), shell.as_deref())
        || allowed(sender.as_deref(), island.as_deref())
    {
        Ok(())
    } else {
        Err(fdo::Error::AccessDenied(
            "only GNOME Shell or the Isle desktop island may call this".into(),
        ))
    }
}

/// The unique name a well-known bus name has on the bus, if it runs.
async fn bus_owner(connection: &Connection, name: &str) -> Option<String> {
    let dbus = fdo::DBusProxy::builder(connection)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .ok()?;
    let owner = dbus.get_name_owner(BusName::try_from(name).ok()?).await.ok()?;
    Some(owner.as_str().to_owned())
}

/// True when the sender is the allowed client's own bus name; no owner or no sender never passes.
fn allowed(sender: Option<&str>, owner: Option<&str>) -> bool {
    matches!((sender, owner), (Some(sender), Some(owner)) if sender == owner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_shell_gets_in() {
        assert!(allowed(Some(":1.12"), Some(":1.12")));
        assert!(!allowed(Some(":1.40"), Some(":1.12")));
        // No shell (a test session), or a sender the bus did not name: no.
        assert!(!allowed(Some(":1.40"), None));
        assert!(!allowed(None, Some(":1.12")));
    }
}
