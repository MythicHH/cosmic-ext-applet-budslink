// SPDX-License-Identifier: Apache-2.0

mod app;
mod dbus;
mod icons;

fn main() -> cosmic::iced::Result {
    cosmic::applet::run::<app::BudsLink>(())
}
