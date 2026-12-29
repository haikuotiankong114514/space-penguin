//! Synthetic flash images test preservation and validation without a hardware session.
use super::*;

fn encode(profile: &Profile) -> RawFlashBlob {
    FlydigiCodec.encode_profile(profile).expect("encode")
}

fn decode(raw: &RawFlashBlob) -> Profile {
    FlydigiCodec.decode_profile(raw).expect("decode")
}

fn edit(base: &RawFlashBlob, change: impl FnOnce(&mut Profile)) -> RawFlashBlob {
    let mut profile = decode(base);
    change(&mut profile);
    FlydigiCodec
        .encode_profile_onto(&profile, Some(base))
        .expect("edit")
}

fn macro_profile() -> Profile {
    let mut profile = Profile::default();
    profile.macros.definitions.push(MacroDefinition {
        id: 1,
        name: "Macro 1".into(),
        trigger_mode: MacroTriggerMode::HoldLoop,
        steps: vec![
            MacroStep::Press {
                button: PhysicalButton::A,
            },
            MacroStep::WaitMs { ms: 40 },
            MacroStep::Release {
                button: PhysicalButton::A,
            },
        ],
    });
    profile.buttons.mappings.push(ButtonMapping {
        physical: PhysicalButton::M1,
        action: ButtonAction::Macro { id: 1 },
        turbo: None,
    });
    profile
}

#[test]
fn all_gyro_sensitivity_codes_are_stable() {
    for raw in 1..=127 {
        assert_eq!(sens_to_hw(hw_to_sens(raw)), raw);
    }
    for requested in 1..=200 {
        assert!(hw_to_sens(sens_to_hw(requested)).abs_diff(requested) <= 1);
    }
}

#[test]
fn gyro_axis_change_keeps_secondary_button_and_raw_curve() {
    let mut raw = encode(&Profile::default());
    raw.bytes[137..145].copy_from_slice(&[2, 12, 1, 60, 32, 19, 77, 5]);
    raw.bytes[830..836].copy_from_slice(&[0, 63, 63, 127, 127, 127]);
    let result = edit(&raw, |p| p.gyro.sensitivity_x = 131);
    raw.bytes[141] = sens_to_hw(131);
    assert_eq!(result, raw);
}

#[test]
fn changing_brightness_keeps_custom_animation_and_all_pixel_colours() {
    let mut raw = encode(&Profile::default());
    let led = raw.led_bytes.as_mut().unwrap();
    led[4] = 0;
    led[5] = 120;
    led[8] = 3;
    for (i, value) in led[20..].iter_mut().enumerate() {
        *value = i as u8;
    }
    let result = edit(&raw, |p| p.lighting.brightness = 23);
    raw.led_bytes.as_mut().unwrap()[6] = 23;
    assert_eq!(result, raw);
}

#[test]
fn changing_gate_and_trigger_deadzone_keeps_other_calibration_bytes() {
    let mut raw = encode(&Profile::default());
    raw.bytes[2] = 83;
    raw.bytes[109..116].copy_from_slice(&[3, 0, 63, 63, 127, 127, 127]);
    raw.bytes[123..130].copy_from_slice(&[0, 0, 0, 0, 255, 255, 255]);
    raw.bytes[790..800].copy_from_slice(&[4, 255, 7, 18, 53, 90, 97, 105, 115, 121]);
    let result = edit(&raw, |p| {
        p.sticks.left.circularity = CircularityMode::Square;
        p.triggers.left.inner_deadzone = 9;
    });
    raw.bytes[800] = 2;
    raw.bytes[124] = pct_to_u8_255(9);
    assert_eq!(result, raw);
}

#[test]
fn preserves_short_slot_and_does_not_fabricate_an_led_block_or_motion_tail() {
    let mut raw = encode(&Profile::default());
    raw.bytes.truncate(830);
    raw.led_bytes = None;
    assert_eq!(edit(&raw, |_| {}), raw);
    let mut p = decode(&raw);
    p.gyro.curve[1].y = 74;
    assert!(FlydigiCodec.encode_profile_onto(&p, Some(&raw)).is_err());
}

#[test]
fn refuses_to_encode_over_corrupt_or_unsupported_slots() {
    let valid = encode(&Profile::default());
    for mut bad in [valid.clone(), valid.clone(), valid.clone(), valid.clone()]
        .into_iter()
        .enumerate()
    {
        match bad.0 {
            0 => bad.1.bytes[1] = 4,
            1 => bad.1.bytes[0] = 3,
            2 => bad.1.bytes.truncate(839),
            _ => bad.1.led_bytes.as_mut().unwrap().truncate(499),
        }
        assert!(FlydigiCodec
            .encode_profile_onto(&Profile::default(), Some(&bad.1))
            .is_err());
    }
}

#[test]
fn name_is_never_split_mid_surrogate_and_shortening_clears_stale_text() {
    let mut p = Profile::default();
    p.name = "1234567890".into();
    let shortened = edit(&encode(&p), |p| p.name = "12345678".into());
    assert_eq!(decode(&shortened).name, "12345678");
    p.name = "123456789🎮".into();
    assert_eq!(decode(&encode(&p)).name, "123456789");
    p.name = "12345678🎮".into();
    assert_eq!(decode(&encode(&p)).name, p.name);
    p.name = "a\0b".into();
    assert!(p.validate().is_err());
}

#[test]
fn rebinding_a_macro_updates_both_keymap_and_record_without_replacing_interval() {
    let mut raw = encode(&macro_profile());
    raw.bytes[820] = 49;
    raw.bytes[768] = 77;
    let result = edit(&raw, |p| {
        p.buttons.mappings[0].physical = PhysicalButton::M4;
        p.macros.definitions[0].name = "Local name".into();
    });
    let m1 = 13 + 18 * 3;
    let m4 = 13 + 21 * 3;
    raw.bytes[m1] = 255;
    raw.bytes[m4] = 32;
    raw.bytes[236] = 21;
    assert_eq!(result, raw);
    assert_eq!(
        decode(&result).buttons.mappings[0].physical,
        PhysicalButton::M4
    );
    let unbound = edit(&result, |p| p.buttons.mappings.clear());
    assert_eq!(unbound.bytes[236], 255);
    let changed = edit(&result, |p| {
        p.macros.definitions[0].steps[1] = MacroStep::WaitMs { ms: 300 }
    });
    assert_eq!(changed.bytes[820], 49);
}

#[test]
fn unsupported_macro_events_are_never_fabricated_or_destroyed() {
    let mut raw = encode(&macro_profile());
    raw.bytes[243] = 5; // vendor Hold event has no corresponding editor action
    let mut profile = decode(&raw);
    assert!(profile.macros.definitions.is_empty());
    assert!(profile.buttons.mappings.is_empty());
    let result = edit(&raw, |p| p.rumble.grip_left = 30);
    raw.bytes[149] = 30;
    assert_eq!(result, raw);
    profile.macros = macro_profile().macros;
    assert!(FlydigiCodec
        .encode_profile_onto(&profile, Some(&raw))
        .is_err());
}

#[test]
fn waits_are_split_without_losing_time_and_overflow_and_trailing_waits_are_rejected() {
    let mut p = macro_profile();
    p.macros.definitions[0]
        .steps
        .insert(1, MacroStep::WaitMs { ms: 60_000 });
    assert_eq!(decode(&encode(&p)).macros, p.macros);
    p.macros.definitions[0]
        .steps
        .push(MacroStep::WaitMs { ms: 10 });
    assert!(p.validate().is_err());
    p.macros.definitions[0].steps = vec![MacroStep::WaitMs { ms: 60_000 }; 11];
    p.macros.definitions[0].steps.push(MacroStep::Press {
        button: PhysicalButton::B,
    });
    assert!(p.validate().is_err());
}

#[test]
fn macro_validation_prevents_lossy_bindings_and_out_of_space_writes() {
    let mut p = macro_profile();
    let mut second = p.buttons.mappings[0].clone();
    second.physical = PhysicalButton::M3;
    p.buttons.mappings.push(second);
    assert!(p.validate().is_err());
    p.buttons.mappings.pop();
    p.buttons.mappings[0].turbo = Some(TurboConfig {
        enabled: true,
        rate_hz: 5,
        mode: TurboMode::Hold,
    });
    assert!(p.validate().is_err());
    p.buttons.mappings[0].turbo = None;
    let actions = &mut p.macros.definitions[0].steps;
    *actions = vec![
        MacroStep::Press {
            button: PhysicalButton::B
        };
        MAX_MACRO_ACTIONS
    ];
    assert!(p.validate().is_ok());
    p.macros.definitions[0].steps.push(MacroStep::Release {
        button: PhysicalButton::B,
    });
    assert!(p.validate().is_err());
}

#[test]
fn invalid_profiles_do_not_silently_fall_back_to_defaults() {
    assert!(crate::profile::from_json(r#"{"schema_version":1,"name":"ok","stick":{}}"#).is_err());
    assert!(crate::profile::from_json(
        r#"{"schema_version":1,"name":"ok","buttons":{"mapping":[]}}"#
    )
    .is_err());
    let mut p = Profile::default();
    p.sticks.left.curve.push(CurvePoint { x: 100, y: 100 });
    assert!(p.validate().is_err());
    p.sticks.left.curve.pop();
    p.sticks.left.curve[2].y = 15;
    assert!(p.validate().is_err());
}

#[test]
fn unedited_opaque_bytes_roundtrip_across_all_supported_archive_sizes() {
    // Deterministic input including unrecognized key IDs, effect modes,
    // calibration fields and unused bytes. Only the layout header is fixed.
    let mut state = 7u32;
    for size in [790, 830, 840, 1290, 1330, 1340] {
        for _ in 0..128 {
            let mut input: Vec<u8> = (0..size)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    (state >> 24) as u8
                })
                .collect();
            input[0] = u8::from(!matches!(size, 790 | 1290));
            input[1] = 3;
            let raw = RawFlashBlob::from_archive_bytes(&input).unwrap();
            assert_eq!(edit(&raw, |_| {}).to_archive_bytes(), input);
        }
    }
}
