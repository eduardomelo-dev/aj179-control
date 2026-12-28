//! Legacy firmware (docs/protocolo-antigo.md). Uses 33-byte HID feature reports with report ID
//! `0x0C` and no checksum. Configuration cannot be read back from the device; only status (`0x20`).

use std::time::Duration;

use super::link::Link;
use super::models::*;
use super::mouse::{Error, Group, Mouse, Notice, Presence};

pub const REPORT_LEN: usize = 33;
pub const REPORT_ID: u8 = 0x0C;
const DATA_AT: usize = 7;
const DATA_MAX: usize = REPORT_LEN - DATA_AT; // 26 bytes
const MACRO_CHUNK: usize = 25;
const MAX_MACRO_EVENTS: usize = 125; // 125 * 3 = 375 = 15 blocks of 25 bytes (fits in 4 bits)
const OLD_BUTTON_COUNT: usize = 5;

const WRITE_DELAY: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 60 });
const STATUS_DELAY: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 10 });
const RESET_SETTLE: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 500 });

/// Only commands documented in docs/protocolo-antigo.md may ever be built or sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Command {
    WriteButton = 0x04,
    WriteDpi = 0x05,
    WriteColors = 0x06,
    WriteRate = 0x07,
    WriteLight = 0x08,
    WriteLod = 0x09,
    WriteDebounce = 0x0A,
    WritePower = 0x0B,
    WriteMoveWakeup = 0x0C,
    WriteMacro = 0x0E,
    FactoryReset = 0x0F,
    ReadStatus = 0x20,
}

impl Command {
    fn from_byte(b: u8) -> Option<Self> {
        Some(match b {
            0x04 => Self::WriteButton,
            0x05 => Self::WriteDpi,
            0x06 => Self::WriteColors,
            0x07 => Self::WriteRate,
            0x08 => Self::WriteLight,
            0x09 => Self::WriteLod,
            0x0A => Self::WriteDebounce,
            0x0B => Self::WritePower,
            0x0C => Self::WriteMoveWakeup,
            0x0E => Self::WriteMacro,
            0x0F => Self::FactoryReset,
            0x20 => Self::ReadStatus,
            _ => return None,
        })
    }
}

pub type Frame = [u8; REPORT_LEN];

fn frame(command: Command, seq: u8, block: u8, data: &[u8]) -> Frame {
    let mut w = [0u8; REPORT_LEN];
    let len = data.len().min(DATA_MAX);
    w[0] = REPORT_ID;
    w[1] = 0x01;
    w[2] = command as u8;
    w[3] = 0x00;
    w[4] = seq;
    w[5] = block;
    w[6] = len as u8;
    w[DATA_AT..DATA_AT + len].copy_from_slice(&data[..len]);
    w
}

const RATES: [(u32, u8); 4] = [(125, 0x08), (250, 0x04), (500, 0x02), (1000, 0x01)];

const SLEEP_OPTIONS_SEC: [u32; 8] = [180, 240, 300, 360, 420, 480, 540, 600];

const DEFAULT_LIGHT_COLORS: [u8; 21] = [
    0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0xFF,
    0x00, 0xFF, 0xFF, 0xFF, 0xFF,
];

const LIGHT_EFFECTS: [(&str, u8, &str, bool, bool, bool); 10] = [
    ("off", 0, "Desligada", false, false, false),
    ("streaming", 1, "Fluxo colorido", false, true, true),
    ("breathing", 2, "Respiração", false, true, true),
    ("static", 3, "Constante", true, false, true),
    ("neon", 4, "Neon", false, true, true),
    ("snake", 5, "Cobra", false, true, true),
    ("colorfulSteady", 6, "Fixa colorida", false, false, true),
    ("flicker", 7, "Piscar", true, true, true),
    ("twinkle", 8, "Estrelas", false, true, true),
    ("wave", 9, "Onda", false, true, true),
];

/// Returns macro IDs (1, 2, 3...) assigned in button order `0..5`.
fn macro_assignments(p: &Profile) -> Vec<(usize, u8, &Macro)> {
    let mut next_id = 1u8;
    let mut out = Vec::new();
    for i in 0..OLD_BUTTON_COUNT {
        let action = p.action(i);
        if action.kind != ActionKind::Macro {
            continue;
        }
        let Some(m) = action
            .macro_id
            .as_deref()
            .and_then(|id| p.macro_by_id(id))
            .filter(|m| m.event_count() > 0)
        else {
            continue;
        };
        out.push((i, next_id, m));
        next_id = next_id.saturating_add(1);
    }
    out
}

fn button_code(index: usize, action: &Action, macros: &[(usize, u8, &Macro)]) -> [u8; 3] {
    let keyboard = |mods: u8, key: u8| [0x70, mods, key];
    let consumer = |usage: u16| [0x80, usage as u8, (usage >> 8) as u8];
    match (action.kind, action.code.as_str()) {
        (ActionKind::Off, _) => [0x00, 0x00, 0x00],
        (ActionKind::Mouse, "left") => [0x10, 0x01, 0x00],
        (ActionKind::Mouse, "right") => [0x10, 0x02, 0x00],
        (ActionKind::Mouse, "middle") => [0x10, 0x04, 0x00],
        (ActionKind::Mouse, "back") => [0x10, 0x08, 0x00],
        (ActionKind::Mouse, "forward") => [0x10, 0x10, 0x00],
        (ActionKind::Mouse, "tripleClick") => [0x30, 0x32, 0x03],
        (ActionKind::Dpi, "loop") => [0x40, 0x01, 0x00],
        (ActionKind::Dpi, "up") => [0x40, 0x02, 0x00],
        (ActionKind::Dpi, "down") => [0x40, 0x03, 0x00],
        (ActionKind::Dpi, "lock200") => [0x50, 0x01, 0x00],
        (ActionKind::Dpi, "lock300") => [0x50, 0x02, 0x00],
        (ActionKind::Dpi, "lock400") => [0x50, 0x03, 0x00],
        (ActionKind::Dpi, "lock500") => [0x50, 0x04, 0x00],
        (ActionKind::Dpi, "lock600") => [0x50, 0x05, 0x00],
        (ActionKind::Dpi, "lock700") => [0x50, 0x06, 0x00],
        (ActionKind::Dpi, "lock800") => [0x50, 0x07, 0x00],
        (ActionKind::Dpi, "lock900") => [0x50, 0x08, 0x00],
        (ActionKind::Dpi, "lock1000") => [0x50, 0x09, 0x00],
        (ActionKind::Dpi, "lock1100") => [0x50, 0x0A, 0x00],
        (ActionKind::Dpi, "lock1200") => [0x50, 0x0B, 0x00],
        (ActionKind::Light, "effect") => [0x60, 0x04, 0x00],
        (ActionKind::Media, "player") => consumer(0x0183),
        (ActionKind::Media, "prev") => consumer(0x00B6),
        (ActionKind::Media, "next") => consumer(0x00B5),
        (ActionKind::Media, "stop") => consumer(0x00B7),
        (ActionKind::Media, "playPause") => consumer(0x00CD),
        (ActionKind::Media, "mute") => consumer(0x00E2),
        (ActionKind::Media, "volumeUp") => consumer(0x00E9),
        (ActionKind::Media, "volumeDown") => consumer(0x00EA),
        (ActionKind::System, "mail") => consumer(0x018A),
        (ActionKind::System, "calculator") => consumer(0x0192),
        (ActionKind::System, "myComputer") => consumer(0x0194),
        (ActionKind::System, "copy") => keyboard(0x01, 0x06),
        (ActionKind::System, "paste") => keyboard(0x01, 0x19),
        (ActionKind::System, "cut") => keyboard(0x01, 0x1B),
        (ActionKind::System, "selectAll") => keyboard(0x01, 0x04),
        (ActionKind::System, "newFile") => keyboard(0x01, 0x11),
        (ActionKind::System, "save") => keyboard(0x01, 0x16),
        (ActionKind::System, "print") => keyboard(0x01, 0x13),
        (ActionKind::System, "open") => keyboard(0x08, 0x08),
        (ActionKind::System, "undo") => keyboard(0x01, 0x1D),
        (ActionKind::System, "closeWindow") => keyboard(0x04, 0x3D),
        (ActionKind::System, "showDesktop") => keyboard(0x08, 0x07),
        (ActionKind::System, "run") => keyboard(0x08, 0x15),
        (ActionKind::System, "minimize") => keyboard(0x08, 0x51),
        (ActionKind::System, "maximize") => keyboard(0x08, 0x52),
        (ActionKind::Keyboard, _) => {
            keyboard(action.mods.unwrap_or(0) as u8 & 0x0F, action.key.unwrap_or(0) as u8)
        }
        (ActionKind::Fire, _) => [
            0x30,
            action.interval_ms.unwrap_or(50).clamp(5, 255) as u8,
            action.count.unwrap_or(3).min(255) as u8,
        ],
        (ActionKind::Macro, _) => match macros.iter().find(|(btn, _, _)| *btn == index) {
            Some((_, id, m)) => {
                let (mode, count) = match m.repeat.mode {
                    LoopMode::UntilRelease => (1u8, 0u8),
                    LoopMode::Count => (2u8, m.repeat.count.clamp(1, 255) as u8),
                    LoopMode::UntilAnyKey => (4u8, 0u8),
                };
                [0x90, (mode << 4) | (*id & 0x0F), count]
            }
            None => button_code(index, &Action::factory(index), macros),
        },
        _ => button_code(index, &Action::factory(index), macros),
    }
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

/// Each event is 3 bytes: `[flags|type|delay_hi, delay_lo, code]`, max 12-bit delay after event.
fn macro_events(m: &Macro) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    for step in &m.steps {
        let (kind, code, down) = match *step {
            Step::Delay { ms } => {
                if let Some(at) = out.len().checked_sub(3) {
                    let prev = (((out[at] & 0x0F) as u32) << 8) | out[at + 1] as u32;
                    let total = prev.saturating_add(ms).min(0x0FFF);
                    out[at] = (out[at] & 0xF0) | ((total >> 8) as u8 & 0x0F);
                    out[at + 1] = total as u8;
                }
                continue;
            }
            Step::Key { down, key } if (0xE0..=0xE7).contains(&key) => (0x20, 1 << (key - 0xE0), down),
            Step::Key { down, key } => (0x30, key, down),
            Step::Mouse { down, button } => (0x10, mouse_mask(button), down),
        };
        let release = if down { 0 } else { 0x80 };
        out.extend([release | kind, 0, code]);
    }
    out.truncate(MAX_MACRO_EVENTS * 3);
    out
}

fn dpi_to_wire(dpi: u32) -> u16 {
    let dpi = dpi.clamp(50, 26_000);
    let snapped = ((dpi + 25) / 50 * 50).clamp(50, 26_000);
    (snapped / 50 - 1) as u16
}

fn pack_cmd(command: Command, block: u8, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + data.len());
    out.push(command as u8);
    out.push(block);
    out.extend_from_slice(data);
    out
}

/// Encodes each command as `[cmd, block, data...]` so `write` can add the 33-byte header + seq.
fn encode(group: Group, p: &Profile) -> Vec<Vec<u8>> {
    match group {
        Group::Buttons => {
            let macros = macro_assignments(p);
            let mut has_left = false;
            let mut codes: Vec<[u8; 3]> = (0..OLD_BUTTON_COUNT)
                .map(|i| {
                    let c = button_code(i, &p.action(i), &macros);
                    if c[0] == 0x10 && c[1] == 0x01 {
                        has_left = true;
                    }
                    c
                })
                .collect();
            if !has_left {
                codes[0] = [0x10, 0x01, 0x00];
            }
            codes
                .into_iter()
                .enumerate()
                .map(|(i, c)| pack_cmd(Command::WriteButton, 0x01, &[i as u8, c[0], c[1], c[2]]))
                .collect()
        }
        Group::Dpi => {
            let count = p.dpi_stage_count.clamp(1, STAGE_COUNT);
            let active = p.active_dpi_index.min(count - 1);
            let mask = (1u8 << count) - 1;
            let mut d = Vec::with_capacity(18);
            d.push((((active + 1) as u8) << 4) | count as u8);
            d.push(mask);
            for i in 0..STAGE_COUNT {
                let dpi = p.dpi_stages.get(i).map_or(800, |s| s.x);
                d.extend(dpi_to_wire(dpi).to_le_bytes());
            }
            d.extend([0u8; 4]);
            vec![pack_cmd(Command::WriteDpi, 0x01, &d)]
        }
        Group::Colors => {
            let mut d = Vec::with_capacity(24);
            for i in 0..STAGE_COUNT {
                let rgb = p
                    .dpi_stages
                    .get(i)
                    .and_then(|s| parse_color(&s.color))
                    .unwrap_or([0xFF, 0xFF, 0xFF]);
                d.extend(rgb);
            }
            d.extend([0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
            vec![pack_cmd(Command::WriteColors, 0x01, &d)]
        }
        Group::Rate => {
            let code = RATES
                .iter()
                .find(|(hz, _)| *hz == p.polling_rate_hz)
                .map_or(0x01, |(_, code)| *code);
            vec![pack_cmd(Command::WriteRate, 0x01, &[code])]
        }
        Group::Sensor => vec![
            pack_cmd(Command::WriteLod, 0x01, &[p.lod_mm.clamp(1, 2) as u8, 0x00]),
            pack_cmd(Command::WriteDebounce, 0x01, &[(p.debounce_ms.min(30) / 2 * 2) as u8]),
        ],
        Group::Light => {
            let mode = LIGHT_EFFECTS
                .iter()
                .find(|(id, ..)| *id == p.light.effect)
                .map_or(0u8, |(_, m, ..)| *m);
            let bri = p.light.brightness.clamp(1, 4) as u8;
            let spd = p.light.speed.clamp(1, 3) as u8;
            let rgb = parse_color(&p.light.color).unwrap_or([0xFF, 0x00, 0x00]);
            let mut d = vec![mode, (bri << 4) | spd];
            match mode {
                1 => d.push(1),
                2 => {
                    d.push(7);
                    d.extend_from_slice(&DEFAULT_LIGHT_COLORS);
                }
                3 => d.extend_from_slice(&rgb),
                6 => d.extend_from_slice(&DEFAULT_LIGHT_COLORS),
                7 => {
                    d.extend_from_slice(&rgb);
                    d.extend_from_slice(&[0xFF, 0xFF, 0xFF]);
                }
                _ => {}
            }
            vec![pack_cmd(Command::WriteLight, 0x01, &d)]
        }
        Group::Power => vec![
            pack_cmd(
                Command::WritePower,
                0x01,
                &[(p.sleep_seconds / 60).clamp(3, 10) as u8, p.light_off_on_move as u8],
            ),
            pack_cmd(Command::WriteMoveWakeup, 0x01, &[p.move_wakeup as u8]),
        ],
        Group::Macros => {
            let mut out = Vec::new();
            for (_, id, m) in macro_assignments(p) {
                let events = macro_events(m);
                let chunks: Vec<&[u8]> = if events.is_empty() {
                    continue;
                } else {
                    events.chunks(MACRO_CHUNK).collect()
                };
                let total = chunks.len().min(15) as u8;
                for (i, chunk) in chunks.into_iter().take(15).enumerate() {
                    let mut d = Vec::with_capacity(1 + chunk.len());
                    d.push(id);
                    d.extend_from_slice(chunk);
                    out.push(pack_cmd(Command::WriteMacro, ((i as u8) << 4) | total, &d));
                }
            }
            out
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatusInfo {
    pub dev_id: String,
    pub sensor: u8,
    pub battery: Option<u8>,
    pub charging: bool,
    pub online: bool,
}

fn parse_status(resp: &[u8]) -> Result<Option<StatusInfo>, Error> {
    if resp.len() < 22 {
        return Err(Error::BadReply);
    }
    if resp[6] == 0x00 {
        return Ok(None);
    }
    if resp[2] != Command::ReadStatus as u8 || resp[3] != 0x00 {
        return Err(Error::BadReply);
    }
    let id = &resp[8..12];
    let dev_id = if id.iter().all(|b| b.is_ascii_alphanumeric()) {
        String::from_utf8_lossy(id).into_owned()
    } else if id.iter().all(|b| *b == 0) {
        String::new()
    } else {
        return Err(Error::BadReply);
    };
    let charge_state = resp[19];
    let charging = charge_state == 0x01;
    let battery = if charge_state == 0x02 {
        Some(100)
    } else if (1..=100).contains(&resp[18]) {
        Some(resp[18])
    } else {
        None
    };
    Ok(Some(StatusInfo {
        dev_id,
        sensor: resp[15],
        battery,
        charging,
        online: resp[21] != 0,
    }))
}

fn parse_notice(report: &[u8]) -> Option<Notice> {
    if report.len() >= 5 && report[0] == 0x05 && report[1] == 0x06 && report[4] >= 1 {
        Some(Notice::Stage {
            index: (report[4] - 1) as usize,
            count: None,
        })
    } else {
        None
    }
}

pub struct Antigo {
    config_link: Box<dyn Link>,
    notice_link: Option<Box<dyn Link>>,
    seq: u8,
    info: StatusInfo,
    raw_status: Vec<u8>,
}

impl Antigo {
    pub fn connect(
        config_link: Box<dyn Link>,
        notice_link: Option<Box<dyn Link>>,
    ) -> Result<Self, Error> {
        let mut m = Self {
            config_link,
            notice_link,
            seq: 0,
            info: StatusInfo::default(),
            raw_status: Vec::new(),
        };
        m.identify()?;
        Ok(m)
    }

    fn next_seq(&mut self) -> u8 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    fn send_cmd(&mut self, command: Command, block: u8, data: &[u8]) -> Result<(), Error> {
        let seq = self.next_seq();
        let w = frame(command, seq, block, data);
        self.config_link.set_feature(&w)?;
        Ok(())
    }

    fn identify(&mut self) -> Result<(), Error> {
        self.send_cmd(Command::ReadStatus, 0x00, &[])?;
        std::thread::sleep(STATUS_DELAY);
        let first = self.config_link.get_feature(REPORT_ID, REPORT_LEN)?;
        let (resp, info) = match parse_status(&first)? {
            Some(info) => (first, info),
            None => {
                let second = self.config_link.get_feature(REPORT_ID, REPORT_LEN)?;
                let info = parse_status(&second)?.ok_or(Error::NoReply)?;
                (second, info)
            }
        };
        self.raw_status = resp;
        if info.dev_id.is_empty() && !self.info.dev_id.is_empty() {
            self.info.online = info.online;
            self.info.battery = info.battery;
            self.info.charging = info.charging;
        } else {
            self.info = info;
        }
        Ok(())
    }
}

impl Mouse for Antigo {
    fn protocol(&self) -> &'static str {
        "antigo"
    }

    fn model(&self) -> String {
        if self.info.dev_id.is_empty() || self.info.dev_id == "M184" {
            "AJ179".into()
        } else {
            format!("Modelo {}", self.info.dev_id)
        }
    }

    fn firmware(&self) -> String {
        "--".into()
    }

    fn write_lock(&self) -> Option<String> {
        if self.info.dev_id.is_empty() {
            return Some(
                "Aguardando o mouse confirmar modelo M184 e sensor PAW3395 antes de gravar.".into(),
            );
        }
        if self.info.dev_id != "M184" {
            return Some(format!(
                "O aparelho conectado se identifica como {}, não como AJ179 (M184). Para não estragar a configuração dele, este app não grava nada.",
                self.model()
            ));
        }
        if self.info.sensor != 0x95 {
            return Some(format!(
                "O sensor informado (0x{:02X}) não é o PAW3395 esperado. Para segurança, a gravação foi bloqueada.",
                self.info.sensor
            ));
        }
        None
    }

    fn caps(&self) -> Caps {
        caps()
    }

    fn groups(&self) -> &'static [Group] {
        &[
            Group::Buttons,
            Group::Dpi,
            Group::Colors,
            Group::Rate,
            Group::Sensor,
            Group::Light,
            Group::Power,
            Group::Macros,
        ]
    }

    fn encode(&self, group: Group, profile: &Profile) -> Vec<Vec<u8>> {
        encode(group, profile)
    }

    fn write(&mut self, group: Group, payloads: &[Vec<u8>]) -> Result<(), Error> {
        for payload in payloads {
            if payload.len() < 2 {
                continue;
            }
            let Some(command) = Command::from_byte(payload[0]) else {
                continue;
            };
            let block = payload[1];
            self.send_cmd(command, block, &payload[2..])?;
            std::thread::sleep(WRITE_DELAY);
            if group == Group::Macros {
                let idx = block >> 4;
                let total = block & 0x0F;
                if total > 0 && idx + 1 == total {
                    std::thread::sleep(WRITE_DELAY);
                }
            }
        }
        Ok(())
    }

    fn read(&mut self, _group: Group) -> Result<Option<Vec<u8>>, Error> {
        Ok(None)
    }

    fn same(&self, _group: Group, _profile: &Profile, _live: &[u8]) -> bool {
        false
    }

    fn decode(&self, _group: Group, _live: &[u8], _profile: &mut Profile) {}

    fn factory_reset(&mut self) -> Result<(), Error> {
        self.send_cmd(Command::FactoryReset, 0x01, &[0xFF])?;
        std::thread::sleep(RESET_SETTLE);
        Ok(())
    }

    fn presence(&mut self) -> Result<Presence, Error> {
        self.identify()?;
        Ok(Presence {
            online: self.info.online,
            battery: self.info.battery,
            charging: self.info.charging,
        })
    }

    fn poll(&mut self, wait: Duration) -> Result<Option<Notice>, Error> {
        let Some(link) = &mut self.notice_link else {
            std::thread::sleep(wait);
            return Ok(None);
        };
        match link.read(wait)? {
            Some(report) => Ok(parse_notice(&report)),
            None => Ok(None),
        }
    }

    fn raw_identity(&self) -> Vec<u8> {
        self.raw_status.clone()
    }
}

fn items(kind: ActionKind, list: &[(&'static str, &'static str)]) -> Vec<ActionItem> {
    list.iter()
        .map(|&(code, label)| ActionItem { kind, code, label })
        .collect()
}

pub fn caps() -> Caps {
    Caps {
        dpi: DpiCaps {
            min: 50,
            max: 26_000,
            step: 50,
            max_stages: STAGE_COUNT,
            split_xy: false,
            colors: true,
            coarse: None,
        },
        polling_rates: RATES.iter().map(|(hz, _)| *hz).collect(),
        lod_mm: vec![1, 2],
        debounce: Some(Range { min: 0, max: 30, step: 2 }),
        sleep: Some(SleepCaps {
            range: Range { min: 180, max: 600, step: 60 },
            options: SLEEP_OPTIONS_SEC.to_vec(),
        }),
        toggles: vec![
            Toggle {
                key: "moveWakeup",
                label: "Acordar ao mover",
                hint: "Sai do repouso sem precisar clicar",
            },
            Toggle {
                key: "lightOffOnMove",
                label: "Apagar luz ao mover",
                hint: "Desliga a luz enquanto o mouse se move",
            },
        ],
        light: Some(LightCaps {
            effects: LIGHT_EFFECTS
                .iter()
                .map(|&(id, _, label, color, speed, brightness)| Effect {
                    id,
                    label,
                    color,
                    speed,
                    brightness,
                })
                .collect(),
            brightness: Span { min: 1, max: 4 },
            speed: Span { min: 1, max: 3 },
        }),
        buttons: vec![
            ButtonCaps { index: 0, label: "Esquerdo", locked: true },
            ButtonCaps { index: 1, label: "Direito", locked: false },
            ButtonCaps { index: 2, label: "Clique da roda", locked: false },
            ButtonCaps { index: 4, label: "Lateral dianteiro", locked: false },
            ButtonCaps { index: 3, label: "Lateral traseiro", locked: false },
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
                        ("lock200", "Travar em 200 DPI"),
                        ("lock300", "Travar em 300 DPI"),
                        ("lock400", "Travar em 400 DPI"),
                        ("lock500", "Travar em 500 DPI"),
                        ("lock600", "Travar em 600 DPI"),
                        ("lock700", "Travar em 700 DPI"),
                        ("lock800", "Travar em 800 DPI"),
                        ("lock900", "Travar em 900 DPI"),
                        ("lock1000", "Travar em 1000 DPI"),
                        ("lock1100", "Travar em 1100 DPI"),
                        ("lock1200", "Travar em 1200 DPI"),
                    ],
                ),
            },
            ActionGroup {
                group: "Luz",
                items: items(ActionKind::Light, &[("effect", "Trocar efeito da luz")]),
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
                group: "Windows e Office",
                items: items(
                    ActionKind::System,
                    &[
                        ("copy", "Copiar"),
                        ("paste", "Colar"),
                        ("cut", "Recortar"),
                        ("selectAll", "Selecionar tudo"),
                        ("newFile", "Novo"),
                        ("save", "Salvar"),
                        ("print", "Imprimir"),
                        ("open", "Abrir"),
                        ("undo", "Desfazer"),
                        ("myComputer", "Este computador"),
                        ("closeWindow", "Fechar janela"),
                        ("showDesktop", "Mostrar área de trabalho"),
                        ("run", "Executar"),
                        ("minimize", "Minimizar"),
                        ("maximize", "Maximizar"),
                        ("mail", "E-mail"),
                        ("calculator", "Calculadora"),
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
            mouse_buttons: vec![
                MouseButton::Left,
                MouseButton::Right,
                MouseButton::Middle,
                MouseButton::Back,
                MouseButton::Forward,
            ],
        }),
    }
}

#[cfg(test)]
#[path = "antigo_tests.rs"]
mod tests;
