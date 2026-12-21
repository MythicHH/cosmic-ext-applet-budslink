// SPDX-License-Identifier: Apache-2.0

//! D-Bus client for the BudsLink service (`io.github.maniacx.BudsLink`).
//!
//! BudsLink exposes one `Device` object per connected device. Its `Config` (layout and
//! capabilities) and `State` (live values) properties are JSON strings, and actions are sent
//! with `UiAction(name, value)`. The applet draws whatever those two documents describe, so it
//! has no per-brand code.
//!
//! The protocol follows BudsLink's own documentation (`data/dbus-interfaces` and
//! `src/lib/dataHandler.js` in its source): `HoldService` with a 120 s heartbeat, a
//! `ServiceVersion` check, and `PropertiesChanged` / `DeviceAdded` / `DeviceRemoved` signals.

use std::{num::NonZeroUsize, time::Duration};

use cosmic::iced::{
    futures::{
        channel::mpsc::{unbounded, Sender, UnboundedSender},
        SinkExt, StreamExt,
    },
    stream, Subscription,
};
use serde_json::Value;
use zbus::{message::Type, proxy, Connection, MatchRule, MessageStream, OwnedObjectPath};

const BUS_NAME: &str = "io.github.maniacx.BudsLink";
const CLIENT_ID: &str = "cosmic-ext-applet-budslink";
/// BudsLink asks clients to refresh `HoldService` every 120 s; it drops a client after 135 s.
const HEARTBEAT: Duration = Duration::from_secs(120);
/// Major version of BudsLink's `ServiceVersion` this applet understands.
const SUPPORTED_MAJOR_VERSION: &str = "0";

#[proxy(
    interface = "io.github.maniacx.BudsLink.DeviceManager",
    default_service = "io.github.maniacx.BudsLink",
    default_path = "/io/github/maniacx/BudsLink"
)]
trait Manager {
    fn hold_service(&self, client_id: &str) -> zbus::Result<()>;
    fn service_version(&self) -> zbus::Result<String>;
    fn list_devices(&self) -> zbus::Result<Vec<OwnedObjectPath>>;
}

#[proxy(
    interface = "io.github.maniacx.BudsLink.Device",
    default_service = "io.github.maniacx.BudsLink"
)]
trait Device {
    fn ui_action(&self, action_name: &str, value: i32) -> zbus::Result<()>;

    #[zbus(property)]
    fn alias(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn config(&self) -> zbus::Result<String>;
    #[zbus(property)]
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

    pub fn cfg_i64(&self, key: &str) -> i64 {
        self.config.get(key).and_then(Value::as_i64).unwrap_or(0)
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

/// One `UiAction` call for a device.
#[derive(Debug)]
pub struct UiAction {
    pub path: String,
    pub name: String,
    pub value: i32,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Connected to BudsLink. Actions sent through this channel reach it in order.
    Connected(UnboundedSender<UiAction>),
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

    let version = mgr.service_version().await?;
    if version.split('.').next() != Some(SUPPORTED_MAJOR_VERSION) {
        return Err(zbus::Error::Failure(format!(
            "unsupported BudsLink service version {version}"
        )));
    }

    // PropertiesChanged (device state), DeviceAdded and DeviceRemoved all come from BudsLink.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS_NAME)
        .build()?;
    let mut signals = MessageStream::for_match_rule(rule, &conn, NonZeroUsize::new(64)).await?;

    let (actions_tx, mut actions_rx) = unbounded();
    let _ = tx.send(Event::Connected(actions_tx)).await;
    push(tx, &conn, &mgr).await?;

    let mut heartbeat = tokio::time::interval(HEARTBEAT);
    heartbeat.tick().await; // the first tick is immediate

    loop {
        tokio::select! {
            _ = heartbeat.tick() => mgr.hold_service(CLIENT_ID).await?,
            msg = signals.next() => {
                if msg.is_none() {
                    return Ok(());
                }
                push(tx, &conn, &mgr).await?;
            }
            Some(action) = actions_rx.next() => send_action(&conn, action).await,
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
    // Fresh proxy per read, so don't set up a property cache that would never be reused.
    let proxy = DeviceProxy::builder(conn)
        .path(path)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    Ok(Device {
        path: path.to_string(),
        alias: proxy.alias().await?,
        config: serde_json::from_str(&proxy.config().await?).unwrap_or(Value::Null),
        state: serde_json::from_str(&proxy.state().await?).unwrap_or(Value::Null),
    })
}

async fn send_action(conn: &Connection, action: UiAction) {
    let UiAction { path, name, value } = action;
    if debug() {
        eprintln!("[budslink-applet] UiAction {name} = {value}");
    }
    let result = async {
        let proxy = DeviceProxy::builder(conn)
            .path(path)
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        proxy.ui_action(&name, value).await
    }
    .await;
    if let Err(err) = result {
        eprintln!("{CLIENT_ID}: UiAction {name}={value} failed: {err}");
    }
}
