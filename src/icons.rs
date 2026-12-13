// SPDX-License-Identifier: GPL-3.0-only

//! Loads BudsLink's own SVG icons (the `bbm-*-symbolic.svg` set) so the applet shows
//! exactly the same icons as the BudsLink app.
//!
//! Config values from BudsLink are bare names, so each one is tried as-is and with the
//! `bbm-…-symbolic` decoration. Both the Flatpak and native installs are searched.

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
            dirs: find_icon_dirs(),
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
        let base = name.trim_end_matches(".svg");
        let candidates = [
            base.to_owned(),
            format!("bbm-{base}-symbolic"),
            format!("bbm-{base}"),
            format!("{base}-symbolic"),
        ];
        for dir in &self.dirs {
            for cand in &candidates {
                if let Ok(bytes) = fs::read(dir.join(format!("{cand}.svg"))) {
                    let mut handle = icon::from_svg_bytes(bytes);
                    handle.symbolic = true; // follow the panel/theme foreground colour
                    return Some(handle);
                }
            }
        }
        None
    }
}

fn find_icon_dirs() -> Vec<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));

    let mut out = Vec::new();

    // Flatpak (system and per-user installs)
    let mut roots = vec![PathBuf::from("/var/lib/flatpak")];
    if let Some(data) = &data_home {
        roots.push(data.join("flatpak"));
    }
    for root in roots {
        let files = root.join("app").join(APP_ID).join("current/active/files");
        walk(&files, 9, &mut out);
    }

    // Native installs
    let mut native = vec![
        PathBuf::from("/usr/share").join(APP_ID).join(ACTIONS),
        PathBuf::from("/usr/local/share").join(APP_ID).join(ACTIONS),
        PathBuf::from("/usr/share").join(ACTIONS),
    ];
    if let Some(data) = &data_home {
        native.push(data.join(APP_ID).join(ACTIONS));
        native.push(data.join(ACTIONS));
    }
    out.extend(native.into_iter().filter(|p| p.is_dir()));

    out
}

fn walk(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if path.ends_with("hicolor/scalable/actions") {
            out.push(path);
        } else if !matches!(
            path.file_name().and_then(|n| n.to_str()),
            Some("lib" | "lib64" | "bin" | "locale")
        ) {
            walk(&path, depth - 1, out);
        }
    }
}
