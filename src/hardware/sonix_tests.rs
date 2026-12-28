use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::hardware::link::LinkError;
use super::*;

#[derive(Default)]
struct MockState {
    writes: Vec<Vec<u8>>,
    feature_writes: Vec<Vec<u8>>,
    reads: VecDeque<Vec<u8>>,
    feature_reads: VecDeque<Vec<u8>>,
    write_error: Option<u32>,
}

#[derive(Clone, Default)]
struct MockSonixLink {
    state: Arc<Mutex<MockState>>,
}

impl MockSonixLink {
    fn queue_rev(version: u16) -> Self {
        let link = Self::default();
        let le = version.to_le_bytes();
        let mut reply = vec![0u8; REPORT_LEN];
        reply[0] = REPORT_ID;
        reply[1] = Opcode::GetRev as u8;
        reply[2] = le[0];
        reply[3] = le[1];
        link.state.lock().unwrap().reads.push_back(reply);
        link
    }
}

impl Link for MockSonixLink {
    fn write(&mut self, report: &[u8]) -> Result<(), LinkError> {
        let mut st = self.state.lock().unwrap();
        if let Some(code) = st.write_error {
            return Err(LinkError(code));
        }
        st.writes.push(report.to_vec());
        Ok(())
    }

    fn read(&mut self, _wait: Duration) -> Result<Option<Vec<u8>>, LinkError> {
        Ok(self.state.lock().unwrap().reads.pop_front())
    }

    fn set_feature(&mut self, report: &[u8]) -> Result<(), LinkError> {
        let mut st = self.state.lock().unwrap();
        st.feature_writes.push(report.to_vec());
        Ok(())
    }

    fn get_feature(&mut self, _report_id: u8, _len: usize) -> Result<Vec<u8>, LinkError> {
        self.state
            .lock()
            .unwrap()
            .feature_reads
            .pop_front()
            .ok_or(LinkError(1167))
    }
}

fn bit7_of(pkt: &[u8]) -> u8 {
    pkt[1..64]
        .iter()
        .fold(0u32, |sum, &b| sum.wrapping_add(u32::from(b))) as u8
        & 0x7F
}

fn make_profile() -> Profile {
    let mut p = Profile::default();
    p.sanitize(&caps(0x5008));
    p
}

#[test]
fn bit7_checksum_masks_high_bit() {
    let pkt = build_set_rate(8000);
    assert_eq!(pkt[0], REPORT_ID);
    assert_eq!(pkt[1], Opcode::SetReport as u8);
    assert_eq!(pkt[3], 0x81);
    // Raw sum = 0x04 + 0x81 = 0x85; BIT7 must yield 0x05.
    assert_eq!(pkt[64], 0x05);
    assert_eq!(pkt[64], bit7_of(&pkt));
    assert_ne!(pkt[64], 0x85);
}

#[test]
fn get_rev_connect_and_raw_identity() {
    let link = MockSonixLink::queue_rev(0x015A);
    let state = link.state.clone();
    let mouse = Sonix::connect(Box::new(link), 0x5008, "AJ179 APEX".into()).unwrap();
    assert_eq!(mouse.protocol(), "sonix");
    assert_eq!(mouse.firmware(), "v1.5a");
    assert_eq!(mouse.raw_identity().len(), REPORT_LEN);
    let sent = &state.lock().unwrap().writes[0];
    assert_eq!(sent[0], REPORT_ID);
    assert_eq!(sent[1], Opcode::GetRev as u8);
    assert_eq!(sent[64], bit7_of(sent));

    // Broken link fails with Error::Gone.
    let broken = MockSonixLink::default();
    broken.state.lock().unwrap().write_error = Some(1167);
    assert!(matches!(
        Sonix::connect(Box::new(broken), 0x5008, "AJ179 APEX".into()),
        Err(Error::Gone(1167))
    ));
}

#[test]
fn polling_rate_wire_codes() {
    let expected = [
        (125, 0x08),
        (250, 0x04),
        (500, 0x02),
        (1000, 0x01),
        (2000, 0x84),
        (4000, 0x82),
        (8000, 0x81),
    ];
    for (hz, code) in expected {
        let pkt = build_set_rate(hz);
        assert_eq!(pkt[1], Opcode::SetReport as u8);
        assert_eq!(pkt[2], 0);
        assert_eq!(pkt[3], code);
        assert_eq!(pkt[64], bit7_of(&pkt));
    }
    assert_eq!(caps(0x5008).polling_rates, [125, 250, 500, 1000, 2000, 4000, 8000]);
    assert_eq!(caps(0x5007).polling_rates, [125, 250, 500, 1000, 2000, 4000, 8000]);
    assert_eq!(caps(0x4026).polling_rates, [125, 250, 500, 1000]);
    assert_eq!(caps(0x4027).polling_rates, [125, 250, 500, 1000]);
}

#[test]
fn dpi_table_round_trip_and_stage7_checksum_slot() {
    let mouse = Sonix::connect(
        Box::new(MockSonixLink::queue_rev(0x0100)),
        0x5008,
        "AJ179 APEX".into(),
    )
    .unwrap();
    let mut p = make_profile();
    p.dpi_stage_count = 8;
    p.active_dpi_index = 7;
    for (i, stage) in p.dpi_stages.iter_mut().enumerate().take(8) {
        *stage = DpiStage {
            x: 400 * (i as u32 + 1),
            y: 400 * (i as u32 + 1),
            color: format!("#{:02x}{:02x}{:02x}", i * 20 + 10, i * 15 + 5, i * 25 + 1),
        };
    }

    let pkt = &mouse.encode(Group::Dpi, &p)[0];
    assert_eq!(pkt[0], REPORT_ID);
    assert_eq!(pkt[1], Opcode::MouseSetOption1 as u8);
    assert_eq!(pkt[2], 0);
    assert_eq!(pkt[3], 7);
    assert_eq!(pkt[4], 8);
    assert_eq!(pkt[64], bit7_of(pkt));
    // Vendor byte 63 (pkt[64]) holds the checksum, not stage 7's blue channel.
    assert!(mouse.same(Group::Dpi, &p, &pkt[1..]));

    let mut decoded = make_profile();
    mouse.decode(Group::Dpi, &pkt[1..], &mut decoded);
    assert_eq!(decoded.dpi_stage_count, 8);
    assert_eq!(decoded.active_dpi_index, 7);
    for i in 0..8 {
        assert_eq!(decoded.dpi_stages[i].x, p.dpi_stages[i].x);
    }
    assert_eq!(decoded.dpi_stages[0].color, p.dpi_stages[0].color);
    assert_eq!(decoded.dpi_stages[6].color, p.dpi_stages[6].color);
}

#[test]
fn omnibus_option0_round_trip() {
    let mouse = Sonix::connect(
        Box::new(MockSonixLink::queue_rev(0x0100)),
        0x5008,
        "AJ179 APEX".into(),
    )
    .unwrap();
    let mut p = make_profile();
    p.polling_rate_hz = 4000;
    p.debounce_ms = 6;
    p.motion_sync = true;
    p.angle_snapping = true;
    p.lod_mm = 3;
    p.sleep_seconds = 600;

    let pkt = &mouse.encode(Group::Sensor, &p)[0];
    assert_eq!(pkt[1], Opcode::MouseSetOption0 as u8);
    assert_eq!(pkt[10], 0x82);
    assert_eq!(pkt[11], 6);
    assert_eq!(pkt[13] & FLAG_MOTION_SYNC as u8, FLAG_MOTION_SYNC as u8);
    assert_eq!(pkt[53], 2);
    assert_eq!(pkt[54], 1);
    assert_eq!(pkt[64], bit7_of(pkt));
    assert!(mouse.same(Group::Sensor, &p, &pkt[1..]));

    let mut decoded = make_profile();
    mouse.decode(Group::Sensor, &pkt[1..], &mut decoded);
    assert_eq!(decoded.polling_rate_hz, 4000);
    assert_eq!(decoded.debounce_ms, 6);
    assert!(decoded.motion_sync);
    assert!(decoded.angle_snapping);
    assert_eq!(decoded.lod_mm, 3);
    assert_eq!(decoded.sleep_seconds, 600);
}

#[test]
fn led_white_sentinel_and_inverted_speed() {
    let mouse = Sonix::connect(
        Box::new(MockSonixLink::queue_rev(0x0100)),
        0x5008,
        "AJ179 APEX".into(),
    )
    .unwrap();
    let mut p = make_profile();
    p.light = Light {
        effect: "static".into(),
        brightness: 5,
        speed: 1,
        color: "#ffffff".into(),
    };

    let pkt = &mouse.encode(Group::Light, &p)[0];
    assert_eq!(pkt[1], Opcode::SetLedParam as u8);
    assert_eq!(pkt[2], LIGHT_STATIC);
    assert_eq!(pkt[3], 3); // 4 - 1
    assert_eq!(pkt[4], 5);
    assert_eq!(&pkt[6..9], &[0xFA, 0xFA, 0xFA]);
    assert_eq!(pkt[64], bit7_of(pkt));
    assert!(mouse.same(Group::Light, &p, &pkt[1..]));

    let mut decoded = make_profile();
    mouse.decode(Group::Light, &pkt[1..], &mut decoded);
    assert_eq!(decoded.light.effect, "static");
    assert_eq!(decoded.light.speed, 1);
    assert_eq!(decoded.light.brightness, 5);
    assert_eq!(decoded.light.color, "#ffffff");
}

#[test]
fn buttons_and_factory_reset_frames() {
    let mouse = Sonix::connect(
        Box::new(MockSonixLink::queue_rev(0x0100)),
        0x5008,
        "AJ179 APEX".into(),
    )
    .unwrap();
    let mut p = make_profile();
    p.buttons[4].action = Action::new(ActionKind::Mouse, "forward");
    let frames = mouse.encode(Group::Buttons, &p);
    assert_eq!(frames.len(), BUTTON_COUNT);
    assert_eq!(frames[4][1], Opcode::MouseSetKeyMatrix as u8);
    assert_eq!(frames[4][2], 0);
    assert_eq!(frames[4][3], 4);
    assert_eq!(&frames[4][9..13], &[1, 0, 0x10, 0]);
    assert_eq!(frames[4][64], bit7_of(&frames[4]));

    let reset = build_set_reset();
    assert_eq!(reset[0], REPORT_ID);
    assert_eq!(reset[1], Opcode::SetReset as u8);
    assert_eq!(reset[64], bit7_of(&reset));
}

#[test]
fn battery_parsing_and_wired_presence_is_silent() {
    assert_eq!(
        parse_battery_charge(&[0x05, 0x00, 0x00, 0x64, 0x01, 0x01, 0x01, 0x02]),
        Some(100)
    );
    assert_eq!(
        parse_battery_charge(&[0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        None
    );
    assert_eq!(
        parse_battery_charge(&[0x05, 0xAD, 0x04, 0x55, 0x00, 0x00, 0x00, 0x00]),
        None
    );

    let wired_link = MockSonixLink::queue_rev(0x0100);
    let wired_state = wired_link.state.clone();
    let mut wired = Sonix::connect(Box::new(wired_link), 0x5008, "AJ179 APEX".into()).unwrap();
    wired_state.lock().unwrap().writes.clear();
    let p = wired.presence().unwrap();
    assert_eq!(p, Presence { online: true, battery: None, charging: false });
    assert!(wired_state.lock().unwrap().writes.is_empty());
    assert!(wired_state.lock().unwrap().feature_writes.is_empty());

    let wireless_link = MockSonixLink::queue_rev(0x0100);
    wireless_link
        .state
        .lock()
        .unwrap()
        .feature_reads
        .push_back(vec![0x05, 0x00, 0x00, 0x4E, 0x01, 0x01, 0x01, 0x02]);
    let mut wireless =
        Sonix::connect(Box::new(wireless_link), 0x5007, "AJ179 APEX".into()).unwrap();
    assert_eq!(
        wireless.presence().unwrap(),
        Presence { online: true, battery: Some(78), charging: false }
    );
}

#[test]
fn model_names_and_write_lock() {
    let cases = [
        (0x5008, "AJAZZ AJ179 APEX", "AJ179 APEX", false),
        (0x4026, "AJ179 PRO", "AJ179 PRO", false),
        (0x5007, "AJ179 V2 TITAN", "AJ179 V2 TITAN", false),
        (0x4027, "2.4G Wireless Receiver", "AJ179 APEX / PRO / TITAN", false),
        (0x5008, "AJAZZ AJ159 APEX", "AJAZZ AJ159 APEX", true),
        (0x4027, "AK820 Keyboard", "AK820 Keyboard", true),
    ];
    for (pid, name, expected_model, locked) in cases {
        let mouse = Sonix::connect(
            Box::new(MockSonixLink::queue_rev(0x0100)),
            pid,
            name.into(),
        )
        .unwrap();
        assert_eq!(mouse.model(), expected_model);
        assert_eq!(mouse.write_lock().is_some(), locked);
    }
}

#[test]
fn garbage_from_mouse_never_panics() {
    let mouse = Sonix::connect(
        Box::new(MockSonixLink::queue_rev(0x0100)),
        0x5008,
        "AJ179 APEX".into(),
    )
    .unwrap();
    for fill in [0x00, 0x01, 0x7F, 0xFF] {
        for &group in mouse.groups() {
            let live = vec![fill; BODY_LEN];
            let mut p = make_profile();
            mouse.decode(group, &live, &mut p);
            let _ = mouse.same(group, &p, &live);
            p.sanitize(&mouse.caps());
            assert!(!mouse.encode(group, &p).is_empty());
        }
    }
}
