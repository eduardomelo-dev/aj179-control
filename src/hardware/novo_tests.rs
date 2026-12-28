//! The expected packets in tests/vetores-novo.json were derived from the official driver by readers
//! who had not seen this code nor docs/protocolo-novo.md.

use super::*;
use crate::hardware::link::Link;
use crate::hardware::sim::Sim;

const PAW3395: u8 = 0x95;

fn vectors() -> Vec<serde_json::Value> {
    serde_json::from_str(include_str!("../../tests/vetores-novo.json")).unwrap()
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

fn sent(group: Group, p: &Profile) -> Vec<Vec<u8>> {
    encode(PAW3395, group, p)
        .iter()
        .flat_map(|data| write_frames(group, data))
        .map(|w| w.to_vec())
        .collect()
}

fn hex(packets: &[Vec<u8>]) -> String {
    packets
        .iter()
        .map(|p| p.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

#[track_caller]
fn check(name: &str, group: Group, p: &Profile) {
    assert_eq!(hex(&sent(group, p)), hex(&expected(name)), "{name}");
}

fn profile(change: impl FnOnce(&mut Profile)) -> Profile {
    let mut p = Profile::default();
    change(&mut p);
    p
}

fn key(down: bool, key: u8) -> Step {
    Step::Key { down, key }
}

fn wait(ms: u32) -> Step {
    Step::Delay { ms }
}

/// Profile whose button `index` runs a macro with these steps.
fn with_macro(index: usize, repeat: Loop, steps: Vec<Step>) -> Profile {
    profile(|p| {
        p.macros.push(Macro { id: "m1".into(), name: "M".into(), repeat, steps });
        p.buttons[index].action = Action {
            kind: ActionKind::Macro,
            macro_id: Some("m1".into()),
            ..Action::default()
        };
    })
}

fn connect(sim: &Sim) -> Novo {
    Novo::connect(Box::new(sim.clone())).unwrap()
}

#[test]
fn polling_rates() {
    for hz in [1000, 500, 250, 125, 2000, 4000, 8000] {
        let p = profile(|p| p.polling_rate_hz = hz);
        check(&format!("polling-{hz}"), Group::Rate, &p);
    }
}

#[test]
fn dpi_stages() {
    check("dpi-padrao", Group::Dpi, &Profile::default());
    let p = profile(|p| {
        for (stage, dpi) in p.dpi_stages.iter_mut().zip([50, 26_000, 800, 800, 800, 800]) {
            stage.x = dpi;
        }
        p.dpi_stage_count = 4;
        p.active_dpi_index = 3;
    });
    check("dpi-extremos", Group::Dpi, &p);
    check("cores-padrao", Group::Colors, &Profile::default());
}

#[test]
fn reading() {
    for (name, command) in [
        ("ler-info", Command::ReadInfo),
        ("ler-polling", Command::ReadRate),
        ("ler-dpi", Command::ReadDpi),
        ("ler-cores", Command::ReadColors),
        ("ler-luz", Command::ReadLight),
        ("ler-sensor", Command::ReadSensor),
        ("ler-energia", Command::ReadPower),
    ] {
        assert_eq!(expected(name), vec![read_frame(command).to_vec()], "{name}");
    }
}

#[test]
fn light_modes() {
    check("luz-respiracao", Group::Light, &Profile::default());
    check("luz-desligada", Group::Light, &profile(|p| p.light.effect = "off".into()));
    let p = profile(|p| {
        p.light.effect = "static".into();
        p.light.brightness = 2;
    });
    check("luz-constante", Group::Light, &p);
}

#[test]
fn sensor_and_power() {
    check("sensor-1mm", Group::Sensor, &Profile::default());
    let p = profile(|p| {
        p.lod_mm = 2;
        p.angle_snapping = true;
    });
    check("sensor-2mm-reta", Group::Sensor, &p);
    check("sensor-1mm-ondulacao", Group::Sensor, &profile(|p| p.ripple_control = true));

    check("energia-padrao", Group::Power, &Profile::default());
    let p = profile(|p| {
        p.sleep_seconds = 1800;
        p.move_wakeup = true;
        p.light_off_on_move = true;
        p.debounce_ms = 20;
    });
    check("energia-tudo", Group::Power, &p);
}

#[test]
fn buttons() {
    let action = |kind, code: &str| Action::new(kind, code);
    let p = profile(|p| {
        p.buttons[2].action = Action {
            kind: ActionKind::Keyboard,
            mods: Some(3),
            key: Some(4),
            ..Action::default()
        };
        p.buttons[3].action = action(ActionKind::Media, "volumeUp");
        p.buttons[4].action = action(ActionKind::System, "showDesktop");
        p.buttons[5].action = action(ActionKind::Off, "");
    });
    check("botoes-variados", Group::Buttons, &p);

    let p = profile(|p| {
        p.buttons[3].action = Action {
            kind: ActionKind::Fire,
            count: Some(3),
            interval_ms: Some(50),
            ..Action::default()
        }
    });
    check("botoes-tiro", Group::Buttons, &p);

    let mut p = Profile::default();
    for (index, mode) in [(3, LoopMode::Count), (4, LoopMode::UntilRelease), (5, LoopMode::UntilAnyKey)] {
        let id = format!("m{index}");
        p.macros.push(Macro {
            id: id.clone(),
            name: id.clone(),
            repeat: Loop { mode, count: 5 },
            steps: vec![key(true, 4), key(false, 4)],
        });
        p.buttons[index].action = Action {
            kind: ActionKind::Macro,
            macro_id: Some(id),
            ..Action::default()
        };
    }
    check("botoes-macro", Group::Buttons, &p);
}

/// The driver's own configuration says "DPI Loop" but sends "DPI +". This app sends the real loop.
#[test]
fn factory_buttons_differ_from_the_driver_only_in_the_dpi_button() {
    let ours = &sent(Group::Buttons, &Profile::default())[0];
    let theirs = &expected("botoes-padrao")[0];
    assert_eq!(ours[..20], theirs[..20]);
    assert_eq!((&ours[20..23], &theirs[20..23]), (&[0x40, 0x01, 0x00][..], &[0x40, 0x02, 0x00][..]));
}

#[test]
fn macros() {
    let steps = vec![key(true, 4), wait(50), key(false, 4)];
    check("macro-curta", Group::Macros, &with_macro(3, Loop::default(), steps));

    let right = |down| Step::Mouse { down, button: MouseButton::Right };
    let steps = vec![
        key(true, 0xE0),
        wait(10),
        right(true),
        wait(300),
        right(false),
        key(false, 0xE0),
    ];
    check("macro-mouse", Group::Macros, &with_macro(4, Loop::default(), steps));

    let steps = [(true, 4), (false, 4), (true, 5), (false, 5), (true, 6), (false, 6)]
        .iter()
        .flat_map(|&(down, k)| [key(down, k), wait(50)])
        .chain([key(true, 7)])
        .collect();
    check("macro-7", Group::Macros, &with_macro(3, Loop::default(), steps));
}

#[test]
fn factory_reset_packet() {
    let sim = Sim::default();
    connect(&sim).factory_reset().unwrap();
    assert_eq!(sim.state().received.last(), expected("restaurar-tudo").first());
}

#[test]
fn every_vector_is_used_or_knowingly_left_out() {
    let source = include_str!("novo_tests.rs");
    for v in vectors() {
        let name = v["nome"].as_str().unwrap();
        // This app restores everything or nothing.
        let unused = ["restaurar-polling", "restaurar-luz"].contains(&name);
        assert!(
            unused || name.starts_with("polling-") || source.contains(&format!("\"{name}\"")),
            "{name} has no test"
        );
    }
}

#[test]
fn longest_macro_fits_the_four_bit_block_count() {
    let steps = vec![key(true, 4); 150];
    let p = with_macro(3, Loop::default(), steps);
    let frames = sent(Group::Macros, &p);
    assert_eq!(frames.len(), 15);
    for (i, w) in frames.iter().enumerate() {
        assert_eq!(w[3], (i as u8) << 4 | 15);
    }
    let bytes: usize = frames.iter().map(|w| w[4] as usize).sum();
    assert_eq!(bytes, 1 + 4 * 101);
}

#[test]
fn macro_waits_add_up_and_stay_in_sixteen_bits() {
    let events = |steps| {
        macro_events(&Macro { steps, ..Macro::default() })
    };
    assert_eq!(events(vec![wait(9), key(true, 4)]), [0x30, 1, 0, 4]);
    assert_eq!(events(vec![key(true, 4), wait(200), wait(100)]), [0x30, 0x2C, 1, 4]);
    assert_eq!(events(vec![key(true, 4), wait(60_000), wait(60_000)]), [0x30, 0xFF, 0xFF, 4]);
    assert_eq!(events(vec![key(false, 0xE7)]), [0xA0, 1, 0, 0x80]);
}

#[test]
fn button_without_a_usable_macro_keeps_its_factory_action() {
    let p = with_macro(3, Loop::default(), vec![]);
    assert_eq!(sent(Group::Macros, &p), Vec::<Vec<u8>>::new());
    assert_eq!(sent(Group::Buttons, &p), sent(Group::Buttons, &Profile::default()));
}

#[test]
fn every_offered_action_has_its_own_code() {
    let caps = caps(PAW3395, 0);
    let mut seen = std::collections::HashMap::new();
    for item in caps.actions.iter().flat_map(|g| &g.items) {
        if matches!(item.kind, ActionKind::Keyboard | ActionKind::Fire | ActionKind::Macro) {
            continue;
        }
        let code = button_code(3, &Action::new(item.kind, item.code), &Profile::default());
        if let Some(other) = seen.insert(code, item.label) {
            panic!("{} and {other} share {code:02X?}", item.label);
        }
    }
    assert_eq!(seen.len(), 33);
}

#[test]
fn dpi_survives_the_round_trip_on_every_sensor() {
    for sensor in [PAW3395, 0x00, 0x04, 0x10, 0x11, 0x12, 0x25, 0x35] {
        let caps = dpi_caps(sensor);
        for dpi in (0..=30_000).step_by(10) {
            let fit = caps.fit(dpi);
            assert!((caps.min..=caps.max).contains(&fit));
            assert_eq!(caps.fit(fit), fit);
            assert_eq!(dpi_from_wire(sensor, dpi_to_wire(sensor, dpi)), fit, "sensor {sensor:02X}, {dpi}");
        }
    }
}

#[test]
fn a_profile_written_and_read_back_is_the_same() {
    let sim = Sim::default();
    let mut mouse = connect(&sim);
    let wanted = profile(|p| {
        p.polling_rate_hz = 500;
        p.dpi_stage_count = 3;
        p.active_dpi_index = 2;
        p.dpi_stages[2] = DpiStage { x: 26_000, y: 26_000, color: "#0a0b0c".into() };
        p.light = Light { effect: "static".into(), brightness: 1, speed: 4, ..Light::default() };
        p.lod_mm = 2;
        p.ripple_control = true;
        p.sleep_seconds = 60;
        p.move_wakeup = true;
        p.debounce_ms = 3;
    });
    let mut back = Profile::default();
    for &group in mouse.groups() {
        let payloads = mouse.encode(group, &wanted);
        mouse.write(group, &payloads).unwrap();
        if let Some(live) = mouse.read(group).unwrap() {
            assert!(mouse.same(group, &wanted, &live), "{group:?}");
            mouse.decode(group, &live, &mut back);
        }
    }
    assert_eq!(back, wanted);
    assert!(sim.state().rejected.is_empty());
}

#[test]
fn notices_are_never_taken_for_answers() {
    let sim = Sim::default();
    let mut mouse = connect(&sim);
    // "Mouse off" has a zero where the official driver looks for "accepted".
    sim.state().faults.before_reply = vec![vec![0xC0, 0, 0, 0], vec![0xC2, 0x34]];
    let live = mouse.read(Group::Rate).unwrap().unwrap();
    assert_eq!(live, [0x01]);

    let off = Notice::Presence(Presence { online: false, battery: None, charging: false });
    assert_eq!(mouse.poll(Duration::ZERO).unwrap(), Some(off));
    assert_eq!(mouse.poll(Duration::ZERO).unwrap(), Some(Notice::Stage { index: 3, count: Some(4) }));
    assert_eq!(mouse.poll(Duration::ZERO).unwrap(), None);
}

#[test]
fn a_late_answer_is_not_taken_for_the_next_one() {
    let sim = Sim::default();
    let mut mouse = connect(&sim);
    // Answer to an earlier "read power" arriving in the middle of "read rate".
    sim.state().faults.before_reply = vec![vec![0x17, 0, 0, 4, 30, 0, 0, 8]];
    assert_eq!(mouse.read(Group::Rate).unwrap().unwrap(), [0x01]);
}

#[test]
fn works_when_answers_do_not_repeat_the_command() {
    let sim = Sim::default();
    sim.state().faults.no_echo = true;
    let mut mouse = connect(&sim);
    assert_eq!(mouse.read(Group::Power).unwrap().unwrap(), [30, 0, 0, 8]);
    mouse.write(Group::Rate, &[vec![0x02]]).unwrap();
    assert_eq!(sim.state().regs.rate, 0x02);
}

#[test]
fn a_lost_answer_is_asked_again_and_a_macro_restarts_from_the_first_block() {
    let sim = Sim::default();
    let mut mouse = connect(&sim);
    let p = with_macro(3, Loop::default(), vec![key(true, 4); 10]);
    let payloads = mouse.encode(Group::Macros, &p);
    sim.state().faults.silent = 1;
    mouse.write(Group::Macros, &payloads).unwrap();
    let state = sim.state();
    assert_eq!(state.regs.macros[&3].len(), 40);
    assert!(state.rejected.is_empty());
}

#[test]
fn a_mute_or_missing_mouse_is_an_error() {
    let sim = Sim::default();
    let mut mouse = connect(&sim);
    sim.state().faults.silent = usize::MAX;
    assert_eq!(mouse.read(Group::Rate), Err(Error::NoReply));
    assert_eq!(mouse.write(Group::Rate, &[vec![1]]), Err(Error::NoReply));
    sim.state().faults.unplugged = true;
    assert!(matches!(mouse.poll(Duration::ZERO), Err(Error::Gone(1167))));
}

#[test]
fn identity() {
    let sim = Sim::default();
    let mouse = connect(&sim);
    assert_eq!((mouse.model().as_str(), mouse.firmware().as_str()), ("AJ179", "v1.02"));
    assert_eq!(mouse.write_lock(), None);

    sim.state().regs.dev_id = *b"P179";
    sim.state().regs.sensor_type = PAW3395;
    let mouse = connect(&sim);
    assert_eq!(mouse.model(), "AJ179");
    assert_eq!(mouse.write_lock(), None);

    sim.state().regs.dev_id = *b"179P";
    let mouse = connect(&sim);
    assert_eq!(mouse.model(), "AJ179P MC");
    assert_eq!(mouse.write_lock(), None);

    sim.state().regs.dev_id = *b"N624";
    sim.state().regs.sensor_type = 0x11;
    let mouse = connect(&sim);
    assert_eq!(mouse.model(), "AJ179 V2");
    assert_eq!(mouse.write_lock(), None);
    assert_eq!(mouse.caps().dpi.max, 12_000);

    sim.state().regs.dev_id = *b"N625";
    sim.state().regs.sensor_type = 0x11;
    let mouse = connect(&sim);
    assert_eq!(mouse.model(), "AJ179 V2 MAX");
    assert_eq!(mouse.write_lock(), None);
    assert_eq!(mouse.caps().dpi.max, 12_000);

    sim.state().regs.sensor_type = PAW3395;
    sim.state().regs.dev_id = *b"M139";
    assert!(connect(&sim).write_lock().unwrap().contains("AJ139 V2 Pro"));

    sim.state().regs.dev_id = *b"M620";
    let mouse = connect(&sim);
    assert!(mouse.write_lock().unwrap().contains("AJ159"));

    sim.state().regs.dev_id = *b"N620";
    assert!(connect(&sim).write_lock().unwrap().contains("AJ159P MC"));

    sim.state().regs.dev_id = *b"T500";
    assert!(connect(&sim).write_lock().unwrap().contains("T500"));

    sim.state().regs.dev_id = *b"Z999";
    assert!(connect(&sim).write_lock().unwrap().contains("Z999"));
}

#[test]
fn real_hardware_n625_read_info_capture() {
    let raw: [u8; 32] = [
        0x10, 0x00, 0x01, 0x0B,
        0x4E, 0x36, 0x32, 0x35, // "N625"
        0x84, 0x01,             // FW v1.84 (0x0184 LE)
        0x11,                   // PAW3311
        0x01,                   // 1000 Hz cap
        0x00,                   // not charging
        0x46,                   // 70% battery
        0x01,                   // online
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0xC9,                   // checksum
    ];
    let checksum = raw[4..31]
        .iter()
        .fold(0u8, |sum, b| sum.wrapping_add(*b));
    assert_eq!(checksum, 0xC9);

    let info = parse_info(&raw).expect("valid ReadInfo frame");
    assert_eq!(info.dev_id, "N625");
    assert_eq!(info.version, 0x0184);
    assert_eq!(info.sensor, 0x11);
    assert_eq!(info.rate_limit, 0x01);
    assert!(!info.charging);
    assert_eq!(info.battery, 70);
    assert!(info.online);
    assert_eq!(model_name(&info.dev_id), Some("AJ179 V2 MAX"));

    let c = caps(info.sensor, info.rate_limit);
    assert_eq!(c.dpi.max, 12_000);
    assert_eq!(c.polling_rates, [125, 250, 500, 1000]);
}

#[test]
fn a_sleeping_mouse_keeps_the_identity_it_had() {
    let sim = Sim::default();
    let mut mouse = connect(&sim);
    sim.state().regs.online = false;
    assert!(!mouse.presence().unwrap().online);
    assert_eq!(mouse.firmware(), "v1.02");
    assert_eq!(mouse.write_lock(), None);
}

#[test]
fn fast_polling_only_when_the_mouse_says_so() {
    assert_eq!(caps(PAW3395, 0x08).polling_rates, [125, 250, 500, 1000]);
    assert_eq!(caps(PAW3395, 0x20).polling_rates, [125, 250, 500, 1000]);
    assert_eq!(caps(PAW3395, 0x40).polling_rates, [125, 250, 500, 1000, 2000, 4000, 8000]);
}

#[test]
fn garbage_from_the_mouse_never_panics() {
    let sim = Sim::default();
    let mouse = connect(&sim);
    for fill in [0x00, 0x01, 0x7F, 0xFF] {
        for &group in mouse.groups() {
            let Some((_, len)) = read_command(group) else { continue };
            let live = vec![fill; len];
            let mut p = Profile::default();
            mouse.decode(group, &live, &mut p);
            mouse.same(group, &p, &live);
            p.sanitize(&mouse.caps());
            assert!(!mouse.encode(group, &p).is_empty());
        }
    }
    let mut link = sim.clone();
    link.write(&read_frame(Command::ReadInfo)).unwrap();
    assert_eq!(parse_info(&[]), None);
    assert_eq!(parse_info(&[0xFF; 32]), None);
}
