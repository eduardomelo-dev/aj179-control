//! SONiX 0x3151 protocol (docs/protocolo-sonix.md) for AJ179 APEX / PRO / V2 TITAN.
//! Derived from Aiacos/ajazz-control-center wire-format specifications (`aj_series_opcode_table.md`
//! and `aj_series_protocol.cpp`). Only configuration commands are ever built; OTA, bootloader,
//! flash-erase, and anti-feature opcodes (0x2C, 0x30, 0x31, 0x40, 0x41, 0x55, 0x60) are absent.

use std::time::Duration;

use super::link::Link;
use super::models::*;
use super::mouse::{Error, Group, Mouse, Notice, Presence};

pub const REPORT_LEN: usize = 65;
const REPORT_ID: u8 = 0x05;
const BODY_LEN: usize = 64;
const CHECKSUM_AT: usize = REPORT_LEN - 1;
const SONIX_STAGE_COUNT: usize = 8;

const INFO_WAIT: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 300 });
const REPLY_WAIT: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 500 });
const BATTERY_SETTLE: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 30 });

const STATUS_POLL_OPCODE: u8 = 0xF7;
const SLEEP_OPTIONS: [u32; 8] = [10, 30, 60, 120, 300, 600, 1200, 1800];

const FLAG_LIGHT_OFF: u16 = 1 << 0;
const FLAG_MOTION_SYNC: u16 = 1 << 2;

const LIGHT_OFF: u8 = 0;
const LIGHT_STATIC: u8 = 1;
const LIGHT_BREATHING: u8 = 2;
const LIGHT_NEON: u8 = 3;
const LIGHT_MODE_NORMAL: u8 = 7;

const RATES: [(u32, u8); 7] = [
    (125, 0x08),
    (250, 0x04),
    (500, 0x02),
    (1000, 0x01),
    (2000, 0x84),
    (4000, 0x82),
    (8000, 0x81),
];

/// Every opcode this backend is able to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Opcode {
    SetReset = 0x02,
    SetReport = 0x04,
    SetLedParam = 0x07,
    MouseSetKeyMatrix = 0x50,
    MouseSetOption0 = 0x53,
    MouseSetOption1 = 0x54,
    GetRev = 0x80,
    GetLedParam = 0x87,
    MouseGetOption0 = 0xD3,
    MouseGetOption1 = 0xD4,
}

pub type Frame = [u8; REPORT_LEN];

fn start_frame(opcode: Opcode) -> Frame {
    let mut pkt = [0u8; REPORT_LEN];
    pkt[0] = REPORT_ID;
    pkt[1] = opcode as u8;
    pkt
}

/// BIT7 checksum over `pkt[1..64]` (vendor bytes `0..62`), excluding Report ID `pkt[0]`
/// and the checksum slot `pkt[64]` itself.
pub(crate) fn stamp_bit7_checksum(pkt: &mut Frame) {
    let sum = pkt[1..CHECKSUM_AT]
        .iter()
        .fold(0u32, |acc, &b| acc.wrapping_add(u32::from(b)));
    pkt[CHECKSUM_AT] = (sum & 0x7F) as u8;
}

fn rate_to_code(hz: u32) -> u8 {
    RATES
        .iter()
        .find(|(rate, _)| *rate == hz)
        .map_or(0x01, |(_, code)| *code)
}

fn code_to_rate(code: u8) -> Option<u32> {
    RATES.iter().find(|(_, c)| *c == code).map(|(hz, _)| *hz)
}

/// Rewrites pure white `#FFFFFF` to `#FAFAFA` on the wire so firmware does not treat it as LED off.
fn rgb_to_wire(rgb: [u8; 3]) -> [u8; 3] {
    if rgb == [0xFF, 0xFF, 0xFF] {
        [0xFA, 0xFA, 0xFA]
    } else {
        rgb
    }
}

fn rgb_from_wire(rgb: [u8; 3]) -> [u8; 3] {
    if rgb == [0xFA, 0xFA, 0xFA] {
        [0xFF, 0xFF, 0xFF]
    } else {
        rgb
    }
}

fn light_effect_code(effect: &str) -> u8 {
    match effect {
        "off" => LIGHT_OFF,
        "static" => LIGHT_STATIC,
        "neon" => LIGHT_NEON,
        _ => LIGHT_BREATHING,
    }
}

fn light_effect_name(code: u8) -> &'static str {
    match code {
        LIGHT_OFF => "off",
        LIGHT_STATIC => "static",
        LIGHT_NEON => "neon",
        _ => "breathing",
    }
}

/// Packs the 8-byte LED block shared by `0x07` (`SetLedParam`) and `0x53` (`MouseSetOption0`).
fn pack_led_block(p: &Profile) -> [u8; 8] {
    let effect = light_effect_code(&p.light.effect);
    if effect == LIGHT_OFF {
        return [0u8; 8];
    }
    let speed = 4 - p.light.speed.min(4) as u8;
    let brightness = p.light.brightness.min(6) as u8;
    let rgb = rgb_to_wire(parse_color(&p.light.color).unwrap_or([0xFF, 0x00, 0x00]));
    [effect, speed, brightness, LIGHT_MODE_NORMAL, rgb[0], rgb[1], rgb[2], 0]
}

fn build_get_rev() -> Frame {
    let mut pkt = start_frame(Opcode::GetRev);
    stamp_bit7_checksum(&mut pkt);
    pkt
}

fn build_set_reset() -> Frame {
    let mut pkt = start_frame(Opcode::SetReset);
    stamp_bit7_checksum(&mut pkt);
    pkt
}

fn build_set_rate(hz: u32) -> Frame {
    let mut pkt = start_frame(Opcode::SetReport);
    pkt[2] = 0; // profile 0
    pkt[3] = rate_to_code(hz);
    stamp_bit7_checksum(&mut pkt);
    pkt
}

fn build_set_led(p: &Profile) -> Frame {
    let mut pkt = start_frame(Opcode::SetLedParam);
    let block = pack_led_block(p);
    // Vendor bytes 1..7 map to pkt[2..9].
    pkt[2..9].copy_from_slice(&block[..7]);
    stamp_bit7_checksum(&mut pkt);
    pkt
}

fn build_set_option0(p: &Profile) -> Frame {
    let mut pkt = start_frame(Opcode::MouseSetOption0);
    pkt[9] = 0; // vendor byte 8: profile 0
    pkt[10] = rate_to_code(p.polling_rate_hz); // vendor byte 9
    pkt[11] = p.debounce_ms.min(10) as u8; // vendor byte 10

    let mut flags: u16 = 0;
    if p.light.effect == "off" {
        flags |= FLAG_LIGHT_OFF;
    }
    if p.motion_sync {
        flags |= FLAG_MOTION_SYNC;
    }
    pkt[13..15].copy_from_slice(&flags.to_le_bytes()); // vendor bytes 12..13

    pkt[15] = 1; // buttonChange default
    pkt[16] = 10; // wheelToButton default
    pkt[17] = 10; // buttonToWheel default

    let led = pack_led_block(p);
    pkt[25..33].copy_from_slice(&led); // vendor bytes 24..31

    let sleep = p.sleep_seconds.clamp(10, 1800) as u16;
    let sleep_le = sleep.to_le_bytes();
    for slot in 0..4 {
        let at = 41 + slot * 2; // vendor bytes 40..47 (BT idle/deep, 2.4G idle/deep)
        pkt[at..at + 2].copy_from_slice(&sleep_le);
    }

    pkt[51] = 100; // xSensitivity %
    pkt[52] = 100; // ySensitivity %
    pkt[53] = (p.lod_mm.clamp(1, 3) - 1) as u8; // 0 = 1 mm, 1 = 2 mm, 2 = 3 mm
    pkt[54] = u8::from(p.angle_snapping);
    pkt[55..58].copy_from_slice(&[0, 255, 0]); // high-battery LED
    pkt[58..61].copy_from_slice(&[255, 0, 0]); // low-battery LED
    pkt[61] = 1; // chargingSwitch
    stamp_bit7_checksum(&mut pkt);
    pkt
}

fn build_set_option1(p: &Profile) -> Frame {
    let mut pkt = start_frame(Opcode::MouseSetOption1);
    let count = p.dpi_stage_count.clamp(1, SONIX_STAGE_COUNT);
    let active = p.active_dpi_index.min(count - 1);
    pkt[2] = 0; // vendor byte 1: profile 0
    pkt[3] = active as u8; // vendor byte 2: active stage
    pkt[4] = count as u8; // vendor byte 3: stage count

    for i in 0..SONIX_STAGE_COUNT {
        let dpi = p
            .dpi_stages
            .get(i)
            .map_or(800, |s| s.x.clamp(50, 42_000)) as u16;
        let at = 9 + i * 2; // vendor bytes 8..23
        pkt[at..at + 2].copy_from_slice(&dpi.to_le_bytes());

        let rgb = p
            .dpi_stages
            .get(i)
            .and_then(|s| parse_color(&s.color))
            .unwrap_or([0xFF, 0x00, 0x00]);
        let c_at = 41 + i * 3; // vendor bytes 40..63 (stage 7 B collides with checksum at pkt[64])
        if c_at < REPORT_LEN {
            pkt[c_at] = rgb[0];
        }
        if c_at + 1 < REPORT_LEN {
            pkt[c_at + 1] = rgb[1];
        }
        if c_at + 2 < CHECKSUM_AT {
            pkt[c_at + 2] = rgb[2];
        }
    }
    stamp_bit7_checksum(&mut pkt);
    pkt
}

fn button_action_bytes(index: usize, action: &Action) -> [u8; 4] {
    match (action.kind, action.code.as_str()) {
        (ActionKind::Mouse, "left") => [1, 0, 0x01, 0],
        (ActionKind::Mouse, "right") => [1, 0, 0x02, 0],
        (ActionKind::Mouse, "middle") => [1, 0, 0x04, 0],
        (ActionKind::Mouse, "back") => [1, 0, 0x08, 0],
        (ActionKind::Mouse, "forward") => [1, 0, 0x10, 0],
        (ActionKind::Mouse, "scrollUp") => [1, 0, 0xF0, 0],
        (ActionKind::Mouse, "scrollDown") => [1, 0, 0xF1, 0],
        (ActionKind::Dpi, "loop") => [2, 0, 0x01, 0],
        (ActionKind::Dpi, "up") => [2, 0, 0x02, 0],
        (ActionKind::Dpi, "down") => [2, 0, 0x03, 0],
        (ActionKind::Media, "playPause") => [2, 0xCD, 0x00, 0],
        (ActionKind::Media, "prev") => [2, 0xB6, 0x00, 0],
        (ActionKind::Media, "next") => [2, 0xB5, 0x00, 0],
        (ActionKind::Media, "stop") => [2, 0xB7, 0x00, 0],
        (ActionKind::Media, "volumeUp") => [2, 0xE9, 0x00, 0],
        (ActionKind::Media, "volumeDown") => [2, 0xEA, 0x00, 0],
        (ActionKind::Media, "mute") => [2, 0xE2, 0x00, 0],
        (ActionKind::Keyboard, _) => [
            0,
            action.mods.unwrap_or(0) as u8 & 0x0F,
            action.key.unwrap_or(0) as u8,
            0,
        ],
        (ActionKind::Off, _) => [0, 0, 0, 0],
        _ => button_action_bytes(index, &Action::factory(index)),
    }
}

fn build_set_button(index: usize, action: &Action) -> Frame {
    let mut pkt = start_frame(Opcode::MouseSetKeyMatrix);
    pkt[2] = 0; // vendor byte 1: profile 0
    pkt[3] = index as u8; // vendor byte 2: button index
    let bytes = button_action_bytes(index, action);
    pkt[9..13].copy_from_slice(&bytes); // vendor bytes 8..11
    stamp_bit7_checksum(&mut pkt);
    pkt
}

fn build_read_request(opcode: Opcode) -> Frame {
    let mut pkt = start_frame(opcode);
    if matches!(opcode, Opcode::MouseGetOption0 | Opcode::MouseGetOption1) {
        pkt[2] = 0; // profile 0
    }
    stamp_bit7_checksum(&mut pkt);
    pkt
}

fn strip_report_id(reply: &[u8]) -> &[u8] {
    if reply.first() == Some(&REPORT_ID) {
        &reply[1..]
    } else {
        reply
    }
}

/// Extracts charge percent (1..=100) from GET_FEATURE report `0x05` after the `0xF7` status poll.
/// Captured real-hardware frame: `05 00 00 64 01 01 01 02` -> `Some(100)`.
/// Zero charge or non-zero padding bytes mean unknown / transient garbage -> `None`.
pub(crate) fn parse_battery_charge(frame: &[u8]) -> Option<u8> {
    if frame.len() < 4 {
        return None;
    }
    let charge_idx = if frame[0] == REPORT_ID { 3 } else { 2 };
    if frame[1..charge_idx].iter().any(|&b| b != 0) {
        return None;
    }
    let charge = frame[charge_idx];
    if charge == 0 {
        return None;
    }
    Some(charge.min(100))
}

fn items(kind: ActionKind, list: &[(&'static str, &'static str)]) -> Vec<ActionItem> {
    list.iter()
        .map(|&(code, label)| ActionItem { kind, code, label })
        .collect()
}

pub fn caps(pid: u16) -> Caps {
    let fast = matches!(pid, 0x5008 | 0x5007);
    Caps {
        dpi: DpiCaps {
            min: 50,
            max: 42_000,
            step: 50,
            max_stages: SONIX_STAGE_COUNT,
            split_xy: false,
            colors: true,
            coarse: None,
        },
        polling_rates: RATES
            .iter()
            .map(|(hz, _)| *hz)
            .filter(|hz| *hz <= 1000 || fast)
            .collect(),
        lod_mm: vec![1, 2, 3],
        debounce: Some(Range { min: 0, max: 10, step: 1 }),
        sleep: Some(SleepCaps {
            range: Range { min: 10, max: 1800, step: 10 },
            options: SLEEP_OPTIONS.to_vec(),
        }),
        toggles: vec![
            Toggle {
                key: "angleSnapping",
                label: "Linha reta",
                hint: "Corrige pequenos desvios ao mover em linha reta",
            },
            Toggle {
                key: "motionSync",
                label: "Motion Sync",
                hint: "Suavização do movimento do sensor",
            },
        ],
        light: Some(LightCaps {
            effects: vec![
                Effect { id: "static", label: "Constante", color: true, speed: false, brightness: true },
                Effect { id: "breathing", label: "Respiração", color: true, speed: true, brightness: true },
                Effect { id: "neon", label: "Neon", color: false, speed: true, brightness: true },
                Effect { id: "off", label: "Desligada", color: false, speed: false, brightness: false },
            ],
            brightness: Span { min: 0, max: 6 },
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
                    ],
                ),
            },
            ActionGroup {
                group: "Avançado",
                items: vec![
                    ActionItem { kind: ActionKind::Keyboard, code: "", label: "Tecla ou atalho" },
                    ActionItem { kind: ActionKind::Off, code: "", label: "Desativado" },
                ],
            },
        ],
        macros: None,
    }
}

pub struct Sonix {
    link: Box<dyn Link>,
    pid: u16,
    product_name: String,
    version: u16,
    raw_info: Vec<u8>,
    is_wireless: bool,
}

impl Sonix {
    pub fn connect(link: Box<dyn Link>, pid: u16, product_name: String) -> Result<Self, Error> {
        let is_wireless = matches!(pid, 0x5007 | 0x4026 | 0x4027);
        let mut m = Self {
            link,
            pid,
            product_name,
            version: 0,
            raw_info: Vec::new(),
            is_wireless,
        };
        m.identify()?;
        Ok(m)
    }

    fn identify(&mut self) -> Result<(), Error> {
        let req = build_get_rev();
        self.link.write(&req)?;
        let reply = match self.link.read(INFO_WAIT)? {
            Some(bytes) => Some(bytes),
            None => self.link.get_feature(REPORT_ID, REPORT_LEN).ok(),
        };
        if let Some(bytes) = reply {
            let body = strip_report_id(&bytes);
            if body.len() >= 3 && body[0] == Opcode::GetRev as u8 {
                self.version = u16::from_le_bytes([body[1], body[2]]);
                self.raw_info = bytes;
                return Ok(());
            }
        }
        if self.is_wireless {
            // Sleeping 2.4 GHz dongles may stay silent until the mouse wakes.
            Ok(())
        } else {
            Err(Error::NoReply)
        }
    }

    fn read_group_body(&mut self, opcode: Opcode, alt_opcode: Opcode) -> Result<Option<Vec<u8>>, Error> {
        let req = build_read_request(opcode);
        self.link.write(&req)?;
        let reply = match self.link.read(REPLY_WAIT)? {
            Some(bytes) => Some(bytes),
            None => self.link.get_feature(REPORT_ID, REPORT_LEN).ok(),
        };
        let Some(bytes) = reply else {
            return Ok(None);
        };
        let body = strip_report_id(&bytes);
        if body.len() < BODY_LEN || (body[0] != opcode as u8 && body[0] != alt_opcode as u8) {
            return Ok(None);
        }
        Ok(Some(body[..BODY_LEN].to_vec()))
    }
}

const NON_AJ179_MARKERS: &[&str] = &["aj159", "aj139", "aj199", "ak", "keyboard", "teclado"];

impl Mouse for Sonix {
    fn protocol(&self) -> &'static str {
        "sonix"
    }

    fn model(&self) -> String {
        let trimmed = self.product_name.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("179") {
            if lower.contains("titan") {
                "AJ179 V2 TITAN".into()
            } else if lower.contains("apex") {
                "AJ179 APEX".into()
            } else if lower.contains("pro") {
                "AJ179 PRO".into()
            } else {
                trimmed.into()
            }
        } else if lower.contains("159")
            || lower.contains("139")
            || NON_AJ179_MARKERS.iter().any(|m| lower.contains(m))
        {
            trimmed.into()
        } else {
            match self.pid {
                0x5008 => "AJ179 APEX".into(),
                0x5007 => "AJ179 APEX (2.4G 8K)".into(),
                0x4026 | 0x4027 => "AJ179 APEX / PRO / TITAN".into(),
                _ => "AJ179 (SONiX)".into(),
            }
        }
    }

    fn firmware(&self) -> String {
        match self.version {
            0 => "--".into(),
            v => format!("v{:x}.{:02x}", v >> 8, v & 0xFF),
        }
    }

    fn write_lock(&self) -> Option<String> {
        let lower = self.product_name.to_ascii_lowercase();
        let non_aj179 =
            !lower.contains("179") && NON_AJ179_MARKERS.iter().any(|marker| lower.contains(marker));
        if non_aj179 {
            Some(format!(
                "O aparelho conectado se identifica como {}, não como AJ179. Para não estragar a configuração dele, este app não grava nada.",
                self.model()
            ))
        } else {
            None
        }
    }

    fn caps(&self) -> Caps {
        caps(self.pid)
    }

    fn groups(&self) -> &'static [Group] {
        &[
            Group::Rate,
            Group::Dpi,
            Group::Light,
            Group::Sensor,
            Group::Buttons,
        ]
    }

    fn encode(&self, group: Group, profile: &Profile) -> Vec<Vec<u8>> {
        match group {
            Group::Rate => vec![build_set_rate(profile.polling_rate_hz).to_vec()],
            Group::Dpi => vec![build_set_option1(profile).to_vec()],
            Group::Light => vec![build_set_led(profile).to_vec()],
            Group::Sensor => vec![build_set_option0(profile).to_vec()],
            Group::Buttons => (0..BUTTON_COUNT)
                .map(|i| build_set_button(i, &profile.action(i)).to_vec())
                .collect(),
            Group::Colors | Group::Power | Group::Macros => Vec::new(),
        }
    }

    fn write(&mut self, _group: Group, payloads: &[Vec<u8>]) -> Result<(), Error> {
        for frame in payloads {
            self.link.write(frame)?;
        }
        Ok(())
    }

    fn read(&mut self, group: Group) -> Result<Option<Vec<u8>>, Error> {
        match group {
            Group::Dpi => self.read_group_body(Opcode::MouseGetOption1, Opcode::MouseSetOption1),
            Group::Sensor => {
                self.read_group_body(Opcode::MouseGetOption0, Opcode::MouseSetOption0)
            }
            Group::Light => self.read_group_body(Opcode::GetLedParam, Opcode::SetLedParam),
            Group::Rate | Group::Buttons | Group::Colors | Group::Power | Group::Macros => Ok(None),
        }
    }

    fn same(&self, group: Group, profile: &Profile, live: &[u8]) -> bool {
        match group {
            Group::Dpi => {
                if live.len() < BODY_LEN {
                    return false;
                }
                let want = build_set_option1(profile);
                // Compare profile/active/count (vendor bytes 1..4) and 8 LE DPI values (8..24).
                if live[1..4] != want[2..5] || live[8..24] != want[9..25] {
                    return false;
                }
                // Compare RGB bytes 40..63 (skip vendor byte 63, which is the BIT7 checksum slot).
                let count = profile.dpi_stage_count.clamp(1, SONIX_STAGE_COUNT);
                for i in 0..count {
                    let base = 40 + i * 3;
                    for c in 0..3 {
                        if base + c < 63 && live[base + c] != want[base + c + 1] {
                            return false;
                        }
                    }
                }
                true
            }
            Group::Sensor => {
                if live.len() < BODY_LEN {
                    return false;
                }
                let want = build_set_option0(profile);
                live[9] == want[10]
                    && live[10] == want[11]
                    && (live[12] & FLAG_MOTION_SYNC as u8) == (want[13] & FLAG_MOTION_SYNC as u8)
                    && live[44..46] == want[45..47]
                    && live[52] == want[53]
                    && live[53] == want[54]
            }
            Group::Light => {
                if live.len() < 8 {
                    return false;
                }
                let want = pack_led_block(profile);
                if want[0] == LIGHT_OFF {
                    return live[1] == LIGHT_OFF;
                }
                live[1..4] == want[..3] && live[5..8] == want[4..7]
            }
            _ => true,
        }
    }

    fn decode(&self, group: Group, live: &[u8], profile: &mut Profile) {
        match group {
            Group::Dpi => {
                if live.len() < BODY_LEN {
                    return;
                }
                let count = (live[3] as usize).clamp(1, SONIX_STAGE_COUNT);
                profile.dpi_stage_count = count;
                profile.active_dpi_index = (live[2] as usize).min(count - 1);
                if profile.dpi_stages.len() < SONIX_STAGE_COUNT {
                    profile.dpi_stages.resize(
                        SONIX_STAGE_COUNT,
                        DpiStage { x: 800, y: 800, color: "#ff0000".into() },
                    );
                }
                for (i, stage) in profile.dpi_stages.iter_mut().enumerate().take(SONIX_STAGE_COUNT) {
                    let at = 8 + i * 2;
                    let dpi = u16::from_le_bytes([live[at], live[at + 1]]) as u32;
                    if (50..=42_000).contains(&dpi) {
                        stage.x = dpi;
                        stage.y = dpi;
                    }
                    let c_at = 40 + i * 3;
                    if c_at + 1 < 63 {
                        let b = if c_at + 2 < 63 { live[c_at + 2] } else { 0 };
                        stage.color = format!("#{:02x}{:02x}{b:02x}", live[c_at], live[c_at + 1]);
                    }
                }
            }
            Group::Sensor => {
                if live.len() < BODY_LEN {
                    return;
                }
                if let Some(hz) = code_to_rate(live[9]) {
                    profile.polling_rate_hz = hz;
                }
                profile.debounce_ms = (live[10] as u32).min(10);
                profile.motion_sync = (u16::from(live[12]) & FLAG_MOTION_SYNC) != 0;
                let sleep = u16::from_le_bytes([live[44], live[45]]) as u32;
                if (10..=1800).contains(&sleep) {
                    profile.sleep_seconds = sleep;
                }
                profile.lod_mm = (live[52] as u32).min(2) + 1;
                profile.angle_snapping = live[53] != 0;
            }
            Group::Light => {
                if live.len() < 8 {
                    return;
                }
                profile.light.effect = light_effect_name(live[1]).into();
                profile.light.speed = 4 - (live[2] as u32).min(4);
                profile.light.brightness = (live[3] as u32).min(6);
                let rgb = rgb_from_wire([live[5], live[6], live[7]]);
                profile.light.color = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
            }
            _ => {}
        }
    }

    fn factory_reset(&mut self) -> Result<(), Error> {
        let req = build_set_reset();
        self.link.write(&req)?;
        Ok(())
    }

    fn presence(&mut self) -> Result<Presence, Error> {
        if !self.is_wireless {
            // Wired SKU has no battery; emit zero HID writes.
            return Ok(Presence { online: true, battery: None, charging: false });
        }
        let mut poll_pkt = [0u8; REPORT_LEN];
        poll_pkt[0] = 0x00;
        poll_pkt[1] = STATUS_POLL_OPCODE;
        let _ = self.link.set_feature(&poll_pkt);
        if !BATTERY_SETTLE.is_zero() {
            std::thread::sleep(BATTERY_SETTLE);
        }
        let battery = self
            .link
            .get_feature(REPORT_ID, REPORT_LEN)
            .ok()
            .and_then(|frame| parse_battery_charge(&frame));
        Ok(Presence { online: true, battery, charging: false })
    }

    fn poll(&mut self, wait: Duration) -> Result<Option<Notice>, Error> {
        let _ = self.link.read(wait)?;
        Ok(None)
    }

    fn raw_identity(&self) -> Vec<u8> {
        self.raw_info.clone()
    }
}

#[cfg(test)]
#[path = "sonix_tests.rs"]
mod tests;
