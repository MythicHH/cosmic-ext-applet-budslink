// SPDX-License-Identifier: GPL-3.0-only

//! Loads BudsLink's own SVG icons (the `bbm-*-symbolic.svg` set) so the applet shows exactly
//! what the BudsLink app shows. Config values are bare names, so each one is tried as-is and
//! with the `bbm-…-symbolic` decoration. The Flatpak and native installs are searched.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use cosmic::widget::icon;

const APP_ID: &str = "io.github.maniacx.BudsLink";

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
            for candidate in &candidates {
                if let Ok(bytes) = fs::read(dir.join(format!("{candidate}.svg"))) {
                    let mut handle = icon::from_svg_bytes(bytes);
                    handle.symbolic = true; // follow the theme's foreground colour
                    return Some(handle);
                }
            }
        }
        None
    }
}

/// Every `hicolor/scalable/actions` directory inside a BudsLink install.
fn find_icon_dirs() -> Vec<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));

    let flatpak = |root: PathBuf| root.join("app").join(APP_ID).join("current/active/files");
    let mut roots = vec![
        flatpak(PathBuf::from("/var/lib/flatpak")),
        PathBuf::from("/usr/share").join(APP_ID),
        PathBuf::from("/usr/local/share").join(APP_ID),
    ];
    if let Some(data) = data_home {
        roots.push(flatpak(data.join("flatpak")));
    }

    let mut dirs = Vec::new();
    for root in roots {
        walk(&root, 9, &mut dirs);
    }
    dirs
}

fn walk(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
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
