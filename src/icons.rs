// SPDX-License-Identifier: Apache-2.0

//! Loads BudsLink's own SVG icons so the applet shows exactly what BudsLink shows.
//!
//! BudsLink installs its icons as `icons/hicolor/scalable/actions/bbm-*-symbolic.svg` under its
//! data directory. Config values come in two forms (see `dataHandler.js`): bare names such as
//! `earbuds-stem-left` (`commonIcon`, `battery*Icon`), which map to `bbm-<name>-symbolic.svg`,
//! and full icon names such as `bbm-anc-on-symbolic` (`toggle*Button*Icon`).
//!
//! Flatpak does not export these icons to the host, so the BudsLink Flatpak's own files are
//! searched as well as the regular XDG data directories (native installs).

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use cosmic::widget::icon;

const APP_ID: &str = "io.github.maniacx.BudsLink";
const ACTIONS: &str = "icons/hicolor/scalable/actions";

pub struct Icons {
    dirs: Vec<PathBuf>,
    cache: HashMap<String, Option<icon::Handle>>,
}

impl Icons {
    pub fn new() -> Self {
        Self {
            dirs: icon_dirs(),
            cache: HashMap::new(),
        }
    }

    /// Resolve and cache `name` (call from `update`, never from `view`).
    pub fn load(&mut self, name: &str) {
        if !self.cache.contains_key(name) {
            let handle = self.resolve(name);
            self.cache.insert(name.to_owned(), handle);
        }
    }

    pub fn get(&self, name: &str) -> Option<icon::Handle> {
        self.cache.get(name)?.clone()
    }

    fn resolve(&self, name: &str) -> Option<icon::Handle> {
        let file = if name.starts_with("bbm-") {
            format!("{name}.svg")
        } else {
            format!("bbm-{name}-symbolic.svg")
        };
        let bytes = self.dirs.iter().find_map(|dir| fs::read(dir.join(&file)).ok())?;
        let mut handle = icon::from_svg_bytes(bytes);
        handle.symbolic = true; // follow the theme's foreground colour
        Some(handle)
    }
}

fn icon_dirs() -> Vec<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));
    let data_dirs = std::env::var_os("XDG_DATA_DIRS")
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());

    let flatpak = |root: PathBuf| {
        root.join("app")
            .join(APP_ID)
            .join("current/active/files/share")
    };
    let mut share = vec![flatpak(PathBuf::from("/var/lib/flatpak"))];
    if let Some(home) = data_home {
        share.push(flatpak(home.join("flatpak")));
        share.push(home);
    }
    share.extend(std::env::split_paths(&data_dirs));

    share
        .into_iter()
        .map(|dir| dir.join(ACTIONS))
        .filter(|dir| dir.is_dir())
        .collect()
}
