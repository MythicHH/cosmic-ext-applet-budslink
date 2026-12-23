// SPDX-License-Identifier: Apache-2.0

use std::{
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use cosmic::{
    app::{Core, Task},
    applet::{menu_button, padded_control},
    cosmic_theme::Spacing,
    iced::{
        futures::channel::mpsc::UnboundedSender, window::Id, Alignment, Length, Limits,
        Subscription,
    },
    surface::action::{app_popup, destroy_popup},
    theme,
    widget::{self, divider, icon, segmented_button, segmented_control, text},
    Element,
};

use crate::dbus::{self, Device, Event, UiAction};
use crate::icons::Icons;

const APP_ID: &str = "com.github.MythicHH.cosmic-ext-applet-budslink";
const PANEL_ICON: &str = "audio-headphones-symbolic";

// Sizes
const HEADER_ICON: u16 = 24;
const BATTERY_ICON: u16 = 28;
const PANEL_ICON_SIZE: f32 = 18.0;
/// Height of the segmented controls, and of the tooltip overlay laid over them.
const CONTROL_HEIGHT: f32 = 32.0;
/// Space between a tooltip bubble and the control it points at.
const TOOLTIP_GAP: u16 = 8;
/// BudsLink's own slider sends its first value at once, then at most one per second.
const SLIDER_THROTTLE: Duration = Duration::from_secs(1);
/// How long a slider commit may hide the device's reported value before trusting
/// the report anyway. Confirmations normally arrive well under a second.
const SLIDER_COMMIT_TIMEOUT: Duration = Duration::from_secs(10);
/// libcosmic pins popups to this width.
const POPUP_WIDTH: f32 = 360.0;

type Col<'a> = widget::Column<'a, Message, cosmic::Theme>;

pub struct BudsLink {
    core: Core,
    popup: Option<Id>,
    devices: Vec<Device>,
    icons: Icons,
    /// Segmented selectors keyed by "<device path>|<action name>".
    selectors: HashMap<String, Selector>,
    /// The slider currently being dragged.
    drag: Option<Drag>,
    /// Slider commits still waiting for the device to report them back, keyed by
    /// (device path, box number). BudsLink only updates a slider's state value
    /// after the earbuds confirm the new level, so without this the popup renders
    /// from stale state the moment the user lets go and the slider snaps back.
    pending: HashMap<(String, u8), Pending>,
    /// Channel to the D-Bus task; `None` while BudsLink is not connected.
    actions: Option<UnboundedSender<UiAction>>,
}

struct Drag {
    path: String,
    boxn: u8,
    value: i32,
    /// Last value sent to BudsLink, and when.
    sent: Option<i32>,
    last_sent: Option<Instant>,
}

/// A slider value the user committed, held until the device reports back.
struct Pending {
    /// The value the user committed.
    value: i32,
    /// The device's reported value when the commit was made. While the report
    /// still matches this anchor the commit is in flight; once it changes, the
    /// device has caught up (or settled on a different level itself) and the
    /// pending value is dropped in favour of the report.
    anchor: i32,
    /// When the commit was made; bounds how long `value` may hide the report.
    since: Instant,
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
    SliderSet {
        path: String,
        boxn: u8,
        value: i32,
    },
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
    pos: i32,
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
                pending: HashMap::new(),
                actions: None,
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
            Message::Dbus(Event::Connected(tx)) => self.actions = Some(tx),
            Message::Dbus(Event::Devices(devices)) => self.refresh(devices),
            Message::Dbus(Event::Offline) => {
                self.actions = None;
                self.refresh(Vec::new());
            }
            Message::Action { path, name, value } => self.send(&path, vec![(name, value)]),
            Message::Select { key, entity } => {
                let Some(selector) = self.selectors.get_mut(&key) else {
                    return Task::none();
                };
                let Some(choice) = selector.model.data::<Choice>(entity).cloned() else {
                    return Task::none();
                };
                // Instant feedback; the real state follows over D-Bus.
                selector.model.activate(entity);
                self.send(&choice.path, vec![(choice.action, choice.pos)]);
            }
            Message::SliderMoved { path, boxn, value } => {
                if !self
                    .drag
                    .as_ref()
                    .is_some_and(|d| d.path == path && d.boxn == boxn)
                {
                    self.send(&path, vec![(format!("box{boxn}SliderIsDragging"), 1)]);
                    self.drag = Some(Drag {
                        path: path.clone(),
                        boxn,
                        value,
                        sent: None,
                        last_sent: None,
                    });
                }
                let mut due = None;
                if let Some(d) = self.drag.as_mut() {
                    d.value = value;
                    let ready = d.last_sent.map_or(true, |t| t.elapsed() >= SLIDER_THROTTLE);
                    if ready && d.sent != Some(value) {
                        d.sent = Some(value);
                        d.last_sent = Some(Instant::now());
                        due = Some(value);
                    }
                }
                if let Some(value) = due {
                    self.send(&path, vec![(format!("box{boxn}SliderValue"), value)]);
                }
            }
            Message::SliderReleased => {
                if let Some(d) = self.drag.take() {
                    // Same order as BudsLink's own slider: the final value, then "not dragging"
                    // (some drivers reset the slider to the device's value at that point).
                    let mut actions = Vec::new();
                    if d.sent != Some(d.value) {
                        actions.push((format!("box{}SliderValue", d.boxn), d.value));
                    }
                    actions.push((format!("box{}SliderIsDragging", d.boxn), 0));
                    self.send(&d.path, actions);
                    // Keep the user's value on screen until the device reports back;
                    // the state value is stale until the earbuds confirm the level.
                    let anchor = self
                        .devices
                        .iter()
                        .find(|dev| dev.path == d.path)
                        .map_or(0, |dev| {
                            dev.state_i64(&format!("box{}SliderValue", d.boxn)) as i32
                        });
                    self.pending.insert(
                        (d.path, d.boxn),
                        Pending {
                            value: d.value,
                            anchor,
                            since: Instant::now(),
                        },
                    );
                }
            }
            Message::SliderSet { path, boxn, value } => {
                // Same commit as a slider release: tell BudsLink the new level, then keep
                // showing it until the device reports back (the state value lags the earbuds).
                self.send(&path, vec![(format!("box{boxn}SliderValue"), value)]);
                let anchor = self
                    .devices
                    .iter()
                    .find(|dev| dev.path == path)
                    .map_or(0, |dev| {
                        dev.state_i64(&format!("box{boxn}SliderValue")) as i32
                    });
                self.pending.insert(
                    (path, boxn),
                    Pending {
                        value,
                        anchor,
                        since: Instant::now(),
                    },
                );
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        // Panel icon = the device's own BudsLink icon, if it can be found.
        let handle = self
            .devices
            .first()
            .and_then(|d| d.cfg_str("commonIcon"))
            .and_then(|name| self.icons.get(&name));
        let button = match handle {
            Some(h) => {
                // Draw the icon ourselves (recoloured to the panel foreground like a symbolic
                // icon) inside libcosmic's standard applet button.
                let size = Length::Fixed(PANEL_ICON_SIZE);
                let glyph = icon::icon(h)
                    .class(theme::Svg::Custom(Rc::new(|theme: &cosmic::Theme| {
                        cosmic::iced::widget::svg::Style {
                            color: Some(theme.cosmic().on_bg_color().into()),
                        }
                    })))
                    .width(size)
                    .height(size);
                self.core.applet.button_from_element(glyph, true)
            }
            None => self.core.applet.icon_button(PANEL_ICON),
        }
        .on_press_down(Message::TogglePopup);

        // Autosize keeps the applet window exactly as big as its button, so the panel
        // doesn't reserve extra space around it.
        self.core.applet.autosize_window(button).into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Message> {
        self.popup_view()
    }
}

impl BudsLink {
    /// Queue `UiAction`s for a device; they are delivered in order over the D-Bus connection.
    fn send(&self, path: &str, actions: Vec<(String, i32)>) {
        if let Some(tx) = &self.actions {
            for (name, value) in actions {
                let _ = tx.unbounded_send(UiAction {
                    path: path.to_owned(),
                    name,
                    value,
                });
            }
        }
    }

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
        // Drop slider commits once the device reports a new value (or the
        // timeout expires); while a commit's anchor is still what the device
        // reports, keep holding the committed value in the popup.
        self.pending.retain(|(path, boxn), p| {
            self.devices
                .iter()
                .find(|dev| &dev.path == path)
                .map_or(false, |dev| {
                    let stored = dev.state_i64(&format!("box{boxn}SliderValue")) as i32;
                    stored == p.anchor && p.since.elapsed() < SLIDER_COMMIT_TIMEOUT
                })
        });
    }

    /// Options with a BudsLink icon show only the icon, the rest show their name.
    fn build_selector(&self, d: &Device, action: &str, items: Vec<Item>) -> Selector {
        // 1-based position of the active option; 0 means BudsLink has not reported one yet
        // (some drivers only report after the first change), so nothing is selected.
        let active = d.state_i64(action) as i32;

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
                pos: item.pos,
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
            space_xxs,
            space_s,
            space_m,
            ..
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
            content = self.device_view(content, device, space_xxs, space_s, space_m);
        }

        self.core.applet.popup_container(content).into()
    }

    fn device_view<'a>(
        &'a self,
        mut col: Col<'a>,
        d: &'a Device,
        space_xxs: u16,
        space_s: u16,
        space_m: u16,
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
                let mut label = battery_label(d, i).to_owned();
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

        // Noise control toggle group.
        let title = d.cfg_str("toggle1Title");
        if let Some(block) = self.selector_view(d, "toggle1State", title, space_xxs) {
            col = col.push(padded_control(block));
        }

        // The options box's slider is the ambient mode control; it belongs to the noise
        // control section, so it sits directly under that toggle group.
        let boxn = d.state_i64("optionsBoxVisible").clamp(0, 4) as u8;
        if let Some(block) = self.slider_view(d, boxn, space_xxs) {
            // Same horizontal inset as the segmented controls (which are wrapped in
            // padded_control), but without its vertical padding, so the slider keeps
            // the sections above and below it close together.
            col = col.push(
                widget::container(block)
                    .padding([0, space_m])
                    .width(Length::Fill),
            );
        }

        // Conversation awareness toggle group.
        let title = d.cfg_str("toggle2Title");
        if let Some(block) = self.selector_view(d, "toggle2State", title, space_xxs) {
            col = col.push(padded_control(block));
        }

        // Options box (check buttons / radio buttons); the slider moved up to noise control.
        if boxn > 0 {
            for kind in d.cfg_list(&format!("optionsBox{boxn}")) {
                match kind.as_str() {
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
        for i in 1..=d.cfg_i64("labelIndicatorEnabled").clamp(0, 3) {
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

    /// Segmented control for one mode group. For icon-only options the selected option's name
    /// is shown next to the title and every option gets a hover tooltip.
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
            .width(Length::Fill)
            .into();

        // Clip to the control's own bounds so a selected item can never draw outside it.
        let control: Element<'a, Message> = widget::container(control)
            .width(Length::Fill)
            .clip(true)
            .into();

        // Icon-only options get their name as a tooltip: a transparent row of cells, one per
        // item and exactly as wide and tall as the item underneath, laid over the control.
        let control: Element<'a, Message> = if selector.has_icons {
            let cells: Vec<Element<'a, Message>> = selector
                .labels
                .iter()
                .map(|label| {
                    widget::tooltip(
                        widget::container(widget::Row::new())
                            .width(Length::Fill)
                            .height(Length::Fixed(CONTROL_HEIGHT)),
                        text::body(label.clone()),
                        widget::tooltip::Position::Top,
                    )
                    .gap(TOOLTIP_GAP)
                    .into()
                })
                .collect();
            let overlay = widget::Row::with_children(cells)
                .width(Length::Fill)
                .height(Length::Fixed(CONTROL_HEIGHT));
            cosmic::iced::widget::stack(vec![control, overlay.into()])
                .width(Length::Fill)
                .height(Length::Fixed(CONTROL_HEIGHT))
                .into()
        } else {
            control
        };

        let mut block = widget::Column::new().width(Length::Fill).spacing(space_xxs);
        if title.is_some() || selector.has_icons {
            let mut head = widget::Row::new()
                .width(Length::Fill)
                .align_y(Alignment::Center);
            head = head.push(text::caption(title.unwrap_or_default()).width(Length::Fill));
            if selector.has_icons {
                head = head.push(text::caption(active_label));
            }
            block = block.push(head);
        }
        Some(block.push(control))
    }

    /// The options box's slider is the ambient mode control. Its buttons step the level
    /// between the 0, 50 and 100 stops: left for less ambient noise, right for more.
    fn slider_view<'a>(&'a self, d: &'a Device, boxn: u8, space_xxs: u16) -> Option<Col<'a>> {
        if boxn == 0
            || !d
                .cfg_list(&format!("optionsBox{boxn}"))
                .iter()
                .any(|k| k == "slider")
        {
            return None;
        }

        let stored = d.state_i64(&format!("box{boxn}SliderValue")) as i32;
        let value = match &self.drag {
            Some(drag) if drag.path == d.path && drag.boxn == boxn => drag.value,
            // Not dragging: keep a just-committed value on screen until
            // the device reports back (see `pending`).
            None => self
                .pending
                .get(&(d.path.clone(), boxn))
                .map_or(stored, |p| p.value),
            Some(_) => stored,
        };

        let path = d.path.clone();
        let mut block = widget::Column::new().spacing(space_xxs);
        // Header row: the slider's title with the current level to its right, the same
        // layout the other controls use for their captions.
        let mut head = widget::Row::new()
            .width(Length::Fill)
            .align_y(Alignment::Center);
        let title = d.cfg_str(&format!("box{boxn}SliderTitle"));
        head = head.push(text::caption(title.unwrap_or_default()).width(Length::Fill));
        let level = if value < 50 {
            "Less noise"
        } else if value == 50 {
            ""
        } else {
            "More noise"
        };
        head = head.push(text::caption(level));
        block = block.push(head);

        let mut row = widget::Row::new()
            .width(Length::Fill)
            .align_y(Alignment::Center);
        // Small icon buttons with hover tooltips (the icon-button builder shows its
        // tooltip on hover only).
        let minus = widget::button::icon(icon::from_name("list-remove-symbolic").symbolic(true))
            .icon_size(12)
            .tooltip("Less noise")
            .on_press(Message::SliderSet {
                path: path.clone(),
                boxn,
                value: slider_step(value, false),
            });
        row = row.push(minus);
        // The drag callback takes its own copy of the path; the two step buttons borrow
        // the original.
        let slider_path = path.clone();
        row = row.push(
            widget::slider(0..=100, value, move |v| Message::SliderMoved {
                path: slider_path.clone(),
                boxn,
                value: v,
            })
            .on_release(Message::SliderReleased)
            .width(Length::Fill),
        );
        let plus = widget::button::icon(icon::from_name("list-add-symbolic").symbolic(true))
            .icon_size(12)
            .tooltip("More noise")
            .on_press(Message::SliderSet {
                path: path.clone(),
                boxn,
                value: slider_step(value, true),
            });
        row = row.push(plus);
        block = block.push(row);
        Some(block)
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

/// BudsLink numbers earbud batteries 1 = left, 2 = right, 3 = case in every driver; a device
/// with a single battery (headphones) only has battery 1.
fn battery_label(d: &Device, index: u8) -> &'static str {
    match index {
        1 if d.cfg_str("battery2Icon").is_none() => "Battery",
        1 => "Left",
        2 => "Right",
        _ => "Case",
    }
}

/// The ambient slider's buttons snap the level to the 0, 50 and 100 stops. `more` steps
/// toward 100 (more ambient noise); otherwise toward 0 (less). Neither passes the ends.
fn slider_step(value: i32, more: bool) -> i32 {
    if more {
        if value < 50 {
            50
        } else {
            100
        }
    } else if value > 50 {
        50
    } else {
        0
    }
}
