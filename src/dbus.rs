// SPDX-License-Identifier: GPL-3.0-only

//! D-Bus client for the BudsLink service (`io.github.maniacx.BudsLink`).
//!
//! BudsLink exposes a `DeviceManager` at `/io/github/maniacx/BudsLink` and one `Device`
//! object per connected device. `Config` (layout / capabilities) and `State` (live values)
//! are JSON strings, and actions are sent with `UiAction(s, i)`. Everything the applet
//! draws comes from those two JSON documents, so it is brand-agnostic.

use std::{
    num::NonZeroUsize,
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use cosmic::iced::{
    futures::{channel::mpsc::Sender, FutureExt, SinkExt, StreamExt},
    stream, Subscription,
};
use serde_json::Value;
use zbus::{message::Type, proxy, Connection, MatchRule, MessageStream, OwnedObjectPath};

const BUS_NAME: &str = "io.github.maniacx.BudsLink";
const FLATPAK_ID: &str = "io.github.maniacx.BudsLink";
const CLIENT_ID: &str = "cosmic-ext-applet-budslink";
/// BudsLink expects a `HoldService` refresh at least every 120 s.
const HEARTBEAT: Duration = Duration::from_secs(100);
/// Do not try to launch BudsLink more often than this.
const LAUNCH_COOLDOWN: Duration = Duration::from_secs(60);

static LAST_LAUNCH: Mutex<Option<Instant>> = Mutex::new(None);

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

/// Snapshot of one device. `config` = capabilities/layout, `state` = live values.
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub path: String,
    pub alias: String,
    pub config: Value,
    pub state: Value,
}

impl Device {
    /// Non-empty string from Config (BudsLink uses null / "" for "disabled").
    pub fn cfg_str(&self, key: &str) -> Option<String> {
        self.config
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }

    pub fn cfg_bool(&self, key: &str) -> bool {
        self.config
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn cfg_list(&self, key: &str) -> Vec<String> {
        self.config
            .get(key)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn state_i64(&self, key: &str) -> i64 {
        self.state.get(key).and_then(Value::as_i64).unwrap_or(0)
    }

    pub fn state_bool(&self, key: &str) -> bool {
        self.state
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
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
    /// Service unreachable; the applet shows its empty state.
    Offline,
}

pub fn subscription() -> Subscription<Event> {
    Subscription::run_with("budslink-dbus", |_| {
        stream::channel(16, |mut tx| async move {
            loop {
                if let Err(err) = session(&mut tx).await {
                    eprintln!("cosmic-ext-applet-budslink: {err}");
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

    hold(&mgr).await?;

    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS_NAME)
        .build()?;
    let mut signals =
        MessageStream::for_match_rule(rule, &conn, NonZeroUsize::new(64)).await?;

    push(tx, &conn, &mgr).await?;

    let mut heartbeat = tokio::time::interval(HEARTBEAT);
    heartbeat.tick().await; // first tick is immediate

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

/// `HoldService` doubles as the "start BudsLink" call (D-Bus activation). If activation is
/// not available, launch BudsLink as a background service ourselves (rate limited).
async fn hold(mgr: &ManagerProxy<'_>) -> zbus::Result<()> {
    if mgr.hold_service(CLIENT_ID).await.is_ok() {
        return Ok(());
    }
    launch_service();
    tokio::time::sleep(Duration::from_secs(3)).await;
    mgr.hold_service(CLIENT_ID).await
}

fn launch_service() {
    {
        let mut last = LAST_LAUNCH.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < LAUNCH_COOLDOWN) {
            return;
        }
        *last = Some(Instant::now());
    }
    let spawn = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    };
    // Flatpak first, then a natively installed build.
    if !spawn("flatpak", &["run", FLATPAK_ID, "--gapplication-service"]) {
        spawn("budslink", &["--gapplication-service"]);
    }
}

async fn push(
    tx: &mut Sender<Event>,
    conn: &Connection,
    mgr: &ManagerProxy<'_>,
) -> zbus::Result<()> {
    let debug = std::env::var_os("BUDSLINK_APPLET_DEBUG").is_some();
    let mut paths = mgr.list_devices().await?;
    paths.sort_by(|a, b| a.as_str().cmp(b.as_str()));

    let mut devices = Vec::new();
    for path in paths {
        // A device can vanish between ListDevices and the reads: skip it, don't reset.
        match read_device(conn, &path).await {
            Ok(device) => {
                if debug {
                    eprintln!(
                        "[budslink-applet] {}\n  config: {}\n  state:  {}",
                        device.path, device.config, device.state
                    );
                }
                devices.push(device);
            }
            Err(err) => eprintln!("cosmic-ext-applet-budslink: skipping {path}: {err}"),
        }
    }
    let _ = tx.send(Event::Devices(devices)).await;
    Ok(())
}

async fn read_device(conn: &Connection, path: &OwnedObjectPath) -> zbus::Result<Device> {
    let proxy = DeviceProxy::builder(conn).path(path).build().await?;
    let (alias, config, state) = (proxy.alias().await?, proxy.config().await?, proxy.state().await?);
    Ok(Device {
        path: path.to_string(),
        alias,
        config: serde_json::from_str(&config).unwrap_or(Value::Null),
        state: serde_json::from_str(&state).unwrap_or(Value::Null),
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
        if let Err(err) = proxy.ui_action(&name, value).await {
            eprintln!("cosmic-ext-applet-budslink: UiAction {name}={value} failed: {err}");
        }
    }
}
