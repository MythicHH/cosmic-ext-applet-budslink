// SPDX-License-Identifier: GPL-3.0-only

//! D-Bus client for the BudsLink service (`io.github.maniacx.BudsLink`).
//!
//! BudsLink exposes one `Device` object per connected device. Its `Config` (layout and
//! capabilities) and `State` (live values) properties are JSON strings, and actions are sent
//! with `UiAction(name, value)`. The applet draws whatever those two documents describe, so it
//! has no per-brand code.

use std::{num::NonZeroUsize, time::Duration};

use cosmic::iced::{
    futures::{channel::mpsc::Sender, FutureExt, SinkExt, StreamExt},
    stream, Subscription,
};
use serde_json::Value;
use zbus::{message::Type, proxy, Connection, MatchRule, MessageStream, OwnedObjectPath};

const BUS_NAME: &str = "io.github.maniacx.BudsLink";
const CLIENT_ID: &str = "cosmic-ext-applet-budslink";
/// BudsLink wants a `HoldService` refresh at least every 120 s.
const HEARTBEAT: Duration = Duration::from_secs(100);

#[proxy(
    interface = "io.github.maniacx.BudsLink.DeviceManager",
    default_service = "io.github.maniacx.BudsLink",
    default_path = "/io/github/maniacx/BudsLink"
)]
trait Manager {
    fn hold_service(&self, client_id: &str) -> zbus::Result<()>;
    fn list_devices(&self) -> zbus::Result<Vec<OwnedObjectPath>>;
}

#[proxy(
    interface = "io.github.maniacx.BudsLink.Device",
    default_service = "io.github.maniacx.BudsLink"
)]
trait Device {
    fn ui_action(&self, action_name: &str, value: i32) -> zbus::Result<()>;

    // BudsLink emits PropertiesChanged by hand, so never trust the proxy cache.
    #[zbus(property(emits_changed_signal = "false"))]
    fn alias(&self) -> zbus::Result<String>;
    #[zbus(property(emits_changed_signal = "false"))]
    fn config(&self) -> zbus::Result<String>;
    #[zbus(property(emits_changed_signal = "false"))]
    fn state(&self) -> zbus::Result<String>;
}

/// Snapshot of one device.
#[derive(Debug, Clone)]
pub struct Device {
    pub path: String,
    pub alias: String,
    pub config: Value,
    pub state: Value,
}

impl Device {
    /// Non-empty string from Config (BudsLink uses null or "" for "disabled").
    pub fn cfg_str(&self, key: &str) -> Option<String> {
        self.config
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }

    pub fn cfg_bool(&self, key: &str) -> bool {
        self.config.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn cfg_list(&self, key: &str) -> Vec<String> {
        let list = self.config.get(key).and_then(Value::as_array);
        list.into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    }

    pub fn state_i64(&self, key: &str) -> i64 {
        self.state.get(key).and_then(Value::as_i64).unwrap_or(0)
    }

    pub fn state_bool(&self, key: &str) -> bool {
        self.state.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn state_str(&self, key: &str) -> String {
        self.state
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    Devices(Vec<Device>),
    /// BudsLink is unreachable.
    Offline,
}

/// `BUDSLINK_APPLET_DEBUG=1` prints the raw device documents and every action sent.
fn debug() -> bool {
    std::env::var_os("BUDSLINK_APPLET_DEBUG").is_some()
}

pub fn subscription() -> Subscription<Event> {
    Subscription::run_with("budslink-dbus", |_| {
        stream::channel(16, |mut tx| async move {
            loop {
                if let Err(err) = session(&mut tx).await {
                    eprintln!("{CLIENT_ID}: {err}");
                }
                let _ = tx.send(Event::Offline).await;
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        })
    })
}

async fn session(tx: &mut Sender<Event>) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    let mgr = ManagerProxy::new(&conn).await?;

    // Also starts BudsLink through D-Bus activation if it is not running yet.
    mgr.hold_service(CLIENT_ID).await?;

    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS_NAME)
        .build()?;
    let mut signals = MessageStream::for_match_rule(rule, &conn, NonZeroUsize::new(64)).await?;

    push(tx, &conn, &mgr).await?;

    let mut heartbeat = tokio::time::interval(HEARTBEAT);
    heartbeat.tick().await; // the first tick is immediate

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                mgr.hold_service(CLIENT_ID).await?;
                push(tx, &conn, &mgr).await?;
            }
            msg = signals.next() => {
                if msg.is_none() {
                    return Ok(());
                }
                // Coalesce bursts (BudsLink already debounces to ~200 ms).
                tokio::time::sleep(Duration::from_millis(150)).await;
                while signals.next().now_or_never().flatten().is_some() {}
                push(tx, &conn, &mgr).await?;
            }
        }
    }
}

async fn push(
    tx: &mut Sender<Event>,
    conn: &Connection,
    mgr: &ManagerProxy<'_>,
) -> zbus::Result<()> {
    let mut paths = mgr.list_devices().await?;
    paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));

    let mut devices = Vec::new();
    for path in paths {
        // A device can vanish between ListDevices and the reads: skip it, don't reset.
        match read_device(conn, &path).await {
            Ok(device) => {
                if debug() {
                    eprintln!(
                        "[budslink-applet] {}\n  config: {}\n  state:  {}",
                        device.path, device.config, device.state
                    );
                }
                devices.push(device);
            }
            Err(err) => eprintln!("{CLIENT_ID}: skipping {path}: {err}"),
        }
    }
    let _ = tx.send(Event::Devices(devices)).await;
    Ok(())
}

async fn read_device(conn: &Connection, path: &OwnedObjectPath) -> zbus::Result<Device> {
    let proxy = DeviceProxy::builder(conn).path(path).build().await?;
    Ok(Device {
        path: path.to_string(),
        alias: proxy.alias().await?,
        config: serde_json::from_str(&proxy.config().await?).unwrap_or(Value::Null),
        state: serde_json::from_str(&proxy.state().await?).unwrap_or(Value::Null),
    })
}

/// Send one or more `UiAction`s to a device, in order.
pub async fn send_actions(path: String, actions: Vec<(String, i32)>) {
    let Ok(conn) = Connection::session().await else {
        return;
    };
    let Ok(proxy) = DeviceProxy::builder(&conn).path(path).build().await else {
        return;
    };
    for (name, value) in actions {
        if debug() {
            eprintln!("[budslink-applet] UiAction {name} = {value}");
        }
        if let Err(err) = proxy.ui_action(&name, value).await {
            eprintln!("{CLIENT_ID}: UiAction {name}={value} failed: {err}");
        }
    }
}
