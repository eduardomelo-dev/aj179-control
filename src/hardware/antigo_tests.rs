//! Tests for the legacy firmware against tests/vetores-antigo.json and a simulated feature device.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use super::*;
use crate::hardware::link::LinkError;

#[derive(Default)]
struct SimOldState {
    dev_id: [u8; 4],
    sensor: u8,
    battery: u8,
    charge_state: u8,
    online: bool,
    empty_status_once: bool,
    sent: Vec<Vec<u8>>,
    notices: VecDeque<Vec<u8>>,
}

#[derive(Clone)]
struct SimOld(Arc<Mutex<SimOldState>>);

impl Default for SimOld {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(SimOldState {
            dev_id: *b"M184",
            sensor: 0x95,
            battery: 76,
            charge_state: 0,
            online: true,
            empty_status_once: false,
            sent: Vec::new(),
            notices: VecDeque::new(),
        })))
    }
}

impl Link for SimOld {
    fn write(&mut self, _: &[u8]) -> Result<(), LinkError> {
        Err(LinkError(1))
    }

    fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, LinkError> {
        Ok(self.0.lock().unwrap().notices.pop_front())
    }

    fn set_feature(&mut self, report: &[u8]) -> Result<(), LinkError> {
        self.0.lock().unwrap().sent.push(report.to_vec());
        Ok(())
    }

    fn get_feature(&mut self, report_id: u8, len: usize) -> Result<Vec<u8>, LinkError> {
        let mut s = self.0.lock().unwrap();
        let mut resp = vec![0u8; len];
        resp[0] = report_id;
        resp[1] = 0x01;
        resp[2] = Command::ReadStatus as u8;
        resp[3] = 0x00;
        if s.empty_status_once {
            s.empty_status_once = false;
            resp[6] = 0x00;
            return Ok(resp);
        }
        resp[6] = 0x10;
        resp[8..12].copy_from_slice(&s.dev_id);
        resp[15] = s.sensor;
        resp[18] = s.battery;
        resp[19] = s.charge_state;
        resp[21] = u8::from(s.online);
        Ok(resp)
    }
}

fn vectors() -> Vec<serde_json::Value> {
    serde_json::from_str(include_str!("../../tests/vetores-antigo.json")).unwrap()
}

fn expected(name: &str) -> Vec<Vec<u8>> {
    let all = vectors();
    let case = all
        .iter()
        .find(|v| v["nome"] == name)
        .unwrap_or_else(|| panic!("no vector named {name}"));
    case["pacotes_hex"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            p.as_str()
                .unwrap()
                .split(' ')
                .map(|b| u8::from_str_radix(b, 16).unwrap())
                .collect()
        })
        .collect()
}

fn hex(packets: &[Vec<u8>]) -> String {
    packets
        .iter()
        .map(|p| p.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn frames_for(group: Group, p: &Profile) -> Vec<Vec<u8>> {
    let mut seq = 0u8;
    encode(group, p)
        .into_iter()
        .map(|payload| {
            seq = seq.wrapping_add(1);
            let cmd = Command::from_byte(payload[0]).unwrap();
            frame(cmd, seq, payload[1], &payload[2..]).to_vec()
        })
        .collect()
}

#[track_caller]
fn check(name: &str, group: Group, p: &Profile) {
    assert_eq!(hex(&frames_for(group, p)), hex(&expected(name)), "{name}");
}

#[track_caller]
fn check_single_packet(name: &str, actual: Vec<u8>) {
    assert_eq!(hex(&[actual]), hex(&expected(name)), "{name}");
}

fn profile(change: impl FnOnce(&mut Profile)) -> Profile {
    let mut p = Profile::default();
    change(&mut p);
    p
}

#[test]
fn polling_rates() {
    for hz in [125, 250, 500, 1000] {
        check(&format!("polling {hz} Hz"), Group::Rate, &profile(|p| p.polling_rate_hz = hz));
    }
}

#[test]
fn dpi_tables_and_colors() {
    check("tabela DPI padrao", Group::Dpi, &Profile::default());
    let extremes = profile(|p| {
        for (s, v) in p.dpi_stages.iter_mut().zip([50, 800, 1600, 3200, 12_800, 26_000]) {
            s.x = v;
            s.y = v;
        }
        p.active_dpi_index = 5;
        p.dpi_stage_count = 6;
    });
    check("tabela DPI limites", Group::Dpi, &extremes);
    let colors = profile(|p| {
        p.dpi_stages[5].color = "#ff00ff".into();
    });
    check("cores DPI padrao", Group::Colors, &colors);
}

#[test]
fn buttons() {
    check("botoes padrao", Group::Buttons, &Profile::default());

    let ctrl_c = profile(|p| {
        p.buttons[3].action = Action {
            kind: ActionKind::Keyboard,
            mods: Some(1),
            key: Some(6),
            ..Action::default()
        };
    });
    let packet = frames_for(Group::Buttons, &ctrl_c).into_iter().nth(3).unwrap();
    let mut expected_pkt = expected("botao 3 = tecla Ctrl+C")[0].clone();
    expected_pkt[4] = packet[4];
    assert_eq!(hex(&[packet]), hex(&[expected_pkt]));

    let vol_up = profile(|p| {
        p.buttons[4].action = Action::new(ActionKind::Media, "volumeUp");
    });
    let packet = frames_for(Group::Buttons, &vol_up).into_iter().nth(4).unwrap();
    let mut expected_pkt = expected("botao 4 = volume+")[0].clone();
    expected_pkt[4] = packet[4];
    assert_eq!(hex(&[packet]), hex(&[expected_pkt]));

    let fire = profile(|p| {
        p.buttons[3].action = Action {
            kind: ActionKind::Fire,
            interval_ms: Some(10),
            count: Some(3),
            ..Action::default()
        };
    });
    let packet = frames_for(Group::Buttons, &fire).into_iter().nth(3).unwrap();
    let mut expected_pkt = expected("botao 3 = fire key")[0].clone();
    expected_pkt[4] = packet[4];
    assert_eq!(hex(&[packet]), hex(&[expected_pkt]));
}

#[test]
fn sensor_power_and_light() {
    let lod1 = frames_for(Group::Sensor, &profile(|p| p.lod_mm = 1))[0].clone();
    check_single_packet("LOD 1 mm", lod1);

    let lod2 = frames_for(Group::Sensor, &profile(|p| p.lod_mm = 2))[0].clone();
    check_single_packet("LOD 2 mm", lod2);

    let mut deb12 = frames_for(Group::Sensor, &profile(|p| p.debounce_ms = 12))[1].clone();
    deb12[4] = 0x01;
    check_single_packet("debounce 12 ms", deb12);

    let sleep5 = frames_for(Group::Power, &profile(|p| {
        p.sleep_seconds = 300;
        p.light_off_on_move = false;
    }))[0]
        .clone();
    check_single_packet("sleep 5 min, apagar ao mover 0", sleep5);

    let sleep10 = frames_for(Group::Power, &profile(|p| {
        p.sleep_seconds = 600;
        p.light_off_on_move = true;
    }))[0]
        .clone();
    check_single_packet("sleep 10 min, apagar ao mover 1", sleep10);

    let mut wake = frames_for(Group::Power, &profile(|p| p.move_wakeup = true))[1].clone();
    wake[4] = 0x01;
    check_single_packet("acordar ao mover ligado", wake);

    check(
        "luz fixa vermelha, brilho 4, velocidade 2",
        Group::Light,
        &profile(|p| {
            p.light = Light {
                effect: "static".into(),
                brightness: 4,
                speed: 2,
                color: "#ff0000".into(),
            };
        }),
    );
    check(
        "luz desligada",
        Group::Light,
        &profile(|p| {
            p.light = Light {
                effect: "off".into(),
                brightness: 4,
                speed: 2,
                color: "#ff0000".into(),
            };
        }),
    );
}

#[test]
fn macro_vector() {
    let p = profile(|p| {
        p.macros.push(Macro {
            id: "m1".into(),
            name: "A".into(),
            repeat: Loop { mode: LoopMode::Count, count: 3 },
            steps: vec![
                Step::Key { down: true, key: 4 },
                Step::Delay { ms: 100 },
                Step::Key { down: false, key: 4 },
            ],
        });
        p.buttons[3].action = Action {
            kind: ActionKind::Macro,
            macro_id: Some("m1".into()),
            ..Action::default()
        };
    });
    let btn_pkt = frames_for(Group::Buttons, &p)[3].clone();
    let mut btn_fixed = btn_pkt;
    btn_fixed[4] = 0x01;
    let mut macro_pkt = frames_for(Group::Macros, &p)[0].clone();
    macro_pkt[4] = 0x02;
    assert_eq!(
        hex(&[btn_fixed, macro_pkt]),
        hex(&expected("macro id 1 no botao 3, repetir 3x: apertar A, 100 ms, soltar A"))
    );
}

#[test]
fn no_checksum_and_seq_wrap() {
    let pkt = frame(Command::WriteRate, 0xFF, 0x01, &[0x01]).to_vec();
    check_single_packet("checksum (nao existe): bytes apos os dados ficam zero", pkt);
}

#[test]
fn status_and_factory_reset_vectors() {
    let status = frame(Command::ReadStatus, 0x01, 0x00, &[]).to_vec();
    check_single_packet("ler status (SetFeature)", status);

    let reset = frame(Command::FactoryReset, 0x01, 0x01, &[0xFF]).to_vec();
    check_single_packet("PERIGO restaurar fabrica - so com confirmacao explicita", reset);
}

#[test]
fn every_vector_is_used() {
    let source = include_str!("antigo_tests.rs");
    for v in vectors() {
        let name = v["nome"].as_str().unwrap();
        assert!(
            name.starts_with("polling ") || source.contains(&format!("\"{name}\"")),
            "{name} has no test"
        );
    }
}

#[test]
fn connect_retry_write_lock_and_battery() {
    let sim = SimOld::default();
    sim.0.lock().unwrap().empty_status_once = true;
    let mut mouse = Antigo::connect(Box::new(sim.clone()), Some(Box::new(sim.clone()))).unwrap();
    assert_eq!(mouse.protocol(), "antigo");
    assert_eq!(mouse.model(), "AJ179");
    assert_eq!(mouse.firmware(), "--");
    assert_eq!(mouse.write_lock(), None);
    let p = mouse.presence().unwrap();
    assert_eq!(p, Presence { online: true, battery: Some(76), charging: false });

    sim.0.lock().unwrap().charge_state = 1;
    assert!(mouse.presence().unwrap().charging);

    sim.0.lock().unwrap().charge_state = 2;
    assert_eq!(mouse.presence().unwrap().battery, Some(100));

    sim.0.lock().unwrap().dev_id = *b"M999";
    let locked = Antigo::connect(Box::new(sim.clone()), None).unwrap();
    assert!(locked.write_lock().unwrap().contains("M999"));

    sim.0.lock().unwrap().dev_id = *b"M184";
    sim.0.lock().unwrap().sensor = 0x35;
    let bad_sensor = Antigo::connect(Box::new(sim.clone()), None).unwrap();
    assert!(bad_sensor.write_lock().unwrap().contains("PAW3395"));
}

#[test]
fn notice_and_factory_reset_and_max_macro() {
    let sim = SimOld::default();
    let mut mouse = Antigo::connect(Box::new(sim.clone()), Some(Box::new(sim.clone()))).unwrap();
    sim.0.lock().unwrap().notices.push_back(vec![0x05, 0x06, 0x00, 0x01, 0x03]);
    assert_eq!(mouse.poll(Duration::ZERO).unwrap(), Some(Notice::Stage { index: 2, count: None }));
    assert_eq!(mouse.poll(Duration::ZERO).unwrap(), None);

    let p = profile(|p| {
        p.macros.push(Macro {
            id: "big".into(),
            name: "Big".into(),
            repeat: Loop::default(),
            steps: vec![Step::Key { down: true, key: 4 }; 140],
        });
        p.buttons[3].action = Action {
            kind: ActionKind::Macro,
            macro_id: Some("big".into()),
            ..Action::default()
        };
    });
    let frames = frames_for(Group::Macros, &p);
    assert_eq!(frames.len(), 15);
    assert_eq!(frames[14][5], (14 << 4) | 15);

    mouse.factory_reset().unwrap();
    assert_eq!(
        sim.0.lock().unwrap().sent.last().unwrap()[2],
        Command::FactoryReset as u8
    );
}

#[test]
fn every_offered_action_has_its_own_code() {
    let c = caps();
    let mut seen = std::collections::HashMap::new();
    for item in c.actions.iter().flat_map(|g| &g.items) {
        if matches!(item.kind, ActionKind::Keyboard | ActionKind::Fire | ActionKind::Macro) {
            continue;
        }
        let code = button_code(3, &Action::new(item.kind, item.code), &[]);
        if let Some(other) = seen.insert(code, item.label) {
            panic!("{} and {other} share {code:02X?}", item.label);
        }
    }
}

#[test]
fn garbage_never_panics() {
    assert!(parse_status(&[]).is_err());
    assert!(parse_status(&[0xFF; 33]).is_err());
    assert_eq!(parse_notice(&[]), None);
    assert_eq!(parse_notice(&[0x05, 0x06, 0, 1, 0]), None);
    let mut p = Profile::default();
    p.sanitize(&caps());
    for &g in &[
        Group::Buttons,
        Group::Dpi,
        Group::Colors,
        Group::Rate,
        Group::Sensor,
        Group::Light,
        Group::Power,
        Group::Macros,
    ] {
        let _ = encode(g, &p);
    }
}
