//! Current firmware (docs/protocolo-novo.md). This module can only build configuration commands;
//! the official driver's firmware-update packets are deliberately absent.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::link::Link;
use super::models::*;
use super::mouse::{Error, Group, Mouse, Notice, Presence};

pub const REPORT_LEN: usize = 33;
const DATA_AT: usize = 5;
const DATA_MAX: usize = 27;
const CHECKSUM_AT: usize = 32;

/// Tests run against a simulated mouse, which answers at once or never.
const REPLY_WAIT: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 1500 });
const INFO_WAIT: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 300 });
/// Time the mouse gets to put its own defaults back before being read again.
const RESET_SETTLE: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 500 });

const NOTICE_PRESENCE: u8 = 0xC0;
const NOTICE_STAGE: u8 = 0xC2;

/// Every command this app is able to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Command {
    WriteRate = 0x02,
    WriteDpi = 0x03,
    WriteColors = 0x04,
    WriteLight = 0x05,
    WriteSensor = 0x06,
    WritePower = 0x07,
    WriteMacro = 0x08,
    WriteButtons = 0x09,
    FactoryReset = 0x0F,
    ReadInfo = 0x10,
    ReadRate = 0x12,
    ReadDpi = 0x13,
    ReadColors = 0x14,
    ReadLight = 0x15,
    ReadSensor = 0x16,
    ReadPower = 0x17,
}

pub type Frame = [u8; REPORT_LEN];

fn frame(command: Command, block: u8, len: u8, data: &[u8]) -> Frame {
    let mut w = [0u8; REPORT_LEN];
    w[1] = command as u8;
    w[3] = block;
    w[4] = len;
    w[DATA_AT..DATA_AT + data.len()].copy_from_slice(data);
    w[CHECKSUM_AT] = w[DATA_AT..CHECKSUM_AT]
        .iter()
        .fold(0u8, |sum, b| sum.wrapping_add(*b));
    w
}

fn read_frame(command: Command) -> Frame {
    frame(command, 0, 0, &[])
}

/// Frames of one write. Only macros may need more than one.
fn write_frames(group: Group, data: &[u8]) -> Vec<Frame> {
    let single = |command, len| vec![frame(command, 1, len, data)];
    let len = data.len() as u8;
    match group {
        Group::Rate => single(Command::WriteRate, len),
        // The two length bytes below do not match the data. They are what the official driver sends.
        Group::Dpi => single(Command::WriteDpi, 0x25),
        Group::Buttons => single(Command::WriteButtons, 0x0F),
        Group::Colors => single(Command::WriteColors, len),
        Group::Light => single(Command::WriteLight, len),
        Group::Sensor => single(Command::WriteSensor, len),
        Group::Power => single(Command::WritePower, len),
        Group::Macros => {
            let blocks: Vec<&[u8]> = data.chunks(DATA_MAX).collect();
            let total = blocks.len() as u8;
            blocks
                .iter()
                .enumerate()
                .map(|(i, b)| frame(Command::WriteMacro, (i as u8) << 4 | total, b.len() as u8, b))
                .collect()
        }
    }
}

/// 15 blocks of 27 bytes, minus the button index, at 4 bytes per event.
const MAX_MACRO_EVENTS: usize = (15 * DATA_MAX - 1) / 4;

const RATES: [(u32, u8); 7] = [
    (125, 0x08),
    (250, 0x04),
    (500, 0x02),
    (1000, 0x01),
    (2000, 0x10),
    (4000, 0x20),
    (8000, 0x40),
];

/// Sleep times the official driver offers, in the 10 s units the mouse stores.
const SLEEP_UNITS: [u8; 8] = [1, 3, 6, 12, 30, 60, 120, 180];

const LIGHT_OFF: u8 = 0;
const LIGHT_BREATHING: u8 = 2;
const LIGHT_STATIC: u8 = 3;

/// The official driver has no colour choice for this mouse and always sends these.
const BREATHING_COLORS: [u8; 21] = [
    0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0xFF,
    0x00, 0xFF, 0xFF, 0xFF, 0xFF,
];
const STATIC_COLOR: [u8; 3] = [0xFF, 0x00, 0x00];

fn dpi_caps(sensor: u8) -> DpiCaps {
    let (min, max, step, coarse) = match sensor {
        0x11 => (50, 12_000, 50, Some((10_000, 100))),
        0x25 => (100, 10_000, 100, Some((5_000, 1_000))),
        0x04 => (100, 8_000, 100, None),
        0x10 | 0x12 => (100, 4_800, 100, None),
        0x35 => (100, 16_000, 100, None),
        _ => (50, 26_000, 50, None),
    };
    DpiCaps {
        min,
        max,
        step,
        max_stages: STAGE_COUNT,
        split_xy: false,
        colors: true,
        coarse,
    }
}

fn dpi_to_wire(sensor: u8, dpi: u32) -> u16 {
    let dpi = dpi_caps(sensor).fit(dpi);
    (match sensor {
        0x11 if dpi > 10_000 => 200 + (dpi - 10_000) / 100,
        0x11 => dpi / 50,
        0x25 if dpi > 5_000 => 50 + (dpi - 5_000) / 1_000,
        0x25 | 0x04 | 0x10 | 0x12 | 0x35 => dpi / 100,
        _ => dpi / 50 - 1,
    }) as u16
}

fn dpi_from_wire(sensor: u8, wire: u16) -> u32 {
    let w = wire as u32;
    match sensor {
        0x11 if w > 200 => 10_000 + (w - 200) * 100,
        0x11 => w * 50,
        0x25 if w > 50 => 5_000 + (w - 50) * 1_000,
        0x25 | 0x04 | 0x10 | 0x12 | 0x35 => w * 100,
        _ => (w + 1) * 50,
    }
}

fn light_level(p: &Profile) -> u8 {
    ((p.light.brightness.min(4) as u8) << 4) | p.light.speed.min(4) as u8
}

/// The three bytes the mouse stores for a button.
fn button_code(index: usize, action: &Action, p: &Profile) -> [u8; 3] {
    let keyboard = |mods: u8, key: u8| [0x70, mods, key];
    let consumer = |usage: u16| [0x80, usage as u8, (usage >> 8) as u8];
    match (action.kind, action.code.as_str()) {
        (ActionKind::Mouse, "left") => [0x10, 0x01, 0x00],
        (ActionKind::Mouse, "right") => [0x10, 0x02, 0x00],
        (ActionKind::Mouse, "middle") => [0x10, 0x04, 0x00],
        (ActionKind::Mouse, "back") => [0x10, 0x08, 0x00],
        (ActionKind::Mouse, "forward") => [0x10, 0x10, 0x00],
        (ActionKind::Mouse, "tripleClick") => [0x30, 0x32, 0x03],
        (ActionKind::Mouse, "scrollUp") => [0x20, 0x01, 0x00],
        (ActionKind::Mouse, "scrollDown") => [0x20, 0xFF, 0x00],
        (ActionKind::Dpi, "loop") => [0x40, 0x01, 0x00],
        (ActionKind::Dpi, "up") => [0x40, 0x02, 0x00],
        (ActionKind::Dpi, "down") => [0x40, 0x03, 0x00],
        (ActionKind::Light, "effect") => [0x60, 0x04, 0x00],
        (ActionKind::Light, "toggle") => [0x60, 0x01, 0x00],
        (ActionKind::Media, "player") => consumer(0x0183),
        (ActionKind::Media, "playPause") => consumer(0x00CD),
        (ActionKind::Media, "stop") => consumer(0x00B7),
        (ActionKind::Media, "prev") => consumer(0x00B6),
        (ActionKind::Media, "next") => consumer(0x00B5),
        (ActionKind::Media, "volumeUp") => consumer(0x00E9),
        (ActionKind::Media, "volumeDown") => consumer(0x00EA),
        (ActionKind::Media, "mute") => consumer(0x00E2),
        (ActionKind::System, "brightnessUp") => consumer(0x006F),
        (ActionKind::System, "brightnessDown") => consumer(0x0070),
        (ActionKind::System, "calculator") => consumer(0x0192),
        (ActionKind::System, "myComputer") => consumer(0x0194),
        (ActionKind::System, "browser") => consumer(0x0223),
        (ActionKind::System, "mail") => consumer(0x018A),
        (ActionKind::System, "showDesktop") => keyboard(0x08, 0x07),
        (ActionKind::System, "switchApps") => keyboard(0x08, 0x2B),
        (ActionKind::System, "copy") => keyboard(0x01, 0x06),
        (ActionKind::System, "paste") => keyboard(0x01, 0x19),
        (ActionKind::System, "cut") => keyboard(0x01, 0x1B),
        (ActionKind::Keyboard, _) => {
            keyboard(action.mods.unwrap_or(0) as u8 & 0x0F, action.key.unwrap_or(0) as u8)
        }
        (ActionKind::Fire, _) => [
            0x30,
            action.interval_ms.unwrap_or(50).clamp(5, 255) as u8,
            action.count.unwrap_or(3).min(255) as u8,
        ],
        (ActionKind::Macro, _) => match assigned_macro(action, p) {
            Some(m) => {
                let (flag, count) = match m.repeat.mode {
                    LoopMode::UntilRelease => (0x10, 0),
                    LoopMode::Count => (0x20, m.repeat.count.clamp(1, 255) as u8),
                    LoopMode::UntilAnyKey => (0x40, 0),
                };
                [0x90, index as u8 | flag, count]
            }
            None => button_code(index, &Action::factory(index), p),
        },
        (ActionKind::Off, _) => [0x60, 0x00, 0x00],
        _ => button_code(index, &Action::factory(index), p),
    }
}

/// A macro without events is as good as no macro.
fn assigned_macro<'a>(action: &Action, p: &'a Profile) -> Option<&'a Macro> {
    let id = action.macro_id.as_deref()?;
    p.macro_by_id(id).filter(|m| m.event_count() > 0)
}

/// Each event is `type, wait low, wait high, code`; the wait happens after the event.
fn macro_events(m: &Macro) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    for step in &m.steps {
        let (kind, code, down) = match *step {
            Step::Delay { ms } => {
                if let Some(at) = out.len().checked_sub(4) {
                    let so_far = u16::from_le_bytes([out[at + 1], out[at + 2]]) as u32;
                    // The first wait replaces the minimum of 1 ms; further ones add to it.
                    let base = if so_far == 1 { 0 } else { so_far };
                    let total = base.saturating_add(ms).clamp(1, u16::MAX as u32) as u16;
                    out[at + 1..at + 3].copy_from_slice(&total.to_le_bytes());
                }
                continue;
            }
            Step::Key { down, key } if (0xE0..=0xE7).contains(&key) => (0x20, 1 << (key - 0xE0), down),
            Step::Key { down, key } => (0x30, key, down),
            Step::Mouse { down, button } => (0x10, mouse_mask(button), down),
        };
        let release = if down { 0 } else { 0x80 };
        out.extend([kind | release, 1, 0, code]);
    }
    out.truncate(MAX_MACRO_EVENTS * 4);
    out
}

fn mouse_mask(b: MouseButton) -> u8 {
    match b {
        MouseButton::Left => 0x01,
        MouseButton::Right => 0x02,
        MouseButton::Middle => 0x04,
        MouseButton::Back => 0x08,
        MouseButton::Forward => 0x10,
    }
}

fn encode(sensor: u8, group: Group, p: &Profile) -> Vec<Vec<u8>> {
    let one = |v: Vec<u8>| vec![v];
    match group {
        Group::Rate => {
            let code = RATES
                .iter()
                .find(|(hz, _)| *hz == p.polling_rate_hz)
                .map_or(0x01, |(_, code)| *code);
            one(vec![code])
        }
        Group::Dpi => {
            let mut d = vec![(p.active_dpi_index as u8) << 4 | p.dpi_stage_count as u8];
            for i in 0..STAGE_COUNT {
                let wire = dpi_to_wire(sensor, p.dpi_stages.get(i).map_or(800, |s| s.x)).to_le_bytes();
                d.extend([wire[0], wire[1], wire[0], wire[1]]);
            }
            one(d)
        }
        Group::Colors => one((0..STAGE_COUNT)
            .flat_map(|i| {
                p.dpi_stages
                    .get(i)
                    .and_then(|s| parse_color(&s.color))
                    .unwrap_or([0xFF, 0, 0])
            })
            .collect()),
        Group::Light => {
            let level = light_level(p);
            one(match p.light.effect.as_str() {
                "off" => vec![LIGHT_OFF, level],
                "static" => [&[LIGHT_STATIC, level][..], &STATIC_COLOR].concat(),
                _ => [&[LIGHT_BREATHING, level, 7][..], &BREATHING_COLORS].concat(),
            })
        }
        Group::Sensor => one(vec![
            p.lod_mm.clamp(1, 2) as u8,
            p.angle_snapping as u8,
            p.ripple_control as u8,
            0,
            0,
        ]),
        Group::Power => one(vec![
            (p.sleep_seconds / 10).clamp(1, 180) as u8,
            p.move_wakeup as u8,
            p.light_off_on_move as u8,
            p.debounce_ms.min(20) as u8,
        ]),
        Group::Buttons => one((0..BUTTON_COUNT)
            .flat_map(|i| button_code(i, &p.action(i), p))
            .collect()),
        Group::Macros => (0..BUTTON_COUNT)
            .filter_map(|i| {
                let action = p.action(i);
                if action.kind != ActionKind::Macro {
                    return None;
                }
                let mut d = vec![i as u8];
                d.extend(macro_events(assigned_macro(&action, p)?));
                Some(d)
            })
            .collect(),
    }
}

fn read_command(group: Group) -> Option<(Command, usize)> {
    Some(match group {
        Group::Rate => (Command::ReadRate, 1),
        Group::Dpi => (Command::ReadDpi, 1 + 4 * STAGE_COUNT),
        Group::Colors => (Command::ReadColors, 3 * STAGE_COUNT),
        Group::Light => (Command::ReadLight, 2),
        Group::Sensor => (Command::ReadSensor, 3),
        Group::Power => (Command::ReadPower, 4),
        Group::Buttons | Group::Macros => return None,
    })
}

fn stage_wire(live: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([live[1 + 4 * i], live[2 + 4 * i]])
}

fn same(sensor: u8, group: Group, p: &Profile, live: &[u8]) -> bool {
    let want = encode(sensor, group, p);
    let used = p.dpi_stage_count.min(STAGE_COUNT);
    match group {
        Group::Dpi => {
            live[0] == want[0][0] && (0..used).all(|i| stage_wire(live, i) == stage_wire(&want[0], i))
        }
        Group::Colors => live[..3 * used] == want[0][..3 * used],
        // Brightness and speed only matter in the modes that use them.
        Group::Light => {
            let mask = match want[0][0] {
                LIGHT_OFF => 0x00,
                LIGHT_STATIC => 0xF0,
                _ => 0xFF,
            };
            live[0] == want[0][0] && live[1] & mask == want[0][1] & mask
        }
        _ => want.first().is_some_and(|w| w.starts_with(live)),
    }
}

fn decode(sensor: u8, group: Group, live: &[u8], p: &mut Profile) {
    match group {
        Group::Rate => {
            if let Some((hz, _)) = RATES.iter().find(|(_, code)| *code == live[0]) {
                p.polling_rate_hz = *hz;
            }
        }
        Group::Dpi => {
            let count = (live[0] & 0x0F) as usize;
            if !(1..=STAGE_COUNT).contains(&count) {
                return;
            }
            p.dpi_stage_count = count;
            p.active_dpi_index = ((live[0] >> 4) as usize).min(count - 1);
            for (i, stage) in p.dpi_stages.iter_mut().enumerate().take(count) {
                let dpi = dpi_from_wire(sensor, stage_wire(live, i));
                (stage.x, stage.y) = (dpi, dpi);
            }
        }
        Group::Colors => {
            for (stage, c) in p.dpi_stages.iter_mut().zip(live.as_chunks::<3>().0) {
                stage.color = format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
            }
        }
        Group::Light => {
            p.light.effect = match live[0] {
                LIGHT_OFF => "off",
                LIGHT_STATIC => "static",
                _ => "breathing",
            }
            .into();
            p.light.brightness = (live[1] >> 4).min(4) as u32;
            p.light.speed = (live[1] & 0x0F).min(4) as u32;
        }
        Group::Sensor => {
            p.lod_mm = live[0].clamp(1, 2) as u32;
            p.angle_snapping = live[1] != 0;
            p.ripple_control = live[2] != 0;
        }
        Group::Power => {
            p.sleep_seconds = live[0].max(1) as u32 * 10;
            p.move_wakeup = live[1] != 0;
            p.light_off_on_move = live[2] != 0;
            p.debounce_ms = live[3] as u32;
        }
        Group::Buttons | Group::Macros => {}
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Info {
    /// Four letters or digits, or empty when the receiver answers for an absent mouse.
    pub dev_id: String,
    pub version: u16,
    pub sensor: u8,
    pub rate_limit: u8,
    pub charging: bool,
    pub battery: u8,
    pub online: bool,
}

fn parse_info(p: &[u8]) -> Option<Info> {
    if p.len() < 15 {
        return None;
    }
    let id = &p[4..8];
    let dev_id = if id.iter().all(|b| b.is_ascii_alphanumeric()) {
        String::from_utf8_lossy(id).into_owned()
    } else if id.iter().all(|b| *b == 0) {
        String::new()
    } else {
        return None;
    };
    Some(Info {
        dev_id,
        version: u16::from_le_bytes([p[8], p[9]]),
        sensor: p[10],
        rate_limit: p[11],
        charging: p[12] == 1,
        battery: p[13],
        online: p[14] != 0,
    })
}

fn parse_notice(p: &[u8]) -> Option<Notice> {
    match p {
        [NOTICE_PRESENCE, state, battery, charging, ..] => Some(Notice::Presence(Presence {
            online: *state == 1,
            battery: percent(*battery),
            charging: *charging == 1,
        })),
        [NOTICE_STAGE, stage, ..] => Some(Notice::Stage {
            index: (stage >> 4) as usize,
            count: Some((stage & 0x0F) as usize),
        }),
        _ => None,
    }
}

/// Zero means "unknown" to the official driver.
fn percent(raw: u8) -> Option<u8> {
    (1..=100).contains(&raw).then_some(raw)
}

/// Models that share the AJ179's USB ids. Only the AJ179 family
/// (`M179`, `M603`, `P179`, `179P`, `N624`, `N625`) is unlocked for writes.
fn model_name(dev_id: &str) -> Option<&'static str> {
    Some(match dev_id {
        "M179" | "M603" | "P179" => "AJ179",
        "179P" => "AJ179P MC",
        "N624" => "AJ179 V2",
        "N625" => "AJ179 V2 MAX",
        "M129" => "AJ139 Pro",
        "M139" => "AJ139 V2 Pro",
        "M620" => "AJ159",
        "M630" => "AJ159 MC",
        "N620" => "AJ159P MC",
        "T500" => "T500",
        _ => return None,
    })
}

pub struct Novo {
    link: Box<dyn Link>,
    info: Info,
    raw_info: Vec<u8>,
    /// Whether replies start with the command number. Learned from the first answer.
    echoes: bool,
    notices: VecDeque<Notice>,
}

impl Novo {
    /// Asks the device who it is. Sends nothing but the identification request.
    pub fn connect(link: Box<dyn Link>) -> Result<Self, Error> {
        let mut m = Self {
            link,
            info: Info::default(),
            raw_info: Vec::new(),
            echoes: false,
            notices: VecDeque::new(),
        };
        m.identify()?;
        Ok(m)
    }

    fn identify(&mut self) -> Result<(), Error> {
        let request = read_frame(Command::ReadInfo);
        let reply = match self.request(&request, INFO_WAIT) {
            Err(Error::NoReply) => self.request(&request, INFO_WAIT)?,
            other => other?,
        };
        let info = parse_info(&reply).ok_or(Error::BadReply)?;
        self.echoes = reply[0] == Command::ReadInfo as u8;
        self.raw_info = reply;
        // The receiver may answer for a sleeping mouse without its identity; keep what is known.
        if info.dev_id.is_empty() && !self.info.dev_id.is_empty() {
            self.info.online = info.online;
        } else {
            self.info = info;
        }
        Ok(())
    }

    /// Sends a request and waits for its answer. Notices that arrive meanwhile are kept for `poll`
    /// instead of being mistaken for the answer, which the official driver does.
    fn request(&mut self, w: &Frame, wait: Duration) -> Result<Vec<u8>, Error> {
        while self.next_packet(Duration::ZERO)?.is_some() {}
        self.link.write(w)?;
        let is_read = w[3] == 0;
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Some(p) = self.next_packet(left)? else {
                return Err(Error::NoReply);
            };
            let accepted = p[1] == 0;
            let stale = is_read && self.echoes && p[0] != w[1];
            if accepted && !stale {
                return Ok(p);
            }
            if left.is_zero() {
                return Err(Error::NoReply);
            }
        }
    }

    /// Next packet that is not a notice, without the report ID.
    fn next_packet(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Some(report) = self.link.read(left)? else {
                return Ok(None);
            };
            let Some(p) = report.get(1..).filter(|p| p.len() >= 5) else {
                continue;
            };
            match parse_notice(p) {
                Some(n) => self.notices.push_back(n),
                None => return Ok(Some(p.to_vec())),
            }
        }
    }

    fn send(&mut self, w: &Frame) -> Result<(), Error> {
        self.request(w, REPLY_WAIT).map(|_| ())
    }
}

impl Mouse for Novo {
    fn protocol(&self) -> &'static str {
        "novo"
    }

    fn model(&self) -> String {
        match model_name(&self.info.dev_id) {
            Some(name) => name.into(),
            None if self.info.dev_id.is_empty() => "AJ179".into(),
            None => format!("Modelo {}", self.info.dev_id),
        }
    }

    fn firmware(&self) -> String {
        match self.info.version {
            0 => "--".into(),
            v => format!("v{:x}.{:02x}", v >> 8, v & 0xFF),
        }
    }

    fn write_lock(&self) -> Option<String> {
        if self.info.dev_id.is_empty()
            || matches!(
                model_name(&self.info.dev_id),
                Some("AJ179" | "AJ179P MC" | "AJ179 V2" | "AJ179 V2 MAX")
            )
        {
            return None;
        }
        Some(format!(
            "O aparelho conectado se identifica como {}, não como AJ179. Para não estragar a configuração dele, este app não grava nada.",
            self.model()
        ))
    }

    fn caps(&self) -> Caps {
        caps(self.info.sensor, self.info.rate_limit)
    }

    fn groups(&self) -> &'static [Group] {
        &[
            Group::Macros,
            Group::Buttons,
            Group::Light,
            Group::Dpi,
            Group::Colors,
            Group::Rate,
            Group::Sensor,
            Group::Power,
        ]
    }

    fn encode(&self, group: Group, profile: &Profile) -> Vec<Vec<u8>> {
        encode(self.info.sensor, group, profile)
    }

    fn write(&mut self, group: Group, payloads: &[Vec<u8>]) -> Result<(), Error> {
        for data in payloads {
            let frames = write_frames(group, data);
            let mut attempt = || frames.iter().try_for_each(|w| self.send(w));
            // Repeating is safe: every command replaces the whole value. A macro restarts at block 0.
            match attempt() {
                Err(Error::NoReply) => attempt()?,
                other => other?,
            }
        }
        Ok(())
    }

    fn read(&mut self, group: Group) -> Result<Option<Vec<u8>>, Error> {
        let Some((command, len)) = read_command(group) else {
            return Ok(None);
        };
        let w = read_frame(command);
        let reply = match self.request(&w, REPLY_WAIT) {
            Err(Error::NoReply) => self.request(&w, REPLY_WAIT)?,
            other => other?,
        };
        reply
            .get(4..4 + len)
            .map(|d| Some(d.to_vec()))
            .ok_or(Error::BadReply)
    }

    fn same(&self, group: Group, profile: &Profile, live: &[u8]) -> bool {
        same(self.info.sensor, group, profile, live)
    }

    fn decode(&self, group: Group, live: &[u8], profile: &mut Profile) {
        decode(self.info.sensor, group, live, profile)
    }

    fn factory_reset(&mut self) -> Result<(), Error> {
        self.send(&frame(Command::FactoryReset, 1, 1, &[0xFF]))?;
        std::thread::sleep(RESET_SETTLE);
        Ok(())
    }

    fn presence(&mut self) -> Result<Presence, Error> {
        self.identify()?;
        Ok(Presence {
            online: self.info.online,
            battery: percent(self.info.battery),
            charging: self.info.charging,
        })
    }

    fn poll(&mut self, wait: Duration) -> Result<Option<Notice>, Error> {
        if self.notices.is_empty() {
            // Late answers to requests that already timed out are dropped here.
            self.next_packet(wait)?;
        }
        Ok(self.notices.pop_front())
    }

    fn raw_identity(&self) -> Vec<u8> {
        self.raw_info.clone()
    }
}

fn items(kind: ActionKind, list: &[(&'static str, &'static str)]) -> Vec<ActionItem> {
    list.iter()
        .map(|&(code, label)| ActionItem { kind, code, label })
        .collect()
}

/// What the official driver offers for this mouse, and nothing else.
pub fn caps(sensor: u8, rate_limit: u8) -> Caps {
    let fast = rate_limit == 0x40;
    Caps {
        dpi: dpi_caps(sensor),
        polling_rates: RATES
            .iter()
            .map(|(hz, _)| *hz)
            .filter(|hz| *hz <= 1000 || fast)
            .collect(),
        lod_mm: vec![1, 2],
        debounce: Some(Range { min: 0, max: 20, step: 1 }),
        sleep: Some(SleepCaps {
            range: Range { min: 10, max: 1800, step: 10 },
            options: SLEEP_UNITS.iter().map(|u| *u as u32 * 10).collect(),
        }),
        toggles: vec![
            Toggle {
                key: "angleSnapping",
                label: "Linha reta",
                hint: "Corrige pequenos desvios ao mover em linha reta",
            },
            Toggle {
                key: "rippleControl",
                label: "Controle de ondulação",
                hint: "Suaviza o traço em DPI acima de 9000",
            },
            Toggle {
                key: "moveWakeup",
                label: "Acordar ao mover",
                hint: "Sai do repouso sem precisar clicar",
            },
            Toggle {
                key: "lightOffOnMove",
                label: "Apagar luz ao mover",
                hint: "Desliga a luz do DPI enquanto o mouse se move",
            },
        ],
        light: Some(LightCaps {
            effects: vec![
                Effect { id: "breathing", label: "Respiração", color: false, speed: true, brightness: true },
                Effect { id: "static", label: "Constante", color: false, speed: false, brightness: true },
                Effect { id: "off", label: "Desligada", color: false, speed: false, brightness: false },
            ],
            brightness: Span { min: 0, max: 4 },
            speed: Span { min: 0, max: 4 },
        }),
        buttons: vec![
            ButtonCaps { index: 0, label: "Esquerdo", locked: true },
            ButtonCaps { index: 1, label: "Direito", locked: false },
            ButtonCaps { index: 2, label: "Clique da roda", locked: false },
            ButtonCaps { index: 4, label: "Lateral dianteiro", locked: false },
            ButtonCaps { index: 3, label: "Lateral traseiro", locked: false },
            ButtonCaps { index: 5, label: "Botão DPI", locked: false },
        ],
        actions: vec![
            ActionGroup {
                group: "Mouse",
                items: items(
                    ActionKind::Mouse,
                    &[
                        ("left", "Clique esquerdo"),
                        ("right", "Clique direito"),
                        ("middle", "Clique do meio"),
                        ("back", "Voltar"),
                        ("forward", "Avançar"),
                        ("tripleClick", "Três cliques"),
                        ("scrollUp", "Rolar para cima"),
                        ("scrollDown", "Rolar para baixo"),
                    ],
                ),
            },
            ActionGroup {
                group: "DPI",
                items: items(
                    ActionKind::Dpi,
                    &[
                        ("loop", "Próximo estágio de DPI"),
                        ("up", "Aumentar DPI"),
                        ("down", "Diminuir DPI"),
                    ],
                ),
            },
            ActionGroup {
                group: "Luz",
                items: items(
                    ActionKind::Light,
                    &[("effect", "Trocar efeito da luz"), ("toggle", "Ligar ou desligar a luz")],
                ),
            },
            ActionGroup {
                group: "Mídia",
                items: items(
                    ActionKind::Media,
                    &[
                        ("playPause", "Tocar ou pausar"),
                        ("prev", "Faixa anterior"),
                        ("next", "Próxima faixa"),
                        ("stop", "Parar"),
                        ("volumeUp", "Aumentar volume"),
                        ("volumeDown", "Diminuir volume"),
                        ("mute", "Mudo"),
                        ("player", "Abrir o player"),
                    ],
                ),
            },
            ActionGroup {
                group: "Windows",
                items: items(
                    ActionKind::System,
                    &[
                        ("showDesktop", "Mostrar a área de trabalho"),
                        ("switchApps", "Trocar de janela"),
                        ("copy", "Copiar"),
                        ("paste", "Colar"),
                        ("cut", "Recortar"),
                        ("calculator", "Calculadora"),
                        ("myComputer", "Este computador"),
                        ("browser", "Navegador"),
                        ("mail", "E-mail"),
                        ("brightnessUp", "Aumentar brilho da tela"),
                        ("brightnessDown", "Diminuir brilho da tela"),
                    ],
                ),
            },
            ActionGroup {
                group: "Avançado",
                items: vec![
                    ActionItem { kind: ActionKind::Keyboard, code: "", label: "Tecla ou atalho" },
                    ActionItem { kind: ActionKind::Fire, code: "", label: "Tiro rápido" },
                    ActionItem { kind: ActionKind::Macro, code: "", label: "Macro" },
                    ActionItem { kind: ActionKind::Off, code: "", label: "Desativado" },
                ],
            },
        ],
        macros: Some(MacroCaps {
            max_steps: MAX_MACRO_EVENTS,
            max_macros: 30,
            mouse_buttons: vec![MouseButton::Left, MouseButton::Right, MouseButton::Middle],
        }),
    }
}

#[cfg(test)]
#[path = "novo_tests.rs"]
mod tests;
