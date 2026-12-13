use std::path::PathBuf;
use std::time::Duration;

use miravryn_adb::DeviceSelector;
use miravryn_core::{
    LogVerbosity, MiravrynError, SessionAction, SessionConfig, parse_time_limit,
    parse_video_bitrate, session::build_app_process_command,
};

#[test]
fn config_mutual_exclusion_and_env_precedence() {
    let conflict = SessionConfig {
        serial: Some("ABC".into()),
        select_usb: true,
        ..Default::default()
    }
    .validate();
    assert!(matches!(conflict, Err(MiravrynError::Config(_))));

    let env_fallback = SessionConfig {
        env_android_serial: Some("ENV123".into()),
        action: SessionAction::ListDisplays,
        ..Default::default()
    }
    .validate()
    .unwrap();
    assert_eq!(
        env_fallback.selector,
        DeviceSelector::Serial("ENV123".into())
    );

    let usb = SessionConfig {
        select_usb: true,
        env_android_serial: Some("ENV123".into()),
        ..Default::default()
    }
    .validate()
    .unwrap();
    assert_eq!(usb.selector, DeviceSelector::UsbOnly);
}

#[test]
fn config_rejects_bad_ports_empty_serial_and_invalid_video_params() {
    let bad_port = SessionConfig {
        port_range: 0..=27199,
        ..Default::default()
    }
    .validate();
    assert!(matches!(bad_port, Err(MiravrynError::Config(_))));

    let empty_ser = SessionConfig {
        serial: Some("   ".into()),
        ..Default::default()
    }
    .validate();
    assert!(matches!(empty_ser, Err(MiravrynError::Config(_))));

    let bad_fps = SessionConfig {
        max_fps: Some(0.0),
        ..Default::default()
    }
    .validate();
    assert!(matches!(bad_fps, Err(MiravrynError::Config(_))));

    let bad_align = SessionConfig {
        min_size_alignment: Some(3),
        ..Default::default()
    }
    .validate();
    assert!(matches!(bad_align, Err(MiravrynError::Config(_))));

    let bad_enc = SessionConfig {
        video_encoder: Some("bad;rm".into()),
        ..Default::default()
    }
    .validate();
    assert!(matches!(bad_enc, Err(MiravrynError::Protocol(_))));

    let max_zero = SessionConfig {
        max_size: Some(0),
        ..Default::default()
    }
    .validate()
    .unwrap();
    assert_eq!(max_zero.max_size, None);
}

#[test]
fn app_process_command_enforces_allowlist() {
    let ok = build_app_process_command(&[
        "5.0.1".into(),
        "log_level=info".into(),
        "list_encoders=true".into(),
    ])
    .unwrap();
    assert!(ok.contains("com.miravryn.server.Server 5.0.1 log_level=info list_encoders=true"));

    let bad = build_app_process_command(&["5.0.1".into(), "scid=1;rm -rf /".into()]);
    assert!(matches!(bad, Err(MiravrynError::Protocol(_))));
}

#[test]
fn parsers_bitrate_timelimit_and_verbosity() {
    assert_eq!(LogVerbosity::parse("DEBUG").unwrap(), LogVerbosity::Debug);
    assert!(LogVerbosity::parse("noisy").is_err());

    assert_eq!(parse_video_bitrate("8M").unwrap(), 8_000_000);
    assert_eq!(parse_video_bitrate("4000k").unwrap(), 4_000_000);
    assert_eq!(parse_video_bitrate("1500000").unwrap(), 1_500_000);
    assert!(parse_video_bitrate("0").is_err());
    assert!(parse_video_bitrate("99G").is_err());

    assert_eq!(
        parse_time_limit("12.5s").unwrap(),
        Duration::from_secs_f64(12.5)
    );
    assert!(parse_time_limit("0").is_err());

    let _ = miravryn_core::resolve_server_jar(Some(&PathBuf::from(
        "Z:\\nonexistent\\miravryn-server.jar",
    )));
}
