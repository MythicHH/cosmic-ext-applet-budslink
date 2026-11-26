// SPDX-License-Identifier: GPL-3.0-only

use std::{collections::HashMap, rc::Rc};

use cosmic::{
    app::{Core, Task},
    applet::{menu_button, padded_control},
    cosmic_theme::Spacing,
    iced::{window::Id, Alignment, Length, Limits, Subscription},
    surface::action::{app_popup, destroy_popup},
    theme,
    widget::{self, divider, icon, segmented_button, segmented_control, text},
    Element,
};

use crate::dbus::{self, Device, Event};
use crate::icons::Icons;

pub const APP_ID: &str = "com.github.MythicHH.cosmic-ext-applet-budslink";
const PANEL_ICON: &str = "audio-headphones-symbolic";

/// BudsLink toggle/radio positions are 1-based in `State` (0 = nothing reported yet), and
/// `UiAction` takes the same numbering. If the buttons come out off by one on some device,
/// change this to 0.
const BUTTON_INDEX_BASE: i32 = 1;

// --- Sizes (previous look; tweak here) ---
const HEADER_ICON: u16 = 24;
const BATTERY_ICON: u16 = 28;
/// Font size of mode titles like "Noise Control". None = libcosmic's caption size.
const TITLE_FONT_SIZE: Option<f32> = None;

/// Space between a tooltip bubble and the control it points at.
const TOOLTIP_GAP: u16 = 8;

/// Popup width. libcosmic's popup_container and get_popup_settings both pin popups to 360.
const POPUP_WIDTH: f32 = 360.0;

/// Panel icon size in px. None = libcosmic's suggested size for full-colour icons, which is
/// larger than the symbolic size and matches BudsLink's glyphs (they have padding built in).
const PANEL_ICON_SIZE: Option<u16> = Some(16);

/// Use libcosmic's own divider lines between segmented-control items.
///
/// libcosmic's horizontal control splits the width evenly without subtracting the 1 px
/// dividers it then draws, so with them on the last item runs (items - 1) px past the
/// control's edge. By default they are off and the applet draws identical dividers itself in
/// the overlay on top of the control, which keeps the geometry exact.
const STOCK_DIVIDERS: bool = true;

/// Height of the segmented controls (and of the tooltip overlay on top of them).
const CONTROL_HEIGHT: f32 = 32.0;

type Col<'a> = widget::Column<'a, Message, cosmic::Theme>;

pub struct BudsLink {
    core: Core,
    popup: Option<Id>,
    devices: Vec<Device>,
    icons: Icons,
    /// Segmented selectors keyed by "<device path>|<action name>".
    selectors: HashMap<String, Selector>,
    /// (device path, options box number, value) while a slider is being dragged.
    drag: Option<(String, u8, i32)>,
}

#[derive(Debug, Clone)]
pub enum Message {
    TogglePopup,
    PopupClosed(Id),
    Dbus(Event),
    Action {
        path: String,
        name: String,
        value: i32,
    },
    Select {
        key: String,
        entity: segmented_button::Entity,
    },
    SliderMoved {
        path: String,
        boxn: u8,
        value: i32,
    },
    SliderReleased,
    Noop,
}

/// One option of a selector: 1-based position, text, optional BudsLink icon name.
struct Item {
    pos: i32,
    label: String,
    icon: Option<String>,
}

/// Payload stored on every segmented-control item.
#[derive(Debug, Clone)]
struct Choice {
    path: String,
    action: String,
    value: i32,
    label: String,
}

struct Selector {
    model: segmented_button::SingleSelectModel,
    /// Option names in order (used for tooltips).
    labels: Vec<String>,
    has_icons: bool,
}

impl cosmic::Application for BudsLink {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _flags: Self::Flags) -> (Self, Task<Message>) {
        (
            Self {
                core,
                popup: None,
                devices: Vec::new(),
                icons: Icons::new(),
                selectors: HashMap::new(),
                drag: None,
            },
            Task::none(),
        )
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }

    fn subscription(&self) -> Subscription<Message> {
        dbus::subscription().map(Message::Dbus)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::TogglePopup => {
                return if let Some(id) = self.popup.take() {
                    cosmic::task::message(cosmic::Action::Surface(destroy_popup(id)))
                } else {
                    let new_id = Id::unique();
                    self.popup = Some(new_id);
                    let popup = app_popup::<BudsLink>(
                        |_state: &BudsLink| Default::default(),
                        move |state: &mut BudsLink| {
                            let mut settings = state.core.applet.get_popup_settings(
                                state.core.main_window_id().unwrap(),
                                new_id,
                                None,
                                None,
                                None,
                            );
                            settings.positioner.size_limits = Limits::NONE
                                .min_height(1.0)
                                .min_width(POPUP_WIDTH)
                                .max_width(POPUP_WIDTH)
                                .max_height(1080.0);
                            settings
                        },
                        Some(Box::new(|state: &BudsLink| {
                            state.popup_view().map(cosmic::Action::App)
                        })),
                    );
                    cosmic::task::message(cosmic::Action::Surface(popup))
                };
            }
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                    // Don't leave BudsLink thinking a slider is still being dragged.
                    if self.drag.is_some() {
                        return self.update(Message::SliderReleased);
                    }
                }
            }
            Message::Dbus(Event::Devices(devices)) => self.refresh(devices),
            Message::Dbus(Event::Offline) => self.refresh(Vec::new()),
            Message::Action { path, name, value } => {
                return send(path, vec![(name, value)]);
            }
            Message::Select { key, entity } => {
                let Some(selector) = self.selectors.get_mut(&key) else {
                    return Task::none();
                };
                let Some(choice) = selector.model.data::<Choice>(entity).cloned() else {
                    return Task::none();
                };
                // Instant feedback; the real state follows over D-Bus.
                selector.model.activate(entity);
                return send(choice.path, vec![(choice.action, choice.value)]);
            }
            Message::SliderMoved { path, boxn, value } => {
                let first = self.drag.is_none();
                self.drag = Some((path.clone(), boxn, value));
                if first {
                    return send(path, vec![(format!("box{boxn}SliderIsDragging"), 1)]);
                }
            }
            Message::SliderReleased => {
                if let Some((path, boxn, value)) = self.drag.take() {
                    return send(
                        path,
                        vec![
                            (format!("box{boxn}SliderValue"), value),
                            (format!("box{boxn}SliderIsDragging"), 0),
                        ],
                    );
                }
            }
            Message::Noop => {}
        }
        Task::none()
    }

    fn view(&self) -> Element<Message> {
        // Panel icon = the device's own BudsLink icon, if it can be found.
        let handle = self
            .devices
            .first()
            .and_then(|d| d.cfg_str("commonIcon"))
            .and_then(|name| self.icons.get(&name));
        let button = match handle {
            Some(h) => {
                // icon_button_from_handle would use the small *symbolic* size. Draw the icon
                // larger ourselves, recoloured to the panel foreground like a symbolic icon,
                // inside libcosmic's standard applet button.
                let size = f32::from(
                    PANEL_ICON_SIZE.unwrap_or_else(|| self.core.applet.suggested_size(false).0),
                );
                let glyph = icon::icon(h)
                    .class(theme::Svg::Custom(Rc::new(|theme: &cosmic::Theme| {
                        cosmic::iced::widget::svg::Style {
                            color: Some(theme.cosmic().on_bg_color().into()),
                        }
                    })))
                    .width(Length::Fixed(size))
                    .height(Length::Fixed(size));
                self.core.applet.button_from_element(glyph, true)
            }
            None => self.core.applet.icon_button(PANEL_ICON),
        }
        .on_press_down(Message::TogglePopup);

        // Autosize keeps the applet window exactly as big as its button, so the panel
        // doesn't reserve extra space around it.
        self.core.applet.autosize_window(button).into()
    }

    fn view_window(&self, _id: Id) -> Element<Message> {
        self.popup_view()
    }
}

fn send(path: String, actions: Vec<(String, i32)>) -> Task<Message> {
    cosmic::task::future(async move {
        dbus::send_actions(path, actions).await;
        Message::Noop
    })
}

impl BudsLink {
    /// Store new device data, load every icon it references, rebuild the selectors.
    fn refresh(&mut self, devices: Vec<Device>) {
        for d in &devices {
            if let Some(map) = d.config.as_object() {
                for (key, value) in map {
                    if key.contains("Icon") {
                        if let Some(name) = value.as_str().filter(|s| !s.is_empty()) {
                            self.icons.load(name);
                        }
                    }
                }
            }
        }

        let mut selectors = HashMap::new();
        for d in &devices {
            for n in 1..=2u8 {
                if !d.state_bool(&format!("toggle{n}Visible")) {
                    continue;
                }
                let items = toggle_items(d, n);
                if !items.is_empty() {
                    let action = format!("toggle{n}State");
                    let selector = self.build_selector(d, &action, items);
                    selectors.insert(format!("{}|{action}", d.path), selector);
                }
            }
            let boxn = d.state_i64("optionsBoxVisible").clamp(0, 4) as u8;
            if boxn > 0
                && d.cfg_list(&format!("optionsBox{boxn}"))
                    .iter()
                    .any(|k| k == "radio-button")
            {
                let items = radio_items(d, boxn);
                if !items.is_empty() {
                    let action = format!("box{boxn}RadioButtonState");
                    let selector = self.build_selector(d, &action, items);
                    selectors.insert(format!("{}|{action}", d.path), selector);
                }
            }
        }

        self.selectors = selectors;
        self.devices = devices;
    }

    /// Options with a BudsLink icon show only the icon, the rest show their name.
    fn build_selector(&self, d: &Device, action: &str, items: Vec<Item>) -> Selector {
        let reported = d.state_i64(action) as i32;
        // 0 (or an unknown value) means the device hasn't reported a choice yet; show the
        // first option as selected instead of leaving the control looking empty.
        let active = if items.iter().any(|i| i.pos == reported) {
            reported
        } else {
            items.first().map_or(0, |i| i.pos)
        };

        let mut builder = segmented_button::SingleSelectModel::builder();
        let mut labels = Vec::new();
        let mut has_icons = false;
        for item in items {
            labels.push(item.label.clone());
            let handle = item.icon.as_deref().and_then(|n| self.icons.get(n));
            has_icons |= handle.is_some();
            let choice = Choice {
                path: d.path.clone(),
                action: action.to_owned(),
                value: item.pos - 1 + BUTTON_INDEX_BASE,
                label: item.label.clone(),
            };
            let is_active = item.pos == active;
            let label = item.label;
            builder = builder.insert(move |b| {
                let b = match handle {
                    Some(h) => b.icon(icon::icon(h)),
                    None => b.text(label),
                };
                let b = b.data(choice);
                if is_active {
                    b.activate()
                } else {
                    b
                }
            });
        }
        Selector {
            model: builder.build(),
            labels,
            has_icons,
        }
    }

    fn popup_view(&self) -> Element<'_, Message> {
        let Spacing {
            space_xxs, space_s, ..
        } = theme::active().cosmic().spacing;

        let mut content: Col<'_> = widget::Column::new()
            .width(Length::Fill)
            .padding([8, 0])
            .spacing(space_xxs);

        if self.devices.is_empty() {
            content = content.push(padded_control(
                widget::Column::new()
                    .spacing(space_xxs)
                    .push(text::heading("No compatible device connected"))
                    .push(text::caption(
                        "Connect supported earbuds and BudsLink will pick them up automatically.",
                    )),
            ));
        }

        for (i, device) in self.devices.iter().enumerate() {
            if i > 0 {
                content = content.push(padded_control(divider::horizontal::default()));
            }
            content = self.device_view(content, device, space_xxs, space_s);
        }

        self.core.applet.popup_container(content).into()
    }

    fn device_view<'a>(
        &'a self,
        mut col: Col<'a>,
        d: &'a Device,
        space_xxs: u16,
        space_s: u16,
    ) -> Col<'a> {
        // Batteries: configured parts, and the subset worth showing right now.
        let configured: Vec<u8> = (1..=3)
            .filter(|i| d.cfg_str(&format!("battery{i}Icon")).is_some())
            .collect();
        let visible: Vec<u8> = configured
            .iter()
            .copied()
            .filter(|i| {
                let status = d.state_str(&format!("battery{i}Status"));
                is_reported(&status) || d.cfg_bool(&format!("battery{i}ShowOnDisconnect"))
            })
            .collect();

        // Header: device icon + name (+ overall level for devices without per-part batteries)
        let mut title = widget::Column::new()
            .spacing(space_xxs)
            .width(Length::Fill)
            .push(text::heading(d.alias.clone()));
        let overall = d.state_i64("computedBatteryLevel");
        if configured.is_empty() && overall > 0 {
            title = title.push(text::caption(format!("{overall}%")));
        }
        let mut header = widget::Row::new()
            .width(Length::Fill)
            .spacing(space_s)
            .align_y(Alignment::Center);
        if let Some(h) = d.cfg_str("commonIcon").and_then(|n| self.icons.get(&n)) {
            header = header.push(icon::icon(h).size(HEADER_ICON));
        }
        col = col.push(padded_control(header.push(title)));

        // Battery cells: icon / percentage / label
        if !visible.is_empty() {
            let mut row = widget::Row::new().width(Length::Fill).spacing(space_s);
            for i in visible {
                let level = d.state_i64(&format!("battery{i}Level")).clamp(0, 100);
                let status = d.state_str(&format!("battery{i}Status"));
                let value = if is_reported(&status) {
                    format!("{level}%")
                } else {
                    "–".to_owned()
                };

                let mut cell = widget::Column::new()
                    .width(Length::Fill)
                    .align_x(Alignment::Center)
                    .spacing(space_xxs);
                // One icon per cell: BudsLink's part icon, or a COSMIC battery icon as fallback.
                let part_icon = match d
                    .cfg_str(&format!("battery{i}Icon"))
                    .and_then(|n| self.icons.get(&n))
                {
                    Some(h) => icon::icon(h).size(BATTERY_ICON),
                    None => icon::from_name(battery_icon(level, &status))
                        .size(BATTERY_ICON)
                        .symbolic(true)
                        .icon(),
                };
                let mut label = battery_label(d, i, configured.len());
                if status == "charging" {
                    label.push_str(" · charging");
                }
                cell = cell
                    .push(part_icon)
                    .push(text::body(value))
                    .push(text::caption(label));
                row = row.push(cell);
            }
            col = col.push(padded_control(row));
        }

        // Toggle groups (noise control, conversation awareness, …)
        for n in 1..=2u8 {
            let title = d.cfg_str(&format!("toggle{n}Title"));
            if let Some(block) =
                self.selector_view(d, &format!("toggle{n}State"), title, space_xxs)
            {
                col = col.push(padded_control(block));
            }
        }

        // Options box (slider / check buttons / radio buttons)
        let boxn = d.state_i64("optionsBoxVisible").clamp(0, 4) as u8;
        if boxn > 0 {
            for kind in d.cfg_list(&format!("optionsBox{boxn}")) {
                match kind.as_str() {
                    "slider" => {
                        let stored = d.state_i64(&format!("box{boxn}SliderValue")) as i32;
                        let value = match &self.drag {
                            Some((p, b, v)) if *p == d.path && *b == boxn => *v,
                            _ => stored,
                        };
                        let path = d.path.clone();
                        let mut block = widget::Column::new().spacing(space_xxs);
                        if let Some(title) = d.cfg_str(&format!("box{boxn}SliderTitle")) {
                            block = block.push(text::caption(title));
                        }
                        block = block.push(
                            widget::slider(0..=100, value, move |v| Message::SliderMoved {
                                path: path.clone(),
                                boxn,
                                value: v,
                            })
                            .on_release(Message::SliderReleased)
                            .width(Length::Fill),
                        );
                        col = col.push(padded_control(block));
                    }
                    "check-button" => {
                        for (idx, title) in d
                            .cfg_list(&format!("box{boxn}CheckButton"))
                            .into_iter()
                            .enumerate()
                        {
                            let key = format!("box{boxn}CheckButton{}State", idx + 1);
                            let on = d.state_i64(&key) != 0;
                            let path = d.path.clone();
                            col = col.push(padded_control(
                                widget::toggler(on)
                                    .label(title)
                                    .on_toggle(move |v| Message::Action {
                                        path: path.clone(),
                                        name: key.clone(),
                                        value: v as i32,
                                    })
                                    .width(Length::Fill),
                            ));
                        }
                    }
                    "radio-button" => {
                        let title = d.cfg_str(&format!("box{boxn}RadioTitle"));
                        if let Some(block) = self.selector_view(
                            d,
                            &format!("box{boxn}RadioButtonState"),
                            title,
                            space_xxs,
                        ) {
                            col = col.push(padded_control(block));
                        }
                    }
                    _ => {}
                }
            }
        }

        // Info labels (e.g. ear detection)
        for i in 1..=3 {
            let label = d.state_str(&format!("labelIndicator{i}"));
            if !label.is_empty() {
                col = col.push(padded_control(text::caption(label)));
            }
        }

        // Opens BudsLink's own configuration window for this device
        if d.cfg_bool("showSettingsButton") {
            col = col.push(padded_control(divider::horizontal::default()));
            col = col.push(
                menu_button(text::body("Device settings…")).on_press(Message::Action {
                    path: d.path.clone(),
                    name: "settingsButtonClicked".into(),
                    value: 0,
                }),
            );
        }

        col
    }

    /// Segmented control for one mode group. Icon-only options get hover tooltips (a
    /// transparent row of tooltip areas laid over the control), and the selected option's
    /// name is shown next to the title.
    fn selector_view<'a>(
        &'a self,
        d: &'a Device,
        action: &str,
        title: Option<String>,
        space_xxs: u16,
    ) -> Option<Col<'a>> {
        let key = format!("{}|{action}", d.path);
        let selector = self.selectors.get(&key)?;
        let active_label = selector
            .model
            .data::<Choice>(selector.model.active())
            .map(|c| c.label.clone())
            .unwrap_or_default();

        let control: Element<'a, Message> = segmented_control::horizontal(&selector.model)
            .on_activate(move |entity| Message::Select {
                key: key.clone(),
                entity,
            })
            .button_height(CONTROL_HEIGHT as u16)
            .dividers(STOCK_DIVIDERS)
            .width(Length::Fill)
            .into();

        // Clip to the control's own bounds so a selected item can never draw outside it.
        let control: Element<'a, Message> = widget::container(control)
            .width(Length::Fill)
            .clip(true)
            .into();

        // Overlay on top of the control: one cell per item, exactly as wide and tall as the
        // item underneath. It draws the dividers (the control's own are off, see
        // STOCK_DIVIDERS) and, for icon-only options, shows the option's name as a tooltip.
        let last = selector.labels.len().saturating_sub(1);
        let cells: Vec<Element<'a, Message>> = selector
            .labels
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let mut cell = widget::Row::new()
                    .width(Length::Fill)
                    .height(Length::Fixed(CONTROL_HEIGHT))
                    .push(widget::container(widget::Row::new()).width(Length::Fill));
                if i < last && !STOCK_DIVIDERS {
                    cell = cell.push(divider::vertical::default());
                }
                if selector.has_icons {
                    widget::tooltip(
                        cell,
                        text::body(label.clone()),
                        widget::tooltip::Position::Top,
                    )
                    .gap(TOOLTIP_GAP)
                    .into()
                } else {
                    cell.into()
                }
            })
            .collect();
        let overlay = widget::Row::with_children(cells)
            .width(Length::Fill)
            .height(Length::Fixed(CONTROL_HEIGHT));
        let control: Element<'a, Message> = cosmic::iced::widget::stack(vec![control, overlay.into()])
            .width(Length::Fill)
            .height(Length::Fixed(CONTROL_HEIGHT))
            .into();

        let mut block = widget::Column::new().width(Length::Fill).spacing(space_xxs);
        if title.is_some() || selector.has_icons {
            let mut head = widget::Row::new()
                .width(Length::Fill)
                .align_y(Alignment::Center);
            let mut title_text = text::caption(title.unwrap_or_default());
            let mut active_text = text::caption(active_label);
            if let Some(size) = TITLE_FONT_SIZE {
                title_text = title_text.size(size);
                active_text = active_text.size(size);
            }
            head = head.push(title_text.width(Length::Fill));
            if selector.has_icons {
                head = head.push(active_text);
            }
            block = block.push(head);
        }
        Some(block.push(control))
    }
}

fn toggle_items(d: &Device, n: u8) -> Vec<Item> {
    (1..=4)
        .filter_map(|b| {
            let name = d.cfg_str(&format!("toggle{n}Button{b}Name"));
            let icon = d.cfg_str(&format!("toggle{n}Button{b}Icon"));
            if name.is_none() && icon.is_none() {
                return None;
            }
            Some(Item {
                pos: b,
                label: name.unwrap_or_else(|| b.to_string()),
                icon,
            })
        })
        .collect()
}

fn radio_items(d: &Device, boxn: u8) -> Vec<Item> {
    d.cfg_list(&format!("box{boxn}RadioButton"))
        .into_iter()
        .enumerate()
        .map(|(i, label)| Item {
            pos: i as i32 + 1,
            label,
            icon: None,
        })
        .collect()
}

fn is_reported(status: &str) -> bool {
    matches!(status, "charging" | "discharging")
}

fn battery_icon(level: i64, status: &str) -> String {
    if !is_reported(status) {
        return "battery-missing-symbolic".to_owned();
    }
    let bucket = ((level + 5) / 10 * 10).min(100);
    if status == "charging" {
        format!("battery-level-{bucket}-charging-symbolic")
    } else {
        format!("battery-level-{bucket}-symbolic")
    }
}

/// BudsLink doesn't send labels, so infer from the icon name, then from position.
/// Devices with a single battery (headphones, some earbuds) just get "Battery".
fn battery_label(d: &Device, index: u8, configured: usize) -> String {
    let icon = d
        .cfg_str(&format!("battery{index}Icon"))
        .unwrap_or_default()
        .to_lowercase();
    if icon.contains("left") {
        "Left".into()
    } else if icon.contains("right") {
        "Right".into()
    } else if icon.contains("case") {
        "Case".into()
    } else if configured == 1 {
        "Battery".into()
    } else if configured == 3 {
        ["Left", "Right", "Case"][index as usize - 1].into()
    } else {
        format!("Battery {index}")
    }
}
