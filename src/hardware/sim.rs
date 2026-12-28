//! Simulated AJ179 with the current firmware, following docs/protocolo-novo.md to the letter.
//! It is the demonstration's mouse and the tests' mouse, so it rejects every frame that a real one
//! could misread: wrong size, bad checksum, unknown command or value out of range.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use super::link::{Link, LinkError};
use super::novo::REPORT_LEN;

const ERROR_DEVICE_NOT_CONNECTED: u32 = 1167;

#[derive(Debug, Clone, PartialEq)]
pub struct Registers {
    pub dev_id: [u8; 4],
    pub version: u16,
    pub sensor_type: u8,
    pub rate_limit: u8,
    pub battery: u8,
    pub charging: bool,
    pub online: bool,

    pub rate: u8,
    pub dpi: [u8; 25],
    pub colors: [u8; 18],
    pub light: [u8; 2],
    pub sensor: [u8; 3],
    pub power: [u8; 4],
    pub buttons: [u8; 18],
    /// Button index to its events.
    pub macros: HashMap<u8, Vec<u8>>,
}

impl Default for Registers {
    fn default() -> Self {
        let mut dpi = [0u8; 25];
        dpi[0] = 0x16;
        for (i, wire) in [7u8, 15, 23, 31, 47, 63].into_iter().enumerate() {
            dpi[1 + 4 * i] = wire;
            dpi[3 + 4 * i] = wire;
        }
        Self {
            dev_id: *b"M179",
            version: 0x0102,
            sensor_type: 0x95,
            rate_limit: 0x08,
            battery: 82,
            charging: false,
            online: true,
            rate: 0x01,
            dpi,
            colors: [
                0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00, 0xFF, 0xFF, 0xFF, 0xFF,
                0x00, 0x80, 0x00, 0x80,
            ],
            light: [2, 0x42],
            sensor: [1, 0, 0],
            power: [30, 0, 0, 8],
            buttons: [
                0x10, 0x01, 0x00, 0x10, 0x02, 0x00, 0x10, 0x04, 0x00, 0x10, 0x08, 0x00, 0x10, 0x10,
                0x00, 0x40, 0x01, 0x00,
            ],
            macros: HashMap::new(),
        }
    }
}

/// Misbehaviour the tests ask for.
#[derive(Debug, Default)]
pub struct Faults {
    /// Replies do not repeat the command number.
    pub no_echo: bool,
    /// How many of the next requests get no answer. The mouse still obeys them.
    pub silent: usize,
    /// Commands whose writes are acknowledged and then forgotten.
    pub forgets: Vec<u8>,
    pub unplugged: bool,
    /// Packets delivered right before the next answer.
    pub before_reply: Vec<Vec<u8>>,
}

#[derive(Debug, Default)]
pub struct State {
    pub regs: Registers,
    pub faults: Faults,
    /// Every frame received, for the tests to inspect.
    pub received: Vec<Vec<u8>>,
    /// Frames that a real mouse could have misread.
    pub rejected: Vec<Vec<u8>>,
    replies: VecDeque<Vec<u8>>,
    macro_parts: Vec<u8>,
}

impl State {
    pub fn notify(&mut self, packet: &[u8]) {
        self.replies.push_back(with_report_id(packet));
    }
}

/// Handle to one simulated mouse. Clones share it, like two programs talking to the same device.
#[derive(Clone, Default)]
pub struct Sim(Arc<Mutex<State>>);

impl Sim {
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn with_report_id(packet: &[u8]) -> Vec<u8> {
    let mut report = vec![0u8; REPORT_LEN];
    report[1..=packet.len()].copy_from_slice(packet);
    report
}

impl Link for Sim {
    fn write(&mut self, report: &[u8]) -> Result<(), LinkError> {
        let mut s = self.state();
        if s.faults.unplugged {
            return Err(LinkError(ERROR_DEVICE_NOT_CONNECTED));
        }
        s.received.push(report.to_vec());
        let Some(data) = s.obey(report) else {
            s.rejected.push(report.to_vec());
            return Ok(());
        };
        if s.faults.silent > 0 {
            s.faults.silent -= 1;
            return Ok(());
        }
        for packet in std::mem::take(&mut s.faults.before_reply) {
            s.notify(&packet);
        }
        let mut reply = vec![if s.faults.no_echo { 0 } else { report[1] }, 0, 0, data.len() as u8];
        reply.extend(data);
        s.notify(&reply);
        Ok(())
    }

    fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, LinkError> {
        {
            let mut s = self.state();
            if s.faults.unplugged {
                return Err(LinkError(ERROR_DEVICE_NOT_CONNECTED));
            }
            if let Some(r) = s.replies.pop_front() {
                return Ok(Some(r));
            }
        }
        std::thread::sleep(wait);
        Ok(self.state().replies.pop_front())
    }

    fn set_feature(&mut self, _: &[u8]) -> Result<(), LinkError> {
        Err(LinkError(1))
    }

    fn get_feature(&mut self, _: u8, _: usize) -> Result<Vec<u8>, LinkError> {
        Err(LinkError(1))
    }
}

impl State {
    /// Runs one frame and returns the data of its answer, or `None` when the frame is not valid.
    fn obey(&mut self, w: &[u8]) -> Option<Vec<u8>> {
        let sum = w.get(5..32)?.iter().fold(0u8, |a, b| a.wrapping_add(*b));
        if w.len() != REPORT_LEN || w[0] != 0 || w[2] != 0 || w[32] != sum {
            return None;
        }
        let (command, block, len, data) = (w[1], w[3], w[4] as usize, &w[5..32]);
        if command >= 0x10 {
            return (block == 0 && w[4..].iter().all(|b| *b == 0))
                .then(|| self.answer(command))
                .flatten();
        }
        if self.faults.forgets.contains(&command) {
            return Some(vec![]);
        }
        let single = |want: usize| block == 1 && len == want;
        let r = &mut self.regs;
        match command {
            0x02 if single(1) && [1, 2, 4, 8, 16, 32, 64].contains(&data[0]) => r.rate = data[0],
            0x03 if single(0x25) && valid_dpi(data) => r.dpi.copy_from_slice(&data[..25]),
            0x04 if single(0x12) => r.colors.copy_from_slice(&data[..18]),
            0x05 if valid_light(block, len, data) => r.light.copy_from_slice(&data[..2]),
            0x06 if single(5) && matches!(data[..3], [1 | 2, 0 | 1, 0 | 1]) => {
                r.sensor.copy_from_slice(&data[..3])
            }
            0x07 if single(4) && matches!(data[..4], [1..=180, 0 | 1, 0 | 1, 0..=20]) => {
                r.power.copy_from_slice(&data[..4])
            }
            0x08 => return self.take_macro(block, len, data),
            0x09 if single(0x0F) && data[18..].iter().all(|b| *b == 0) => {
                r.buttons.copy_from_slice(&data[..18])
            }
            0x0F if single(1) && data[0] == 0xFF => {
                *r = Registers {
                    dev_id: r.dev_id,
                    version: r.version,
                    sensor_type: r.sensor_type,
                    rate_limit: r.rate_limit,
                    battery: r.battery,
                    charging: r.charging,
                    online: r.online,
                    ..Registers::default()
                }
            }
            _ => return None,
        }
        Some(vec![])
    }

    /// Blocks must come in order, starting at 0, and only the last may be shorter than 27 bytes.
    fn take_macro(&mut self, block: u8, len: usize, data: &[u8]) -> Option<Vec<u8>> {
        let (index, total) = ((block >> 4) as usize, (block & 0x0F) as usize);
        // A macro that fits in one frame goes with block 1 instead of 0 of 1.
        let (index, total) = if block == 1 { (0, 1) } else { (index, total) };
        if index == 0 {
            self.macro_parts.clear();
        }
        let last = index + 1 == total;
        let in_order = self.macro_parts.len() == index * 27 && index < total;
        if !in_order || len == 0 || len > 27 || (!last && len != 27) {
            return None;
        }
        self.macro_parts.extend_from_slice(&data[..len]);
        if last {
            let parts = std::mem::take(&mut self.macro_parts);
            let (button, events) = parts.split_first()?;
            if *button > 5 || events.is_empty() || events.len() % 4 != 0 {
                return None;
            }
            self.regs.macros.insert(*button, events.to_vec());
        }
        Some(vec![])
    }

    fn answer(&self, command: u8) -> Option<Vec<u8>> {
        let r = &self.regs;
        Some(match command {
            0x10 => {
                let id = if r.online { r.dev_id } else { [0; 4] };
                let [lo, hi] = r.version.to_le_bytes();
                let state = [
                    lo,
                    hi,
                    r.sensor_type,
                    r.rate_limit,
                    r.charging as u8,
                    r.battery,
                    r.online as u8,
                ];
                [&id[..], &state[..]].concat()
            }
            0x12 => vec![r.rate],
            0x13 => r.dpi.to_vec(),
            0x14 => r.colors.to_vec(),
            0x15 => r.light.to_vec(),
            0x16 => r.sensor.to_vec(),
            0x17 => r.power.to_vec(),
            _ => return None,
        })
    }
}

fn valid_dpi(d: &[u8]) -> bool {
    let (index, count) = (d[0] >> 4, d[0] & 0x0F);
    let in_range = d[1..25]
        .as_chunks::<2>()
        .0
        .iter()
        .all(|w| u16::from_le_bytes([w[0], w[1]]) <= 519);
    (1..=6).contains(&count) && index < count && in_range
}

fn valid_light(block: u8, len: usize, d: &[u8]) -> bool {
    let level_ok = d[1] >> 4 <= 4 && d[1] & 0x0F <= 4;
    block == 1 && level_ok && matches!((d[0], len), (0, 2) | (3, 5)) || (d[0] == 2 && len == 0x18 && d[2] == 7)
}
