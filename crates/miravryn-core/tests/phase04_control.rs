use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use miravryn_adb::{AdbClient, DeviceSelector};
use miravryn_core::config::SessionConfig;
use miravryn_core::control::clipboard::ClipboardBridge;
use miravryn_core::control::file_drop::{DroppedPathKind, FileDropWorker, TransferRegistry};
use miravryn_core::control::input::{
    AMOTION_EVENT_ACTION_CANCEL, AMOTION_EVENT_ACTION_DOWN, AMOTION_EVENT_ACTION_MOVE,
    AMOTION_EVENT_ACTION_UP,
};
use miravryn_core::control::keycodes::{
    AKEY_EVENT_ACTION_DOWN, AKEY_EVENT_ACTION_UP, AKEYCODE_A, AKEYCODE_APP_SWITCH,
    AKEYCODE_CTRL_LEFT, AKEYCODE_DEL, AKEYCODE_HOME, AKEYCODE_MENU, AKEYCODE_POWER,
    AKEYCODE_SHIFT_LEFT, AKEYCODE_VOLUME_DOWN, AKEYCODE_VOLUME_UP, AMETA_SHIFT_ON,
    KeyboardTranslator,
};
use miravryn_core::control::{
    ClipboardManager, ControlChannelHandle, ControlSender, InputConfig, InputManager, KeyboardMode,
    MouseBinding, MouseMode, TouchpadScrollState, classify_dropped_path, parse_keyboard_mode,
    parse_mouse_bind, parse_mouse_mode, parse_shortcut_mods, sanitize_remote_filename,
};
use miravryn_protocol::control::{
    CLIPBOARD_TEXT_MAX_LEN, INJECT_TEXT_MAX_LEN, POINTER_ID_GENERIC_FINGER, POINTER_ID_MOUSE,
    POINTER_ID_VIRTUAL_FINGER,
};
use miravryn_protocol::{ControlMsg, CopyKey, DeviceMsg, TouchPosition};
use miravryn_render::{
    PinchPhase, RenderFit, TransferPhaseView, WindowControlAction, WindowInputEvent,
};
use winit::event::{ElementState, MouseButton, MouseScrollDelta};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey, SmolStr};

#[derive(Debug, Default)]
struct MockClipboard {
    content: Option<String>,
}

impl ClipboardBridge for MockClipboard {
    fn get_text(&mut self) -> Result<Option<String>, String> {
        Ok(self.content.clone())
    }

    fn set_text(&mut self, text: &str) -> Result<(), String> {
        self.content = Some(text.to_owned());
        Ok(())
    }
}

fn send_key(
    mgr: &mut InputManager,
    phys: KeyCode,
    logical: Key,
    text: Option<&str>,
    down: bool,
    repeat: bool,
) -> Option<WindowControlAction> {
    // Use `InputManager::process_key_event` directly (since `winit::event::KeyEvent` contains
    // private platform-specific fields that cannot be constructed directly outside winit).
    mgr.process_key_event(
        PhysicalKey::Code(phys),
        &logical,
        text,
        if down {
            ElementState::Pressed
        } else {
            ElementState::Released
        },
        repeat,
    )
}

#[test]
fn control_channel_coalesces_moves_and_handles_fragmented_device_msgs() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");

    let stop = Arc::new(AtomicBool::new(false));
    let received_dev: Arc<Mutex<Vec<DeviceMsg>>> = Arc::new(Mutex::new(Vec::new()));
    let received_dev_c = received_dev.clone();

    let server_thread = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut srv, _) = listener.accept().expect("accept");
        // Send a fragmented DeviceMsg::AckClipboard + Clipboard
        let ack = [1u8, 0, 0, 0, 0, 0, 0, 0, 42];
        srv.write_all(&ack[..4]).unwrap();
        std::thread::sleep(Duration::from_millis(10));
        srv.write_all(&ack[4..]).unwrap();

        let mut clip_hdr = vec![0u8, 0, 0, 0, 5];
        clip_hdr.extend_from_slice(b"hello");
        srv.write_all(&clip_hdr).unwrap();

        let mut buf = [0u8; 256];
        let _ = srv.set_read_timeout(Some(Duration::from_millis(250)));
        let n = srv.read(&mut buf).unwrap_or(0);
        assert!(n > 0);
    });

    let client = TcpStream::connect(addr).expect("connect");
    let handle = ControlChannelHandle::spawn(client, stop.clone(), move |msg| {
        received_dev_c.lock().unwrap().push(msg);
    })
    .expect("spawn channel");

    let pos = TouchPosition {
        x: 100,
        y: 200,
        screen_width: 1080,
        screen_height: 2400,
    };
    let sender = handle.sender();
    assert!(sender.send(ControlMsg::InjectTouchEvent {
        action: AMOTION_EVENT_ACTION_DOWN,
        pointer_id: POINTER_ID_MOUSE,
        position: pos,
        pressure: 1.0,
        action_button: 1,
        buttons: 1,
    }));

    std::thread::sleep(Duration::from_millis(80));
    let devs = received_dev.lock().unwrap().clone();
    assert_eq!(devs.len(), 2);
    assert_eq!(devs[0], DeviceMsg::AckClipboard { sequence: 42 });
    assert_eq!(
        devs[1],
        DeviceMsg::Clipboard {
            text: "hello".to_owned()
        }
    );

    handle.shutdown();
    server_thread.join().unwrap();

    // Also verify offline queue coalescing preserves DOWN/UP while folding MOVE.
    let (qsender, drain) = ControlSender::new_test_pair();
    qsender.send_priority(ControlMsg::InjectTouchEvent {
        action: AMOTION_EVENT_ACTION_DOWN,
        pointer_id: POINTER_ID_MOUSE,
        position: pos,
        pressure: 1.0,
        action_button: 1,
        buttons: 1,
    });
    for i in 1..=10 {
        qsender.send(ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_MOVE,
            pointer_id: POINTER_ID_MOUSE,
            position: TouchPosition { x: i * 10, ..pos },
            pressure: 1.0,
            action_button: 0,
            buttons: 1,
        });
    }
    qsender.send_priority(ControlMsg::InjectTouchEvent {
        action: AMOTION_EVENT_ACTION_UP,
        pointer_id: POINTER_ID_MOUSE,
        position: TouchPosition { x: 100, ..pos },
        pressure: 0.0,
        action_button: 1,
        buttons: 0,
    });
    let drained = drain();
    assert_eq!(drained.len(), 3, "DOWN + coalesced MOVE + UP");
    assert_eq!(qsender.queue_stats().0, 9);
}

#[test]
fn keyboard_translator_handles_modifiers_repeats_unicode_and_release_all() {
    let mut kt = KeyboardTranslator::new();

    // Unshifted ASCII letter -> InjectKeycode without double char.
    let msgs = kt.translate_key_event(
        PhysicalKey::Code(KeyCode::KeyA),
        &Key::Character(SmolStr::new("a")),
        Some("a"),
        ElementState::Pressed,
        false,
        ModifiersState::empty(),
    );
    assert_eq!(
        msgs,
        vec![ControlMsg::InjectKeycode {
            action: AKEY_EVENT_ACTION_DOWN,
            keycode: AKEYCODE_A,
            repeat: 0,
            metastate: 0,
        }]
    );

    // Repeat increments repeat count.
    let rep = kt.translate_key_event(
        PhysicalKey::Code(KeyCode::KeyA),
        &Key::Character(SmolStr::new("a")),
        Some("a"),
        ElementState::Pressed,
        true,
        ModifiersState::SHIFT,
    );
    assert_eq!(
        rep,
        vec![ControlMsg::InjectKeycode {
            action: AKEY_EVENT_ACTION_DOWN,
            keycode: AKEYCODE_A,
            repeat: 1,
            metastate: AMETA_SHIFT_ON | 0x40,
        }]
    );

    // Unicode / non-ASCII > 300B -> chunked InjectText + suppressed key-up.
    let long_unicode = "é".repeat(200); // 400 bytes UTF-8
    let uni = kt.translate_key_event(
        PhysicalKey::Code(KeyCode::KeyE),
        &Key::Character(SmolStr::new(&long_unicode)),
        Some(&long_unicode),
        ElementState::Pressed,
        false,
        ModifiersState::empty(),
    );
    assert_eq!(uni.len(), 2);
    for m in &uni {
        match m {
            ControlMsg::InjectText { text } => assert!(text.len() <= INJECT_TEXT_MAX_LEN),
            other => panic!("expected InjectText, got {other:?}"),
        }
    }

    // Hold Backspace then trigger release_all on focus loss.
    let _ = kt.translate_key_event(
        PhysicalKey::Code(KeyCode::Backspace),
        &Key::Named(NamedKey::Backspace),
        None,
        ElementState::Pressed,
        false,
        ModifiersState::empty(),
    );
    let released = kt.release_all();
    assert!(released.iter().any(|m| matches!(
        m,
        ControlMsg::InjectKeycode {
            action: AKEY_EVENT_ACTION_UP,
            keycode: AKEYCODE_DEL,
            ..
        }
    )));
}

#[test]
fn clipboard_manager_prevents_loops_truncates_utf8_and_never_logs_secret() {
    struct SecretScanSubscriber {
        secret: &'static str,
        saw_secret: Arc<AtomicBool>,
        saw_any_event: Arc<AtomicBool>,
    }
    impl tracing::Subscriber for SecretScanSubscriber {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            struct Visitor<'a> {
                secret: &'a str,
                saw_secret: &'a AtomicBool,
            }
            impl<'a> tracing::field::Visit for Visitor<'a> {
                fn record_debug(&mut self, _: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                    if format!("{value:?}").contains(self.secret) {
                        self.saw_secret.store(true, Ordering::SeqCst);
                    }
                }
            }
            self.saw_any_event.store(true, Ordering::SeqCst);
            event.record(&mut Visitor {
                secret: self.secret,
                saw_secret: &self.saw_secret,
            });
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    let secret = "SECRET_CLIPBOARD_TOKEN_XY99";
    let saw_secret = Arc::new(AtomicBool::new(false));
    let saw_any = Arc::new(AtomicBool::new(false));
    let sub = SecretScanSubscriber {
        secret,
        saw_secret: saw_secret.clone(),
        saw_any_event: saw_any.clone(),
    };
    let _guard = tracing::subscriber::set_default(sub);

    let (sender, drain) = ControlSender::new_test_pair();
    let cb = ClipboardManager::with_bridge(true, false, Box::new(MockClipboard::default()));

    // 1. Device -> Desktop sync updates bridge; re-pushing identical text without force is skipped (loop guard).
    cb.handle_device_msg(DeviceMsg::Clipboard {
        text: secret.to_owned(),
    });
    assert_eq!(cb.push_desktop_clipboard(&sender, false, true, false), None);
    assert!(drain().is_empty());

    // 2. Oversized UTF-8 text is truncated cleanly below CLIPBOARD_TEXT_MAX_LEN.
    let huge = "あ".repeat(CLIPBOARD_TEXT_MAX_LEN / 2);
    let cb_huge = ClipboardManager::with_bridge(
        true,
        false,
        Box::new(MockClipboard {
            content: Some(huge),
        }),
    );
    let seq = cb_huge
        .push_desktop_clipboard(&sender, false, true, true)
        .expect("seq");
    assert_eq!(seq, 1);
    let msgs = drain();
    assert_eq!(msgs.len(), 1);
    match &msgs[0] {
        ControlMsg::SetClipboard { text, .. } => assert!(text.len() <= CLIPBOARD_TEXT_MAX_LEN),
        other => panic!("expected SetClipboard, got {other:?}"),
    }

    // 3. AckClipboard resolves wait_for_ack.
    cb_huge.handle_device_msg(DeviceMsg::AckClipboard { sequence: seq });
    assert!(cb_huge.wait_for_ack(seq, Duration::from_millis(50)));

    assert!(saw_any.load(Ordering::SeqCst));
    assert!(
        !saw_secret.load(Ordering::SeqCst),
        "clipboard contents leaked into tracing output!"
    );
}

#[test]
fn input_manager_covers_touch_virtual_finger_shortcuts_and_focus_release() {
    let (sender, drain) = ControlSender::new_test_pair();
    let cb = Arc::new(ClipboardManager::with_bridge(
        true,
        false,
        Box::new(MockClipboard {
            content: Some("synthetic-clip".to_owned()),
        }),
    ));
    let mut mgr = InputManager::new(
        InputConfig {
            control_enabled: true,
            keyboard_mode: KeyboardMode::Sdk,
            mouse_mode: MouseMode::Sdk,
            shortcut_mods: parse_shortcut_mods("lalt,lsuper").unwrap(),
            mouse_bindings: parse_mouse_bind("bhsn:++++").unwrap(),
            render_fit: RenderFit::Letterbox,
        },
        (1080, 2400),
        Some(sender),
        Some(cb),
        None,
    );
    mgr.handle_event(WindowInputEvent::GeometryChanged {
        surface: (1920, 1080),
        video: (1080, 2400),
    });

    // Click inside black letterbox -> ignored (no touch); double-click -> RemoveBlackBorders.
    mgr.handle_event(WindowInputEvent::CursorMoved { x: 100.0, y: 500.0 });
    assert_eq!(
        mgr.handle_event(WindowInputEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
        }),
        None
    );
    assert!(drain().is_empty());
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Released,
        button: MouseButton::Left,
    });
    assert_eq!(
        mgr.handle_event(WindowInputEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
        }),
        Some(WindowControlAction::RemoveBlackBorders)
    );

    // Move inside active video rect, hold Ctrl, left press+drag+focus loss -> virtual finger active & canceled cleanly.
    mgr.handle_event(WindowInputEvent::ModifiersChanged {
        state: ModifiersState::CONTROL,
    });
    mgr.handle_event(WindowInputEvent::CursorMoved { x: 960.0, y: 540.0 });
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Pressed,
        button: MouseButton::Left,
    });
    mgr.handle_event(WindowInputEvent::CursorMoved {
        x: 1000.0,
        y: 600.0,
    });
    mgr.handle_event(WindowInputEvent::Focused(false));
    let msgs = drain();
    assert!(msgs.iter().any(|m| matches!(
        m,
        ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_DOWN,
            pointer_id: POINTER_ID_GENERIC_FINGER,
            ..
        }
    )));
    assert!(msgs.iter().any(|m| matches!(
        m,
        ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_DOWN,
            pointer_id: POINTER_ID_VIRTUAL_FINGER,
            ..
        }
    )));
    assert!(msgs.iter().any(|m| matches!(
        m,
        ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_CANCEL,
            pointer_id: POINTER_ID_VIRTUAL_FINGER,
            ..
        }
    )));

    // Scroll inside video rect -> InjectScrollEvent.
    mgr.handle_event(WindowInputEvent::CursorMoved { x: 960.0, y: 540.0 });
    mgr.handle_event(WindowInputEvent::MouseWheel {
        delta: MouseScrollDelta::LineDelta(0.0, 2.0),
    });
    assert!(
        drain()
            .iter()
            .any(|m| matches!(m, ControlMsg::InjectScrollEvent { .. }))
    );

    // Right / Middle mouse button bindings (default b, h).
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Pressed,
        button: MouseButton::Right,
    });
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Pressed,
        button: MouseButton::Middle,
    });
    let btn_msgs = drain();
    assert!(
        btn_msgs
            .iter()
            .any(|m| matches!(m, ControlMsg::BackOrScreenOn { action: 0 }))
    );
    assert!(btn_msgs.iter().any(|m| matches!(
        m,
        ControlMsg::InjectKeycode {
            keycode: AKEYCODE_HOME,
            ..
        }
    )));

    // Shortcuts: F11 fullscreen + Alt shortcuts.
    assert_eq!(
        send_key(
            &mut mgr,
            KeyCode::F11,
            Key::Named(NamedKey::F11),
            None,
            true,
            false
        ),
        Some(WindowControlAction::ToggleFullscreen)
    );
    mgr.handle_event(WindowInputEvent::ModifiersChanged {
        state: ModifiersState::ALT,
    });
    assert_eq!(
        send_key(
            &mut mgr,
            KeyCode::KeyG,
            Key::Character(SmolStr::new("g")),
            None,
            true,
            false
        ),
        Some(WindowControlAction::ResizeOneToOne)
    );
    assert_eq!(
        send_key(
            &mut mgr,
            KeyCode::KeyI,
            Key::Character(SmolStr::new("i")),
            None,
            true,
            false
        ),
        Some(WindowControlAction::TogglePrintFps)
    );
    assert_eq!(
        send_key(
            &mut mgr,
            KeyCode::KeyQ,
            Key::Character(SmolStr::new("q")),
            None,
            true,
            false
        ),
        Some(WindowControlAction::CloseWindow)
    );

    // Control shortcuts (Home, Switch, Menu, Power, Screen off/on, Vol Up/Down, Copy/Paste, Panels, Rotate/ResetVideo).
    for (phys, ch) in [
        (KeyCode::KeyH, "h"),
        (KeyCode::KeyB, "b"),
        (KeyCode::KeyS, "s"),
        (KeyCode::KeyM, "m"),
        (KeyCode::KeyP, "p"),
        (KeyCode::KeyO, "o"),
        (KeyCode::KeyC, "c"),
        (KeyCode::KeyV, "v"),
        (KeyCode::KeyN, "n"),
        (KeyCode::KeyR, "r"),
    ] {
        let _ = send_key(
            &mut mgr,
            phys,
            Key::Character(SmolStr::new(ch)),
            None,
            true,
            false,
        );
    }
    let _ = send_key(
        &mut mgr,
        KeyCode::ArrowUp,
        Key::Named(NamedKey::ArrowUp),
        None,
        true,
        false,
    );
    let _ = send_key(
        &mut mgr,
        KeyCode::ArrowDown,
        Key::Named(NamedKey::ArrowDown),
        None,
        true,
        false,
    );
    let sc_msgs = drain();
    assert!(sc_msgs.iter().any(|m| matches!(
        m,
        ControlMsg::InjectKeycode {
            keycode: AKEYCODE_APP_SWITCH,
            ..
        }
    )));
    assert!(sc_msgs.iter().any(|m| matches!(
        m,
        ControlMsg::InjectKeycode {
            keycode: AKEYCODE_MENU,
            ..
        }
    )));
    assert!(sc_msgs.iter().any(|m| matches!(
        m,
        ControlMsg::InjectKeycode {
            keycode: AKEYCODE_POWER,
            ..
        }
    )));
    assert!(
        sc_msgs
            .iter()
            .any(|m| matches!(m, ControlMsg::SetDisplayPower { on: false }))
    );
    assert!(sc_msgs.iter().any(|m| matches!(
        m,
        ControlMsg::GetClipboard {
            copy_key: CopyKey::Copy
        }
    )));
    assert!(
        sc_msgs
            .iter()
            .any(|m| matches!(m, ControlMsg::SetClipboard { paste: true, .. }))
    );
    assert!(
        sc_msgs
            .iter()
            .any(|m| matches!(m, ControlMsg::ExpandNotificationPanel))
    );
    assert!(
        sc_msgs
            .iter()
            .any(|m| matches!(m, ControlMsg::RotateDevice))
    );
    assert!(sc_msgs.iter().any(|m| matches!(
        m,
        ControlMsg::InjectKeycode {
            keycode: AKEYCODE_VOLUME_UP,
            ..
        }
    )));
    assert!(sc_msgs.iter().any(|m| matches!(
        m,
        ControlMsg::InjectKeycode {
            keycode: AKEYCODE_VOLUME_DOWN,
            ..
        }
    )));
}

#[test]
fn config_parsers_and_file_drop_validation_enforce_phase04_rules() {
    assert!(parse_keyboard_mode("uhid").is_ok());
    assert!(parse_keyboard_mode("aoa").is_ok());
    assert!(parse_mouse_mode("uhid").is_ok());
    assert!(parse_shortcut_mods("lctrl+lalt,rsuper").is_ok());
    assert!(parse_shortcut_mods("invalidmod").is_err());

    let mb = parse_mouse_bind("bhsn:b-++").unwrap();
    assert_eq!(mb.pri.right_click, MouseBinding::Back);
    assert_eq!(mb.sec.middle_click, MouseBinding::Disabled);
    assert!(parse_mouse_bind("abc").is_err());

    assert!(sanitize_remote_filename("hello 世界.txt").is_ok());
    assert!(sanitize_remote_filename("..").is_err());
    assert!(sanitize_remote_filename("bad/name").is_err());
    assert_eq!(
        classify_dropped_path(Path::new("demo.APK"), "/sdcard/Download/").unwrap(),
        DroppedPathKind::ApkInstall
    );
    assert_eq!(
        classify_dropped_path(Path::new("report_测试.pdf"), "/sdcard/Download/").unwrap(),
        DroppedPathKind::FilePush {
            remote_path: "/sdcard/Download/report_测试.pdf".to_owned()
        }
    );

    let cfg = SessionConfig {
        control: false,
        turn_screen_off: true,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());

    let bad_push = SessionConfig {
        push_target: "/sdcard/../tmp".to_owned(),
        ..Default::default()
    };
    assert!(bad_push.validate().is_err());
}

#[test]
#[ignore = "requires physical ADB-connected Android device and prebuilt test APK"]
fn physical_device_file_drop_worker_install_and_streaming_push() {
    let client = AdbClient::with_default_endpoint();
    let dev = client
        .select_target(&DeviceSelector::AutoSingle)
        .expect("connected ADB device");

    let apk_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("research")
        .join("phase-04")
        .join("tmp_test_apk")
        .join("build")
        .join("miravryn-test.apk");
    assert!(
        apk_path.is_file(),
        "missing test APK: {}",
        apk_path.display()
    );

    let tmp_dir = std::env::temp_dir().join("miravryn_p04_drop_test");
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let ascii_file = tmp_dir.join("miravryn_drop_ascii.txt");
    let uni_file = tmp_dir.join("miravryn_drop_测试_αβ.txt");
    std::fs::write(
        &ascii_file,
        b"Miravryn Phase 04 ASCII drop payload\n".repeat(64),
    )
    .unwrap();
    std::fs::write(
        &uni_file,
        "Miravryn Phase 04 Unicode drop 测试 αβγ\n"
            .repeat(40)
            .as_bytes(),
    )
    .unwrap();

    let (ctrl_sender, drain) = ControlSender::new_test_pair();
    let worker = FileDropWorker::spawn(
        client.clone(),
        dev.serial.clone(),
        "/sdcard/Download/".to_owned(),
        Some(ctrl_sender),
    )
    .expect("spawn FileDropWorker");
    let stats = worker.stats();

    let mut mgr = InputManager::new(
        InputConfig {
            control_enabled: true,
            keyboard_mode: KeyboardMode::Sdk,
            mouse_mode: MouseMode::Sdk,
            shortcut_mods: parse_shortcut_mods("lalt,lsuper").unwrap(),
            mouse_bindings: parse_mouse_bind("bhsn:++++").unwrap(),
            render_fit: RenderFit::Letterbox,
        },
        (1080, 2400),
        None,
        None,
        None,
    );
    mgr.set_file_drop_enqueue(worker.enqueue_fn());

    mgr.handle_event(WindowInputEvent::DroppedFile(apk_path));
    mgr.handle_event(WindowInputEvent::DroppedFile(ascii_file));
    mgr.handle_event(WindowInputEvent::DroppedFile(uni_file));
    drop(mgr);
    worker.shutdown();

    assert_eq!(stats.total_processed(), 3);
    assert_eq!(stats.apks_installed.load(Ordering::Relaxed), 1);
    assert_eq!(stats.files_pushed.load(Ordering::Relaxed), 2);
    assert_eq!(stats.failures.load(Ordering::Relaxed), 0);

    let msgs = drain();
    assert_eq!(msgs.len(), 2, "expected 2 ScanFile control messages");
    assert!(matches!(
        &msgs[0],
        ControlMsg::ScanFile { path } if path == "/sdcard/Download/miravryn_drop_ascii.txt"
    ));
    assert!(matches!(
        &msgs[1],
        ControlMsg::ScanFile { path } if path == "/sdcard/Download/miravryn_drop_测试_αβ.txt"
    ));
    dismiss_miravryn_test_notifs(&client, &dev.serial);
    let _ = client.shell(
        &dev.serial,
        "rm -f /sdcard/Download/miravryn_drop_ascii.txt /sdcard/Download/miravryn_drop_测试_αβ.txt /data/local/tmp/miravryn-notifier.jar",
    );
    let _ = std::process::Command::new("adb")
        .args(["-s", &dev.serial, "uninstall", "com.miravryn.testdrop"])
        .output();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn middle_mouse_triggers_home_and_preserves_scroll() {
    let (sender, drain) = ControlSender::new_test_pair();
    let mut mgr = InputManager::new(
        InputConfig {
            control_enabled: true,
            keyboard_mode: KeyboardMode::Sdk,
            mouse_mode: MouseMode::Sdk,
            shortcut_mods: parse_shortcut_mods("lalt,lsuper").unwrap(),
            mouse_bindings: parse_mouse_bind("bhsn:++++").unwrap(),
            render_fit: RenderFit::Letterbox,
        },
        (1080, 2400),
        Some(sender),
        None,
        None,
    );
    mgr.handle_event(WindowInputEvent::GeometryChanged {
        surface: (1080, 2400),
        video: (1080, 2400),
    });
    mgr.handle_event(WindowInputEvent::CursorMoved {
        x: 540.0,
        y: 1200.0,
    });
    let _ = drain();

    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Pressed,
        button: MouseButton::Middle,
    });
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Released,
        button: MouseButton::Middle,
    });
    mgr.handle_event(WindowInputEvent::MouseWheel {
        delta: MouseScrollDelta::LineDelta(0.0, 1.0),
    });

    let msgs = drain();
    assert!(matches!(
        &msgs[0],
        ControlMsg::InjectKeycode {
            action: AKEY_EVENT_ACTION_DOWN,
            keycode: AKEYCODE_HOME,
            ..
        }
    ));
    assert!(matches!(
        &msgs[1],
        ControlMsg::InjectKeycode {
            action: AKEY_EVENT_ACTION_UP,
            keycode: AKEYCODE_HOME,
            ..
        }
    ));
    assert!(matches!(&msgs[2], ControlMsg::InjectScrollEvent { .. }));
}

#[test]
fn ctrl_shift_drag_releases_modifiers_and_drives_dual_pointers() {
    let (sender, drain) = ControlSender::new_test_pair();
    let mut mgr = InputManager::new(
        InputConfig {
            control_enabled: true,
            keyboard_mode: KeyboardMode::Sdk,
            mouse_mode: MouseMode::Sdk,
            shortcut_mods: parse_shortcut_mods("lalt,lsuper").unwrap(),
            mouse_bindings: parse_mouse_bind("bhsn:++++").unwrap(),
            render_fit: RenderFit::Letterbox,
        },
        (1080, 2400),
        Some(sender),
        None,
        None,
    );
    mgr.handle_event(WindowInputEvent::GeometryChanged {
        surface: (1080, 2400),
        video: (1080, 2400),
    });
    mgr.handle_event(WindowInputEvent::CursorMoved {
        x: 700.0,
        y: 1000.0,
    });
    let _ = drain();

    // Simulate holding Left Ctrl before clicking Left mouse button.
    mgr.process_key_event(
        PhysicalKey::Code(KeyCode::ControlLeft),
        &Key::Named(NamedKey::Control),
        None,
        ElementState::Pressed,
        false,
    );
    mgr.handle_event(WindowInputEvent::ModifiersChanged {
        state: ModifiersState::CONTROL,
    });
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Pressed,
        button: MouseButton::Left,
    });
    mgr.handle_event(WindowInputEvent::CursorMoved { x: 840.0, y: 800.0 });
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Released,
        button: MouseButton::Left,
    });

    let msgs = drain();
    let ctrl_down_idx = msgs
        .iter()
        .position(|m| {
            matches!(
                m,
                ControlMsg::InjectKeycode {
                    action: AKEY_EVENT_ACTION_DOWN,
                    keycode: AKEYCODE_CTRL_LEFT,
                    ..
                }
            )
        })
        .expect("Ctrl DOWN injected");
    let ctrl_up_idx = msgs
        .iter()
        .position(|m| {
            matches!(
                m,
                ControlMsg::InjectKeycode {
                    action: AKEY_EVENT_ACTION_UP,
                    keycode: AKEYCODE_CTRL_LEFT,
                    ..
                }
            )
        })
        .expect("Ctrl released before multitouch down");
    let finger_down_idx = msgs
        .iter()
        .position(|m| {
            matches!(
                m,
                ControlMsg::InjectTouchEvent {
                    action: AMOTION_EVENT_ACTION_DOWN,
                    pointer_id: POINTER_ID_GENERIC_FINGER,
                    ..
                }
            )
        })
        .expect("GENERIC_FINGER DOWN");
    let vfinger_down_idx = msgs
        .iter()
        .position(|m| {
            matches!(
                m,
                ControlMsg::InjectTouchEvent {
                    action: AMOTION_EVENT_ACTION_DOWN,
                    pointer_id: POINTER_ID_VIRTUAL_FINGER,
                    ..
                }
            )
        })
        .expect("VIRTUAL_FINGER DOWN");
    assert!(ctrl_down_idx < ctrl_up_idx);
    assert!(ctrl_up_idx < finger_down_idx);
    assert!(finger_down_idx < vfinger_down_idx);

    assert!(msgs.iter().any(|m| {
        matches!(
            m,
            ControlMsg::InjectTouchEvent {
                action: AMOTION_EVENT_ACTION_MOVE,
                pointer_id: POINTER_ID_VIRTUAL_FINGER,
                position: TouchPosition {
                    x: 240,
                    y: 1600,
                    ..
                },
                ..
            }
        )
    }));

    // Release ControlLeft before starting Shift + Drag.
    mgr.process_key_event(
        PhysicalKey::Code(KeyCode::ControlLeft),
        &Key::Named(NamedKey::Control),
        None,
        ElementState::Released,
        false,
    );
    // Shift + Drag -> vertical tilt (invert_x=true, invert_y=false).
    mgr.handle_event(WindowInputEvent::ModifiersChanged {
        state: ModifiersState::SHIFT,
    });
    mgr.process_key_event(
        PhysicalKey::Code(KeyCode::ShiftLeft),
        &Key::Named(NamedKey::Shift),
        None,
        ElementState::Pressed,
        false,
    );
    let _ = drain();
    mgr.handle_event(WindowInputEvent::CursorMoved { x: 300.0, y: 900.0 });
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Pressed,
        button: MouseButton::Left,
    });
    let shift_msgs = drain();
    assert!(shift_msgs.iter().any(|m| {
        matches!(
            m,
            ControlMsg::InjectKeycode {
                action: AKEY_EVENT_ACTION_UP,
                keycode: AKEYCODE_SHIFT_LEFT,
                ..
            }
        )
    }));
    assert!(shift_msgs.iter().any(|m| {
        matches!(
            m,
            ControlMsg::InjectTouchEvent {
                action: AMOTION_EVENT_ACTION_DOWN,
                pointer_id: POINTER_ID_VIRTUAL_FINGER,
                position: TouchPosition { x: 780, y: 900, .. },
                ..
            }
        )
    }));
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Released,
        button: MouseButton::Left,
    });

    // Ctrl + Shift + Drag -> horizontal tilt (invert_x=false, invert_y=true).
    mgr.handle_event(WindowInputEvent::ModifiersChanged {
        state: ModifiersState::CONTROL | ModifiersState::SHIFT,
    });
    let _ = drain();
    mgr.handle_event(WindowInputEvent::CursorMoved { x: 400.0, y: 700.0 });
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Pressed,
        button: MouseButton::Left,
    });
    let cs_msgs = drain();
    assert!(cs_msgs.iter().any(|m| {
        matches!(
            m,
            ControlMsg::InjectTouchEvent {
                action: AMOTION_EVENT_ACTION_DOWN,
                pointer_id: POINTER_ID_VIRTUAL_FINGER,
                position: TouchPosition {
                    x: 400,
                    y: 1700,
                    ..
                },
                ..
            }
        )
    }));
}

#[test]
fn touchpad_pinch_zoom_drives_symmetric_fingers_and_coexists_with_mouse() {
    let (sender, drain) = ControlSender::new_test_pair();
    let mut mgr = InputManager::new(
        InputConfig {
            control_enabled: true,
            keyboard_mode: KeyboardMode::Sdk,
            mouse_mode: MouseMode::Sdk,
            shortcut_mods: parse_shortcut_mods("lalt,lsuper").unwrap(),
            mouse_bindings: parse_mouse_bind("bhsn:++++").unwrap(),
            render_fit: RenderFit::Letterbox,
        },
        (1080, 2400),
        Some(sender),
        None,
        None,
    );
    mgr.handle_event(WindowInputEvent::GeometryChanged {
        surface: (1080, 2400),
        video: (1080, 2400),
    });
    let _ = drain();

    mgr.handle_event(WindowInputEvent::PinchGesture {
        phase: PinchPhase::Begin,
        scale_delta: 1.0,
        x: 540.0,
        y: 1200.0,
    });
    let begin_msgs = drain();
    assert_eq!(begin_msgs.len(), 2);
    assert!(matches!(
        &begin_msgs[0],
        ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_DOWN,
            pointer_id: POINTER_ID_GENERIC_FINGER,
            ..
        }
    ));
    assert!(matches!(
        &begin_msgs[1],
        ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_DOWN,
            pointer_id: POINTER_ID_VIRTUAL_FINGER,
            ..
        }
    ));

    mgr.handle_event(WindowInputEvent::PinchGesture {
        phase: PinchPhase::Delta,
        scale_delta: 1.25,
        x: 540.0,
        y: 1200.0,
    });
    let in_msgs = drain();
    assert_eq!(in_msgs.len(), 2);

    mgr.handle_event(WindowInputEvent::PinchGesture {
        phase: PinchPhase::Delta,
        scale_delta: 0.70,
        x: 540.0,
        y: 1200.0,
    });
    let out_msgs = drain();
    assert_eq!(out_msgs.len(), 2);

    mgr.handle_event(WindowInputEvent::PinchGesture {
        phase: PinchPhase::End,
        scale_delta: 1.0,
        x: 540.0,
        y: 1200.0,
    });
    let end_msgs = drain();
    assert_eq!(end_msgs.len(), 2);

    let span_of = |pair: &[ControlMsg]| -> i32 {
        match (&pair[0], &pair[1]) {
            (
                ControlMsg::InjectTouchEvent { position: a, .. },
                ControlMsg::InjectTouchEvent { position: b, .. },
            ) => b.x - a.x,
            _ => panic!("expected touch pair"),
        }
    };
    let s0 = span_of(&begin_msgs);
    let s_in = span_of(&in_msgs);
    let s_out = span_of(&out_msgs);
    assert!(s_in > s0, "spread must widen span ({s_in} > {s0})");
    assert!(s_out < s_in, "pinch must narrow span ({s_out} < {s_in})");
    assert!(matches!(
        &end_msgs[0],
        ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_UP,
            pointer_id: POINTER_ID_VIRTUAL_FINGER,
            ..
        }
    ));
    assert!(matches!(
        &end_msgs[1],
        ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_UP,
            pointer_id: POINTER_ID_GENERIC_FINGER,
            ..
        }
    ));

    // Coexistence: Left mouse press lifts any active pinch cleanly before mouse touch.
    mgr.handle_event(WindowInputEvent::PinchGesture {
        phase: PinchPhase::Begin,
        scale_delta: 1.0,
        x: 540.0,
        y: 1200.0,
    });
    let _ = drain();
    mgr.handle_event(WindowInputEvent::CursorMoved {
        x: 540.0,
        y: 1200.0,
    });
    mgr.handle_event(WindowInputEvent::MouseInput {
        state: ElementState::Pressed,
        button: MouseButton::Left,
    });
    let co_msgs = drain();
    assert!(co_msgs.iter().any(|m| {
        matches!(
            m,
            ControlMsg::InjectTouchEvent {
                action: AMOTION_EVENT_ACTION_UP,
                pointer_id: POINTER_ID_VIRTUAL_FINGER,
                ..
            }
        )
    }));
    assert!(co_msgs.iter().any(|m| {
        matches!(
            m,
            ControlMsg::InjectTouchEvent {
                action: AMOTION_EVENT_ACTION_DOWN,
                pointer_id: POINTER_ID_MOUSE,
                ..
            }
        )
    }));
}

#[test]
fn transfer_registry_tracks_real_progress_queue_cancel_and_dismiss() {
    let reg = TransferRegistry::new();
    let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let wakes_c = Arc::clone(&wakes);
    reg.set_wake_callback(Some(Arc::new(move || {
        wakes_c.fetch_add(1, Ordering::Relaxed);
    })));

    let (id1, _c1) = reg.enqueue_item("video.mp4".to_owned(), false, 1000);
    let (id2, c2) = reg.enqueue_item("app.apk".to_owned(), true, 2000);
    let snap0 = reg.snapshot();
    assert_eq!(snap0.len(), 2);
    assert_eq!(snap0[0].phase, TransferPhaseView::Queued);
    assert_eq!(snap0[1].phase, TransferPhaseView::Queued);

    reg.mark_transferring(id1, 1000);
    reg.update_progress(id1, 500);
    let snap1 = reg.snapshot();
    assert_eq!(snap1[0].phase, TransferPhaseView::Transferring);
    assert_eq!(snap1[0].percentage(), 50);

    reg.mark_completed(id1, "Saved to /sdcard/Download/video.mp4".to_owned());
    reg.cancel(id2);
    assert!(c2.load(Ordering::Acquire));

    let snap2 = reg.snapshot();
    assert!(matches!(
        &snap2[0].phase,
        TransferPhaseView::Completed { detail } if detail == "Saved to /sdcard/Download/video.mp4"
    ));
    assert!(snap2[0].remaining_dismiss_ratio.is_some());
    assert!(!snap2[0].dismiss_paused);
    assert_eq!(snap2[1].phase, TransferPhaseView::Cancelled);

    reg.set_hover_paused(true);
    let snap_paused = reg.snapshot();
    assert!(snap_paused[0].dismiss_paused);
    reg.set_hover_paused(false);
    let snap_resumed = reg.snapshot();
    assert!(!snap_resumed[0].dismiss_paused);

    reg.dismiss(id1);
    reg.dismiss(id2);
    assert!(reg.snapshot().is_empty());
    assert!(wakes.load(Ordering::Relaxed) >= 8);
}

#[test]
#[ignore = "requires physical ADB-connected Android device"]
fn physical_device_transfer_registry_real_cancel_preserves_preexisting() {
    let client = AdbClient::with_default_endpoint();
    let dev = client
        .select_target(&DeviceSelector::AutoSingle)
        .expect("select connected ADB device");

    let tmp_dir = std::env::temp_dir().join("miravryn_phys_cancel_test");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    let new_file = tmp_dir.join("miravryn_cancel_new_24m.bin");
    let pre_file = tmp_dir.join("miravryn_cancel_preexist_24m.bin");
    let seed_file = tmp_dir.join("seed.bin");
    let chunk = vec![0xA5u8; 1024 * 1024];
    {
        use std::io::Write;
        let mut f1 = std::fs::File::create(&new_file).unwrap();
        let mut f2 = std::fs::File::create(&pre_file).unwrap();
        for _ in 0..24 {
            f1.write_all(&chunk).unwrap();
            f2.write_all(&chunk).unwrap();
        }
    }
    std::fs::write(&seed_file, b"KEEP_THIS_PREEXISTING_FILE").unwrap();

    let _ = client.shell(
        &dev.serial,
        "rm -f /sdcard/Download/miravryn_cancel_new_24m.bin",
    );
    client
        .push_file_streaming(
            &dev.serial,
            &seed_file,
            "/sdcard/Download/miravryn_cancel_preexist_24m.bin",
            0o644,
        )
        .expect("seed preexisting remote file");

    let (ctrl_sender, _drain) = ControlSender::new_test_pair();
    let worker = FileDropWorker::spawn(
        client.clone(),
        dev.serial.clone(),
        "/sdcard/Download/".to_owned(),
        Some(ctrl_sender),
    )
    .expect("spawn FileDropWorker");
    let reg = worker.registry();

    // 1. Cancel newly created file mid-transfer -> partial remote file MUST be deleted.
    worker.enqueue(new_file);
    let mut cancelled_new = false;
    for _ in 0..150 {
        let items = reg.snapshot();
        if let Some(it) = items.first()
            && it.bytes_transferred > 0
            && it.bytes_transferred < it.total_bytes
        {
            reg.cancel(it.id);
            cancelled_new = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        cancelled_new,
        "never observed live mid-transfer progress to cancel"
    );
    std::thread::sleep(Duration::from_millis(450));
    assert!(
        !client
            .stat_remote_exists(&dev.serial, "/sdcard/Download/miravryn_cancel_new_24m.bin")
            .unwrap(),
        "cancelled newly created remote file must be cleaned up"
    );

    // 2. Cancel overwrite of pre-existing file mid-transfer -> remote file MUST NOT be deleted.
    worker.enqueue(pre_file);
    let mut cancelled_pre = false;
    for _ in 0..150 {
        let items = reg.snapshot();
        if let Some(it) = items
            .iter()
            .find(|r| r.file_name == "miravryn_cancel_preexist_24m.bin")
            && it.bytes_transferred > 0
            && it.bytes_transferred < it.total_bytes
        {
            reg.cancel(it.id);
            cancelled_pre = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(cancelled_pre, "never observed second mid-transfer progress");
    std::thread::sleep(Duration::from_millis(450));
    assert!(
        client
            .stat_remote_exists(
                &dev.serial,
                "/sdcard/Download/miravryn_cancel_preexist_24m.bin"
            )
            .unwrap(),
        "pre-existing remote file must survive cancellation"
    );

    worker.shutdown();
    let _ = client.shell(
        &dev.serial,
        "rm -f /sdcard/Download/miravryn_cancel_new_24m.bin /sdcard/Download/miravryn_cancel_preexist_24m.bin",
    );
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn discrete_mouse_wheel_passes_through_without_delay() {
    let mut filter = TouchpadScrollState::default();
    let t0 = std::time::Instant::now();
    assert_eq!(
        filter.feed_delta_at(MouseScrollDelta::LineDelta(0.0, -1.0), t0),
        (0.0, -1.0)
    );
    assert_eq!(
        filter.feed_delta_at(
            MouseScrollDelta::LineDelta(0.0, 2.0),
            t0 + Duration::from_millis(20)
        ),
        (0.0, 2.0)
    );
}

#[test]
fn precision_touchpad_gentle_and_inertia_swipes_emit_single_scroll() {
    let bursts: &[&[i16]] = &[
        // Ultra-gentle swipe (sum = -64/120)
        &[-8, -10, -14, -12, -10, -6, -4],
        // Gentle swipe (sum = -87/120)
        &[-8, -14, -18, -14, -10, -8, -6, -4, -3, -2],
        // Full 1-notch touchpad burst (sum = -120/120)
        &[-10, -14, -18, -22, -18, -14, -10, -8, -6],
        // Swipe + inertia coasting (sum = -170/120)
        &[-16, -24, -30, -28, -22, -16, -12, -8, -6, -4, -4],
        // Larger flick + inertia tail (sum = -267/120)
        &[
            -20, -34, -44, -40, -34, -26, -20, -14, -10, -8, -6, -5, -3, -3,
        ],
    ];

    let base = std::time::Instant::now();
    let mut filter = TouchpadScrollState::default();

    for (b_idx, burst) in bursts.iter().enumerate() {
        // Space bursts >= 150 ms apart so each starts a fresh two-finger swipe gesture.
        let g_start = base + Duration::from_millis(((b_idx as u64) + 1) * 700);
        let mut emitted = Vec::new();
        for (i, &raw) in burst.iter().enumerate() {
            let t = g_start + Duration::from_millis((i as u64) * 28);
            let (_, v) =
                filter.feed_delta_at(MouseScrollDelta::LineDelta(0.0, raw as f32 / 120.0), t);
            if v != 0.0 {
                emitted.push(v);
            }
        }
        assert_eq!(
            emitted,
            vec![-1.0],
            "burst #{b_idx} ({burst:?}) should emit exactly 1 scroll step, got {emitted:?}"
        );
    }
}

#[test]
fn precision_touchpad_continuous_scrolling_and_direction_reversal_remain_smooth() {
    let mut filter = TouchpadScrollState::default();
    let t0 = std::time::Instant::now();
    let mut emitted_down = 0;

    // Sustained steady scroll at ~-28/120 per 25ms tick (non-inertia continuous push)
    for i in 0..16u64 {
        let (_, v) = filter.feed_delta_at(
            MouseScrollDelta::LineDelta(0.0, -28.0 / 120.0),
            t0 + Duration::from_millis(i * 25),
        );
        if v < 0.0 {
            emitted_down += 1;
        }
    }
    assert!(
        emitted_down >= 2,
        "continuous sustained two-finger push should emit multiple scroll ticks (got {emitted_down})"
    );

    // Immediate reversal upward without waiting 150 ms should trigger cleanly
    let mut reversed_up = 0;
    let rev_base = t0 + Duration::from_millis(16 * 25 + 25);
    for (i, &raw) in [20i16, 28, 30].iter().enumerate() {
        let (_, v) = filter.feed_delta_at(
            MouseScrollDelta::LineDelta(0.0, raw as f32 / 120.0),
            rev_base + Duration::from_millis((i as u64) * 25),
        );
        if v > 0.0 {
            reversed_up += 1;
        }
    }
    assert_eq!(
        reversed_up, 1,
        "immediate direction reversal must respond promptly"
    );
}

#[test]
fn brightness_media_keys_and_host_delta_mapper_behave_accurately() {
    use miravryn_core::control::{
        BrightnessDeltaMapper, BrightnessKeyDedup,
        keycodes::{
            AKEY_EVENT_ACTION_DOWN, AKEY_EVENT_ACTION_UP, AKEYCODE_BRIGHTNESS_DOWN,
            AKEYCODE_BRIGHTNESS_UP, KeyboardTranslator,
        },
    };
    use winit::event::ElementState;
    use winit::keyboard::{ModifiersState, PhysicalKey};

    // 1. NamedKey::BrightnessDown / BrightnessUp translate to Android keycodes 220 / 221.
    let mut kt = KeyboardTranslator::new();
    let down_msgs = kt.translate_key_event(
        PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified),
        &Key::Named(NamedKey::BrightnessDown),
        None,
        ElementState::Pressed,
        false,
        ModifiersState::empty(),
    );
    assert_eq!(
        down_msgs,
        vec![ControlMsg::InjectKeycode {
            action: AKEY_EVENT_ACTION_DOWN,
            keycode: AKEYCODE_BRIGHTNESS_DOWN,
            repeat: 0,
            metastate: 0,
        }]
    );
    let up_msgs = kt.translate_key_event(
        PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified),
        &Key::Named(NamedKey::BrightnessDown),
        None,
        ElementState::Released,
        false,
        ModifiersState::empty(),
    );
    assert_eq!(
        up_msgs,
        vec![ControlMsg::InjectKeycode {
            action: AKEY_EVENT_ACTION_UP,
            keycode: AKEYCODE_BRIGHTNESS_DOWN,
            repeat: 0,
            metastate: 0,
        }]
    );

    let up_key_msgs = kt.translate_key_event(
        PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified),
        &Key::Named(NamedKey::BrightnessUp),
        None,
        ElementState::Pressed,
        false,
        ModifiersState::empty(),
    );
    assert_eq!(
        up_key_msgs,
        vec![ControlMsg::InjectKeycode {
            action: AKEY_EVENT_ACTION_DOWN,
            keycode: AKEYCODE_BRIGHTNESS_UP,
            repeat: 0,
            metastate: 0,
        }]
    );

    // 2. BrightnessDeltaMapper: initial level emits 0; 10% steps produce -1, -1, +1.
    let mut mapper = BrightnessDeltaMapper::new(60, 1);
    assert_eq!(mapper.update(60, 1), 0);
    assert_eq!(mapper.update(50, 1), -1);
    assert_eq!(mapper.update(40, 1), -1);
    assert_eq!(mapper.update(50, 1), 1);

    // Discrete 5% OEM snap handles 55 -> 50 -> 55 immediately.
    let mut discrete = BrightnessDeltaMapper::new(55, 1);
    assert_eq!(discrete.update(50, 1), -1);
    assert_eq!(discrete.update(55, 1), 1);

    // Continuous small slider ticks accumulate to 10% without over-stepping.
    let mut slider = BrightnessDeltaMapper::new(60, 1);
    assert_eq!(slider.update(58, 1), 0);
    assert_eq!(slider.update(56, 1), 0);
    assert_eq!(slider.update(54, 1), 0);
    assert_eq!(slider.update(52, 1), 0);
    assert_eq!(slider.update(50, 1), -1);

    // 0% floor and 100% ceiling guarantee a step.
    let mut edge = BrightnessDeltaMapper::new(4, 1);
    assert_eq!(edge.update(0, 1), -1);
    edge.resync(96, 1);
    assert_eq!(edge.update(100, 1), 1);

    // AC/DC policy switch re-anchors silently without emitting steps.
    let mut policy_switch = BrightnessDeltaMapper::new(70, 1);
    assert_eq!(policy_switch.update(40, 2), 0);
    assert_eq!(policy_switch.update(30, 2), -1);

    // Clamping on large jump (100 -> 0 -> -10 steps).
    let mut clamp_mapper = BrightnessDeltaMapper::new(100, 1);
    assert_eq!(clamp_mapper.update(0, 1), -10);

    // 3. BrightnessKeyDedup starts false and becomes true on mark_key_event.
    let dedup = BrightnessKeyDedup::new();
    assert!(!dedup.is_recent(Duration::from_millis(300)));
    dedup.mark_key_event();
    assert!(dedup.is_recent(Duration::from_millis(300)));
}

#[test]
#[ignore = "requires physical ADB-connected Android device"]
fn physical_device_large_transfer_notifications_and_phone_cancel() {
    use std::io::Write;
    let client = AdbClient::with_default_endpoint();
    let dev = client
        .select_target(&DeviceSelector::AutoSingle)
        .expect("select connected ADB device");

    let tmp_dir = std::env::temp_dir().join("miravryn_phys_notif_verify");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // Ensure /data/local/tmp has no stale Miravryn JAR or leftover notifications beforehand
    dismiss_miravryn_test_notifs(&client, &dev.serial);
    let _ = client.shell(
        &dev.serial,
        "rm -f /data/local/tmp/miravryn-server.jar /data/local/tmp/miravryn-notifier.jar /sdcard/Download/miravryn_large_verify_36m.bin /sdcard/Download/miravryn_phone_cancel_360m.bin /sdcard/Download/.miravryn_part_*",
    );

    let big_done_file = tmp_dir.join("miravryn_large_verify_36m.bin");
    let big_cancel_file = tmp_dir.join("miravryn_phone_cancel_360m.bin");
    let chunk = vec![0x5Au8; 1024 * 1024];
    {
        let mut f1 = std::fs::File::create(&big_done_file).unwrap();
        for _ in 0..36 {
            f1.write_all(&chunk).unwrap();
        }
        let mut f2 = std::fs::File::create(&big_cancel_file).unwrap();
        for _ in 0..360 {
            f2.write_all(&chunk).unwrap();
        }
    }

    let (ctrl_sender, _drain) = ControlSender::new_test_pair();
    let worker = FileDropWorker::spawn(
        client.clone(),
        dev.serial.clone(),
        "/sdcard/Download/".to_owned(),
        Some(ctrl_sender),
    )
    .expect("spawn FileDropWorker");
    let reg = worker.registry();

    // Scenario A: Large file (~36 MB) completes cleanly without getting stuck at 100%
    worker.enqueue(big_done_file);
    let mut saw_mid_prog = false;
    for _ in 0..250 {
        let list = client
            .shell(&dev.serial, "cmd notification list")
            .unwrap_or_default();
        if let Some(prog_key) = list
            .lines()
            .map(str::trim)
            .find(|l| l.contains("miravryn_xfer_prog_"))
        {
            let info = client
                .shell(&dev.serial, &format!("cmd notification get '{prog_key}'"))
                .unwrap_or_default();
            if !info.contains("no active notification") {
                assert!(
                    info.contains("android.substName=String (Miravryn)"),
                    "expected Miravryn substName on progress: {info}"
                );
                assert!(
                    info.contains("typ=BITMAP"),
                    "expected custom Miravryn bitmap icons on progress: {info}"
                );
                assert!(
                    info.contains("\"Cancel\""),
                    "expected Cancel action button on progress notification: {info}"
                );
                saw_mid_prog = true;
                break;
            }
        }
        if list.contains("miravryn_xfer_done_1") {
            saw_mid_prog = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    assert!(
        saw_mid_prog,
        "expected live progress or completion notification on phone"
    );

    // Wait for completion of #1
    let mut completed = false;
    for _ in 0..400 {
        let items = reg.snapshot();
        if let Some(it) = items.first()
            && matches!(it.phase, TransferPhaseView::Completed { .. })
        {
            completed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(completed, "expected 36MB file transfer to complete");
    std::thread::sleep(Duration::from_millis(700));

    let list_after_done = client
        .shell(&dev.serial, "cmd notification list")
        .unwrap_or_default();
    assert!(
        !list_after_done.contains("miravryn_xfer_prog_1"),
        "progress notification must NOT remain stuck after completion: {list_after_done}"
    );
    let done_key = list_after_done
        .lines()
        .map(str::trim)
        .find(|l| l.contains("miravryn_xfer_done_1"))
        .expect("expected miravryn_xfer_done_1 after completion");
    let done_info = client
        .shell(&dev.serial, &format!("cmd notification get '{done_key}'"))
        .unwrap_or_default();
    assert!(
        done_info.contains("android.substName=String (Miravryn)"),
        "expected Miravryn substName on done: {done_info}"
    );
    assert!(
        done_info.contains("typ=BITMAP"),
        "expected custom Miravryn bitmap icon on done: {done_info}"
    );
    assert!(
        done_info.contains("PendingIntent{"),
        "expected tappable PendingIntent on done notification: {done_info}"
    );
    assert!(
        done_info.contains("\"Open Folder\""),
        "expected Open Folder action button on done notification: {done_info}"
    );
    dismiss_miravryn_test_notifs(&client, &dev.serial);

    // Scenario B: Large file (~360 MB) cancelled by tapping real Cancel button on Android notification
    worker.enqueue(big_cancel_file);
    let mut active_id = None;
    for _ in 0..200 {
        let items = reg.snapshot();
        if let Some(it) = items.iter().find(|it| {
            matches!(it.phase, TransferPhaseView::Transferring) && it.bytes_transferred > 0
        }) {
            active_id = Some(it.id);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let cancel_id = active_id.expect("expected active transfer #2 to cancel from phone");

    let prog_tag = format!("miravryn_xfer_prog_{cancel_id}");
    for _ in 0..100 {
        let lst = client
            .shell(&dev.serial, "cmd notification list")
            .unwrap_or_default();
        if lst.contains(&prog_tag) {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }

    let _ = client.shell(&dev.serial, "input keyevent KEYCODE_WAKEUP");
    let _ = client.shell(&dev.serial, "cmd statusbar expand-notifications");
    std::thread::sleep(Duration::from_millis(400));
    let mut ui_xml = client
        .shell(
            &dev.serial,
            "uiautomator dump /data/local/tmp/miravryn_shade.xml >/dev/null 2>&1 && cat /data/local/tmp/miravryn_shade.xml; rm -f /data/local/tmp/miravryn_shade.xml",
        )
        .unwrap_or_default();

    let mut cancel_pos = parse_android_node_center(&ui_xml, "text=\"Cancel\"");
    if cancel_pos.is_none()
        && let Some((cx, cy)) = parse_android_node_center(&ui_xml, "text=\"Receiving · ")
            .or_else(|| parse_android_node_center(&ui_xml, "text=\"Miravryn\""))
    {
        let _ = client.shell(
            &dev.serial,
            &format!("input swipe {cx} {cy} {cx} {} 250", cy + 260),
        );
        std::thread::sleep(Duration::from_millis(350));
        ui_xml = client
            .shell(
                &dev.serial,
                "uiautomator dump /data/local/tmp/miravryn_shade.xml >/dev/null 2>&1 && cat /data/local/tmp/miravryn_shade.xml; rm -f /data/local/tmp/miravryn_shade.xml",
            )
            .unwrap_or_default();
        cancel_pos = parse_android_node_center(&ui_xml, "text=\"Cancel\"");
    }

    let tapped = cancel_pos.is_some_and(|(bx, by)| {
        let _ = client.shell(&dev.serial, &format!("input tap {bx} {by}"));
        true
    });
    std::thread::sleep(Duration::from_millis(250));
    let still_running = reg
        .snapshot()
        .into_iter()
        .any(|it| it.id == cancel_id && matches!(it.phase, TransferPhaseView::Transferring));
    let _ = client.shell(&dev.serial, "cmd statusbar collapse");
    let miravryn_nodes: Vec<&str> = ui_xml
        .split("<node ")
        .filter(|seg| {
            seg.contains("Miravryn")
                || seg.contains("Receiving")
                || seg.contains("Cancel")
                || seg.contains("action0")
        })
        .map(|seg| seg.split('>').next().unwrap_or(seg))
        .collect();
    assert!(
        tapped,
        "expected visible Cancel button on Android notification shade to tap (still_running={still_running}, miravryn_nodes={miravryn_nodes:?})"
    );

    let mut cancelled_on_desktop = false;
    for _ in 0..200 {
        let items = reg.snapshot();
        if let Some(it) = items.iter().find(|it| it.id == cancel_id)
            && it.phase == TransferPhaseView::Cancelled
        {
            cancelled_on_desktop = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        cancelled_on_desktop,
        "tapping Cancel button on phone notification must abort FileDropWorker and mark Cancelled on desktop"
    );
    std::thread::sleep(Duration::from_millis(500));

    let list_after_cancel = client
        .shell(&dev.serial, "cmd notification list")
        .unwrap_or_default();
    assert!(
        !list_after_cancel.contains(&prog_tag),
        "progress notification must vanish after phone-side cancel: {list_after_cancel}"
    );

    worker.shutdown();

    // Cleanup temp artifacts & leftover test notifications/files
    dismiss_miravryn_test_notifs(&client, &dev.serial);
    let _ = client.shell(
        &dev.serial,
        "rm -f /sdcard/Download/miravryn_large_verify_36m.bin /sdcard/Download/miravryn_phone_cancel_360m.bin /sdcard/Download/.miravryn_part_* /data/local/tmp/miravryn-notifier.jar",
    );
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

fn dismiss_miravryn_test_notifs(client: &AdbClient, serial: &str) {
    let list = client
        .shell(serial, "cmd notification list")
        .unwrap_or_default();
    let mut payload = String::new();
    for entry in list.lines().map(str::trim) {
        if !entry.contains("miravryn_xfer_") {
            continue;
        }
        let parts: Vec<&str> = entry.split('|').collect();
        if parts.len() >= 4
            && let Ok(id) = parts[2].trim().parse::<i32>()
        {
            let tag = parts[3].trim();
            if tag.starts_with("miravryn_xfer_") {
                payload.push_str(&format!("DISMISS\t{tag}\t{id}\n"));
            }
        }
    }
    if payload.is_empty() {
        return;
    }
    payload.push_str("QUIT\n");
    let jar_local = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../android/server/build/outputs/miravryn-server.jar");
    if !jar_local.is_file() {
        return;
    }
    let remote = "/data/local/tmp/miravryn-notif-clean.jar";
    let push_ok = std::process::Command::new("adb")
        .args(["-s", serial, "push"])
        .arg(&jar_local)
        .arg(remote)
        .output()
        .is_ok_and(|o| o.status.success());
    if !push_ok {
        return;
    }
    use std::io::Write;
    if let Ok(mut child) = std::process::Command::new("adb")
        .args([
            "-s",
            serial,
            "shell",
            &format!(
                "CLASSPATH={remote} app_process / com.miravryn.server.TransferNotifier --unlink-jar {remote} --dismiss-stdin"
            ),
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(payload.as_bytes());
        }
        let _ = child.wait();
    }
}

fn parse_android_node_center(xml: &str, attr_prefix: &str) -> Option<(i32, i32)> {
    for seg in xml.split("<node ") {
        if !seg.contains(attr_prefix) {
            continue;
        }
        if let Some(b_start) = seg.find("bounds=\"[") {
            let rest = &seg[b_start + 8..];
            if let Some(b_end) = rest.find('"') {
                let coords = &rest[..b_end];
                let nums: Vec<i32> = coords
                    .split(['[', ']', ','])
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| s.parse::<i32>().ok())
                    .collect();
                if nums.len() == 4 {
                    return Some(((nums[0] + nums[2]) / 2, (nums[1] + nums[3]) / 2));
                }
            }
        }
    }
    None
}
