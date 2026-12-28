//! Neutral model shared with the UI (docs/contrato-ui.md). Nothing here knows the mouse's bytes.

use serde::{Deserialize, Serialize};

pub const BUTTON_COUNT: usize = 6;
pub const STAGE_COUNT: usize = 6;
pub const MAX_PROFILES: usize = 30;
const MAX_NAME_CHARS: usize = 40;
const MAX_KEY_USAGE: u32 = 0xA4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DpiStage {
    pub x: u32,
    pub y: u32,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Light {
    pub effect: String,
    pub brightness: u32,
    pub speed: u32,
    pub color: String,
}

impl Default for Light {
    fn default() -> Self {
        Self {
            effect: "breathing".into(),
            brightness: 4,
            speed: 2,
            color: "#ff0000".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    Mouse,
    Dpi,
    Media,
    System,
    Light,
    Keyboard,
    Fire,
    Macro,
    #[default]
    Off,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Action {
    pub kind: ActionKind,
    pub code: String,
    /// Keyboard: 1 Ctrl, 2 Shift, 4 Alt, 8 Win (sum).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mods: Option<u32>,
    /// Keyboard: HID usage; 0 means "modifiers only".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub macro_id: Option<String>,
}

impl Action {
    pub fn new(kind: ActionKind, code: &str) -> Self {
        Self {
            kind,
            code: code.into(),
            ..Self::default()
        }
    }

    /// What each physical button does on a mouse fresh from the factory.
    pub fn factory(index: usize) -> Self {
        match index {
            0 => Self::new(ActionKind::Mouse, "left"),
            1 => Self::new(ActionKind::Mouse, "right"),
            2 => Self::new(ActionKind::Mouse, "middle"),
            3 => Self::new(ActionKind::Mouse, "back"),
            4 => Self::new(ActionKind::Mouse, "forward"),
            5 => Self::new(ActionKind::Dpi, "loop"),
            _ => Self::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub index: usize,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Step {
    Key { down: bool, key: u8 },
    Mouse { down: bool, button: MouseButton },
    Delay { ms: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LoopMode {
    #[default]
    Count,
    UntilRelease,
    UntilAnyKey,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Loop {
    pub mode: LoopMode,
    pub count: u32,
}

impl Default for Loop {
    fn default() -> Self {
        Self {
            mode: LoopMode::Count,
            count: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Macro {
    pub id: String,
    pub name: String,
    #[serde(rename = "loop")]
    pub repeat: Loop,
    pub steps: Vec<Step>,
}

impl Macro {
    /// Presses and releases; waits do not take an event of their own in the mouse.
    pub fn event_count(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| !matches!(s, Step::Delay { .. }))
            .count()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub polling_rate_hz: u32,
    pub active_dpi_index: usize,
    pub dpi_stage_count: usize,
    pub dpi_stages: Vec<DpiStage>,
    pub lod_mm: u32,
    pub debounce_ms: u32,
    pub sleep_seconds: u32,
    pub motion_sync: bool,
    pub ripple_control: bool,
    pub angle_snapping: bool,
    pub high_speed_mode: bool,
    pub scroll_reverse: bool,
    pub move_wakeup: bool,
    pub light_off_on_move: bool,
    pub light: Light,
    pub buttons: Vec<Button>,
    pub macros: Vec<Macro>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: "default".into(),
            name: "Perfil principal".into(),
            polling_rate_hz: 1000,
            active_dpi_index: 1,
            dpi_stage_count: STAGE_COUNT,
            dpi_stages: factory_stages(),
            lod_mm: 1,
            debounce_ms: 8,
            sleep_seconds: 300,
            motion_sync: false,
            ripple_control: false,
            angle_snapping: false,
            high_speed_mode: false,
            scroll_reverse: false,
            move_wakeup: false,
            light_off_on_move: false,
            light: Light::default(),
            buttons: factory_buttons(),
            macros: Vec::new(),
        }
    }
}

fn factory_stages() -> Vec<DpiStage> {
    [
        (400, "#ff0000"),
        (800, "#00ff00"),
        (1200, "#0000ff"),
        (1600, "#00ffff"),
        (2400, "#ffff00"),
        (3200, "#800080"),
    ]
    .iter()
    .map(|&(dpi, color)| DpiStage {
        x: dpi,
        y: dpi,
        color: color.into(),
    })
    .collect()
}

pub fn factory_buttons() -> Vec<Button> {
    (0..BUTTON_COUNT)
        .map(|index| Button {
            index,
            action: Action::factory(index),
        })
        .collect()
}

impl Profile {
    pub fn action(&self, index: usize) -> Action {
        self.buttons
            .iter()
            .find(|b| b.index == index)
            .map(|b| b.action.clone())
            .unwrap_or_else(|| Action::factory(index))
    }

    pub fn macro_by_id(&self, id: &str) -> Option<&Macro> {
        self.macros.iter().find(|m| m.id == id)
    }

    /// Forces every value into what the connected mouse accepts. Profiles come from the UI, from
    /// the settings file and from imported files, so none of them is trusted.
    pub fn sanitize(&mut self, caps: &Caps) {
        self.name = clean_name(&self.name, "Perfil");
        if !is_safe_id(&self.id) {
            self.id = "default".into();
        }

        if !caps.polling_rates.contains(&self.polling_rate_hz) {
            self.polling_rate_hz = closest(&caps.polling_rates, self.polling_rate_hz, 1000);
        }

        let dpi = &caps.dpi;
        self.dpi_stage_count = self.dpi_stage_count.clamp(1, dpi.max_stages);
        self.active_dpi_index = self.active_dpi_index.min(self.dpi_stage_count - 1);
        let factory = factory_stages();
        self.dpi_stages.truncate(dpi.max_stages);
        while self.dpi_stages.len() < dpi.max_stages {
            self.dpi_stages.push(factory[self.dpi_stages.len() % factory.len()].clone());
        }
        for (stage, fallback) in self.dpi_stages.iter_mut().zip(factory.iter().cycle()) {
            stage.x = dpi.fit(stage.x);
            stage.y = if dpi.split_xy { dpi.fit(stage.y) } else { stage.x };
            stage.color = clean_color(&stage.color, &fallback.color);
        }

        if !caps.lod_mm.is_empty() && !caps.lod_mm.contains(&self.lod_mm) {
            self.lod_mm = caps.lod_mm[0];
        }
        if let Some(range) = &caps.debounce {
            self.debounce_ms = range.fit(self.debounce_ms);
        }
        if let Some(sleep) = &caps.sleep {
            self.sleep_seconds = if sleep.options.is_empty() {
                sleep.range.fit(self.sleep_seconds)
            } else {
                closest(&sleep.options, self.sleep_seconds, sleep.options[0])
            };
        }

        if let Some(light) = &caps.light {
            if !light.effects.iter().any(|e| e.id == self.light.effect) {
                self.light.effect = light.effects[0].id.into();
            }
            self.light.brightness = self.light.brightness.clamp(light.brightness.min, light.brightness.max);
            self.light.speed = self.light.speed.clamp(light.speed.min, light.speed.max);
        }
        self.light.color = clean_color(&self.light.color, "#ff0000");

        self.sanitize_macros(caps);
        self.sanitize_buttons(caps);
    }

    fn sanitize_macros(&mut self, caps: &Caps) {
        let Some(limits) = &caps.macros else { return };
        let mut seen: Vec<String> = Vec::new();
        self.macros.retain(|m| {
            let ok = is_safe_id(&m.id) && !seen.contains(&m.id);
            if ok {
                seen.push(m.id.clone());
            }
            ok
        });
        self.macros.truncate(limits.max_macros);
        for m in &mut self.macros {
            m.name = clean_name(&m.name, "Macro");
            m.repeat.count = m.repeat.count.clamp(1, 255);
            m.steps.retain(|s| match s {
                Step::Key { key, .. } => is_key(*key as u32) || (0xE0..=0xE7).contains(key),
                Step::Mouse { button, .. } => limits.mouse_buttons.contains(button),
                Step::Delay { .. } => true,
            });
            for s in &mut m.steps {
                if let Step::Delay { ms } = s {
                    *ms = (*ms).clamp(1, u16::MAX as u32);
                }
            }
        }
    }

    fn sanitize_buttons(&mut self, caps: &Caps) {
        self.buttons = caps
            .buttons
            .iter()
            .map(|b| {
                let action = self.action(b.index);
                let action = if b.locked || !self.accepts(&action, caps) {
                    Action::factory(b.index)
                } else {
                    tidy_action(action)
                };
                Button {
                    index: b.index,
                    action,
                }
            })
            .collect();
        self.buttons.sort_by_key(|b| b.index);
    }

    fn accepts(&self, a: &Action, caps: &Caps) -> bool {
        let offered = caps
            .actions
            .iter()
            .flat_map(|g| &g.items)
            .any(|i| i.kind == a.kind && i.code == a.code);
        offered
            && match a.kind {
                ActionKind::Keyboard => {
                    let (mods, key) = (a.mods.unwrap_or(0) & 0x0F, a.key.unwrap_or(0));
                    (key == 0 && mods != 0) || is_key(key)
                }
                ActionKind::Macro => a
                    .macro_id
                    .as_deref()
                    .and_then(|id| self.macro_by_id(id))
                    .is_some(),
                _ => true,
            }
    }

    /// Reason the profile cannot be sent to the mouse, in words for the user.
    pub fn problem(&self, caps: &Caps) -> Option<String> {
        let limits = caps.macros.as_ref()?;
        self.macros.iter().find_map(|m| {
            let n = m.event_count();
            (n > limits.max_steps).then(|| {
                format!(
                    "A macro \"{}\" tem {} eventos e o limite do mouse é {}.",
                    m.name, n, limits.max_steps
                )
            })
        })
    }
}

/// Drops the fields that do not belong to the kind of action, so equal actions compare equal.
fn tidy_action(a: Action) -> Action {
    let base = Action::new(a.kind, &a.code);
    match a.kind {
        ActionKind::Keyboard => Action {
            mods: Some(a.mods.unwrap_or(0) & 0x0F),
            key: Some(a.key.unwrap_or(0)),
            ..base
        },
        ActionKind::Fire => Action {
            count: Some(a.count.unwrap_or(3).min(255)),
            interval_ms: Some(a.interval_ms.unwrap_or(50).clamp(5, 255)),
            ..base
        },
        ActionKind::Macro => Action {
            macro_id: a.macro_id,
            ..base
        },
        _ => base,
    }
}

fn is_key(usage: u32) -> bool {
    (0x04..=MAX_KEY_USAGE).contains(&usage)
}

pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn clean_name(name: &str, fallback: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        fallback.into()
    } else {
        clean.into()
    }
}

fn clean_color(color: &str, fallback: &str) -> String {
    match parse_color(color) {
        Some([r, g, b]) => format!("#{r:02x}{g:02x}{b:02x}"),
        None => fallback.into(),
    }
}

pub fn parse_color(color: &str) -> Option<[u8; 3]> {
    let hex = color.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn closest(options: &[u32], wanted: u32, fallback: u32) -> u32 {
    options
        .iter()
        .copied()
        .min_by_key(|o| o.abs_diff(wanted))
        .unwrap_or(fallback)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Range {
    pub min: u32,
    pub max: u32,
    pub step: u32,
}

impl Range {
    pub fn fit(&self, v: u32) -> u32 {
        let v = v.clamp(self.min, self.max);
        let steps = (v - self.min + self.step / 2) / self.step;
        (self.min + steps * self.step).min(self.max)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DpiCaps {
    pub min: u32,
    pub max: u32,
    pub step: u32,
    pub max_stages: usize,
    #[serde(rename = "splitXY")]
    pub split_xy: bool,
    pub colors: bool,
    /// Above this value the sensor only takes multiples of the second number.
    #[serde(skip)]
    pub coarse: Option<(u32, u32)>,
}

impl DpiCaps {
    pub fn fit(&self, dpi: u32) -> u32 {
        let dpi = dpi.clamp(self.min, self.max);
        match self.coarse {
            Some((from, step)) if dpi > from => from + (dpi - from + step / 2) / step * step,
            _ => ((dpi + self.step / 2) / self.step * self.step).max(self.min),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SleepCaps {
    #[serde(flatten)]
    pub range: Range,
    pub options: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Toggle {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Effect {
    pub id: &'static str,
    pub label: &'static str,
    pub color: bool,
    pub speed: bool,
    pub brightness: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Span {
    pub min: u32,
    pub max: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LightCaps {
    pub effects: Vec<Effect>,
    pub brightness: Span,
    pub speed: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ButtonCaps {
    pub index: usize,
    pub label: &'static str,
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActionItem {
    pub kind: ActionKind,
    pub code: &'static str,
    pub label: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActionGroup {
    pub group: &'static str,
    pub items: Vec<ActionItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroCaps {
    /// Presses and releases; waits are not counted.
    pub max_steps: usize,
    pub max_macros: usize,
    pub mouse_buttons: Vec<MouseButton>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Caps {
    pub dpi: DpiCaps,
    pub polling_rates: Vec<u32>,
    pub lod_mm: Vec<u32>,
    pub debounce: Option<Range>,
    pub sleep: Option<SleepCaps>,
    pub toggles: Vec<Toggle>,
    pub light: Option<LightCaps>,
    pub buttons: Vec<ButtonCaps>,
    pub actions: Vec<ActionGroup>,
    pub macros: Option<MacroCaps>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub connected: bool,
    pub mouse_online: bool,
    pub connection_mode: &'static str,
    pub connection_label: &'static str,
    pub device_name: String,
    pub protocol: &'static str,
    pub battery_percent: Option<u8>,
    pub is_charging: bool,
    pub firmware_version: String,
    pub synced: bool,
    pub sync_message: String,
    pub buttons_known: bool,
    pub write_lock: Option<String>,
    pub demo: bool,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            connected: false,
            mouse_online: false,
            connection_mode: "none",
            connection_label: "Desconectado",
            device_name: "AJ179".into(),
            protocol: "--",
            battery_percent: None,
            is_charging: false,
            firmware_version: "--".into(),
            synced: false,
            sync_message: "Aguardando o mouse".into(),
            buttons_known: false,
            write_lock: None,
            demo: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Store {
    pub active_profile_id: String,
    pub auto_guard_enabled: bool,
    pub close_to_tray: bool,
    /// The mouse cannot tell which buttons it holds; true once this app has written them.
    pub buttons_written: bool,
    pub profiles: Vec<Profile>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            active_profile_id: "default".into(),
            auto_guard_enabled: false,
            close_to_tray: true,
            buttons_written: false,
            profiles: vec![Profile::default()],
        }
    }
}

impl Store {
    /// Repairs a store read from disk: at least one profile, unique ids and a valid active one.
    pub fn repair(&mut self) {
        let mut seen: Vec<String> = Vec::new();
        self.profiles.retain(|p| {
            let ok = is_safe_id(&p.id) && !seen.contains(&p.id);
            if ok {
                seen.push(p.id.clone());
            }
            ok
        });
        self.profiles.truncate(MAX_PROFILES);
        if self.profiles.is_empty() {
            self.profiles.push(Profile::default());
        }
        if !self.profiles.iter().any(|p| p.id == self.active_profile_id) {
            self.active_profile_id = self.profiles[0].id.clone();
        }
    }

    pub fn active(&self) -> &Profile {
        self.profiles
            .iter()
            .find(|p| p.id == self.active_profile_id)
            .unwrap_or(&self.profiles[0])
    }

    pub fn profile_mut(&mut self, id: &str) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::novo;

    fn caps() -> Caps {
        novo::caps(0, 0)
    }

    #[test]
    fn factory_profile_is_already_valid() {
        let mut p = Profile::default();
        p.sanitize(&caps());
        assert_eq!(p, Profile::default());
    }

    #[test]
    fn hostile_profile_is_forced_into_limits() {
        let mut p: Profile = serde_json::from_str(
            r##"{
                "id": "../../x", "name": "\u0000\n   ", "pollingRateHz": 999999,
                "activeDpiIndex": 77, "dpiStageCount": 0,
                "dpiStages": [{"x": 0, "y": 4294967295, "color": "red\"><script>"}],
                "lodMm": 9, "debounceMs": 4000000000, "sleepSeconds": 0,
                "light": {"effect": "explode", "brightness": 99, "speed": 99, "color": "#12"},
                "buttons": [{"index": 0, "action": {"kind": "off"}},
                            {"index": 3, "action": {"kind": "macro", "macroId": "nope"}},
                            {"index": 4, "action": {"kind": "keyboard", "mods": 0, "key": 0}},
                            {"index": 5, "action": {"kind": "mouse", "code": "format-disk"}},
                            {"index": 99, "action": {"kind": "off"}}]
            }"##,
        )
        .unwrap();
        p.sanitize(&caps());

        assert_eq!(p.id, "default");
        assert_eq!(p.name, "Perfil");
        assert_eq!(p.polling_rate_hz, 1000);
        assert_eq!((p.dpi_stage_count, p.active_dpi_index), (1, 0));
        assert_eq!(p.dpi_stages.len(), STAGE_COUNT);
        assert_eq!((p.dpi_stages[0].x, p.dpi_stages[0].y), (50, 50));
        assert_eq!(p.dpi_stages[0].color, "#ff0000");
        assert_eq!((p.lod_mm, p.debounce_ms, p.sleep_seconds), (1, 20, 10));
        assert_eq!((p.light.brightness, p.light.speed), (4, 4));
        assert_eq!(p.buttons, factory_buttons());
    }

    #[test]
    fn left_button_can_never_be_reassigned() {
        let mut p = Profile::default();
        p.buttons[0].action = Action::new(ActionKind::Mouse, "right");
        p.sanitize(&caps());
        assert_eq!(p.action(0), Action::factory(0));
    }

    #[test]
    fn action_fields_from_another_kind_are_dropped() {
        let mut p = Profile::default();
        p.buttons[3].action = Action {
            kind: ActionKind::Fire,
            count: Some(9999),
            interval_ms: Some(1),
            key: Some(4),
            macro_id: Some("m1".into()),
            ..Action::default()
        };
        p.sanitize(&caps());
        assert_eq!(
            p.action(3),
            Action {
                kind: ActionKind::Fire,
                count: Some(255),
                interval_ms: Some(5),
                ..Action::default()
            }
        );
    }

    #[test]
    fn dpi_rounds_to_the_sensor_step() {
        let dpi = caps().dpi;
        assert_eq!(dpi.fit(0), 50);
        assert_eq!(dpi.fit(74), 50);
        assert_eq!(dpi.fit(75), 100);
        assert_eq!(dpi.fit(26_000), 26_000);
        assert_eq!(dpi.fit(u32::MAX), 26_000);
    }

    #[test]
    fn macro_over_the_limit_is_reported_not_cut() {
        let mut p = Profile::default();
        let step = Step::Key { down: true, key: 4 };
        p.macros.push(Macro {
            id: "m1".into(),
            name: "Longa".into(),
            repeat: Loop::default(),
            steps: vec![step; 102],
        });
        p.sanitize(&caps());
        assert_eq!(p.macros[0].event_count(), 102);
        assert!(p.problem(&caps()).unwrap().contains("102 eventos"));

        p.macros[0].steps.pop();
        p.macros[0].steps.push(Step::Delay { ms: 5 });
        assert_eq!(p.problem(&caps()), None);
    }

    #[test]
    fn repair_keeps_a_usable_store() {
        let mut s = Store {
            active_profile_id: "gone".into(),
            profiles: vec![],
            ..Store::default()
        };
        s.repair();
        assert_eq!(s.active().id, "default");

        let twin = Profile::default();
        s.profiles = vec![twin.clone(), twin, Profile { id: "b".into(), ..Profile::default() }];
        s.active_profile_id = "b".into();
        s.repair();
        assert_eq!(s.profiles.len(), 2);
        assert_eq!(s.active().id, "b");
    }

    #[test]
    fn contract_names_survive_the_round_trip() {
        let json = serde_json::to_value(Profile {
            macros: vec![Macro {
                id: "m1".into(),
                name: "M".into(),
                repeat: Loop {
                    mode: LoopMode::UntilAnyKey,
                    count: 1,
                },
                steps: vec![
                    Step::Mouse { down: true, button: MouseButton::Middle },
                    Step::Delay { ms: 20 },
                ],
            }],
            ..Profile::default()
        })
        .unwrap();
        assert_eq!(json["pollingRateHz"], 1000);
        assert_eq!(json["macros"][0]["loop"]["mode"], "untilAnyKey");
        assert_eq!(json["macros"][0]["steps"][0]["t"], "mouse");
        assert_eq!(json["macros"][0]["steps"][0]["button"], "middle");
        assert_eq!(json["buttons"][5]["action"]["kind"], "dpi");
        assert!(json["buttons"][5]["action"].get("mods").is_none());

        let caps = serde_json::to_value(caps()).unwrap();
        assert_eq!(caps["dpi"]["splitXY"], false);
        assert_eq!(caps["dpi"]["maxStages"], 6);
        assert_eq!(caps["sleep"]["options"][0], 10);
        assert_eq!(caps["sleep"]["min"], 10);
        assert_eq!(caps["macros"]["maxSteps"], 101);
        assert_eq!(caps["buttons"][0]["locked"], true);
    }
}
