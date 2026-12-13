use std::process::Command;

fn miravryn_bin() -> &'static str {
    env!("CARGO_BIN_EXE_miravryn")
}

#[test]
fn cli_help_exits_zero_and_exposes_phase03_flags() {
    let out = Command::new(miravryn_bin())
        .arg("--help")
        .output()
        .expect("run miravryn --help");
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Miravryn"));
    assert!(stdout.contains("--list-encoders"));
    assert!(stdout.contains("--list-displays"));
    assert!(stdout.contains("--video-codec"));
    assert!(stdout.contains("--hwdec"));
    assert!(stdout.contains("--render-fit"));
    assert!(stdout.contains("--time-limit"));
}

#[test]
fn cli_version_exits_zero() {
    let out = Command::new(miravryn_bin())
        .arg("--version")
        .output()
        .expect("run miravryn --version");
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("miravryn "));
    assert!(stdout.contains("5.0.1"));
}

#[test]
fn cli_rejects_conflicting_selectors() {
    let out = Command::new(miravryn_bin())
        .args(["-d", "-e", "--list-displays"])
        .output()
        .expect("run conflicting selectors");
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("at most one device selector"));
}

#[test]
fn cli_rejects_invalid_phase03_arguments() {
    let bad_port = Command::new(miravryn_bin())
        .args(["-p", "28000:27000", "--list-displays"])
        .output()
        .expect("run bad port");
    assert_eq!(bad_port.status.code(), Some(1));

    let bad_verb = Command::new(miravryn_bin())
        .args(["-V", "bogus", "--list-displays"])
        .output()
        .expect("run bad verbosity");
    assert_eq!(bad_verb.status.code(), Some(1));

    let bad_codec = Command::new(miravryn_bin())
        .args(["--video-codec", "divx", "--no-window"])
        .output()
        .expect("run bad codec");
    assert_eq!(bad_codec.status.code(), Some(1));

    let bad_hwdec = Command::new(miravryn_bin())
        .args(["--hwdec", "cuda", "--no-window"])
        .output()
        .expect("run bad hwdec");
    assert_eq!(bad_hwdec.status.code(), Some(1));

    let bad_color = Command::new(miravryn_bin())
        .args(["--background-color", "nothex", "--no-window"])
        .output()
        .expect("run bad color");
    assert_eq!(bad_color.status.code(), Some(1));

    let bad_rate = Command::new(miravryn_bin())
        .args(["-b", "0", "--no-window"])
        .output()
        .expect("run bad bitrate");
    assert_eq!(bad_rate.status.code(), Some(1));
}

#[test]
fn cli_check_ffmpeg_gate_succeeds() {
    let out = Command::new(miravryn_bin())
        .arg("--check-ffmpeg")
        .output()
        .expect("run --check-ffmpeg");
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("GATE-FFMPEG-01 OK"));
    assert!(stdout.contains("gpl=false"));
}

#[test]
fn cli_exposes_and_validates_d3d11_render_driver() {
    let help = Command::new(miravryn_bin())
        .arg("--help")
        .output()
        .expect("run --help");
    assert_eq!(help.status.code(), Some(0));
    let help_out = String::from_utf8_lossy(&help.stdout);
    assert!(help_out.contains("d3d11"), "--help must mention d3d11");

    // Passing `--render-driver d3d11 --check-ffmpeg` must pass CLI parsing and validation cleanly.
    let ok = Command::new(miravryn_bin())
        .args(["--render-driver", "d3d11", "--check-ffmpeg"])
        .output()
        .expect("run --render-driver d3d11 --check-ffmpeg");
    assert_eq!(ok.status.code(), Some(0));

    let bad = Command::new(miravryn_bin())
        .args(["--render-driver", "metal", "--no-window"])
        .output()
        .expect("run bad render-driver");
    assert_eq!(bad.status.code(), Some(1));
}

#[test]
fn cli_rejects_invalid_phase05_channel_and_container_combinations() {
    for (args, error) in [
        (vec!["--no-audio", "--require-audio"], "--require-audio"),
        (
            vec!["--audio-source", "output", "--audio-dup"],
            "--audio-dup",
        ),
        (
            vec!["--no-video", "--no-audio", "--no-control"],
            "no enabled",
        ),
        (vec!["--record-format", "mkv"], "require --record"),
    ] {
        let output = Command::new(miravryn_bin()).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains(error));
    }

    let path = std::env::temp_dir().join(format!("miravryn-invalid-{}.wav", std::process::id()));
    let output = Command::new(miravryn_bin())
        .args(["--no-video", "--audio-codec", "opus", "-r"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--audio-codec=raw"));
}

#[test]
fn phase07_cli_reports_platform_and_input_conflicts() {
    let cases: &[(&[&str], &str)] = &[
        (
            &["--tcpip=192.0.2.5", "-d"],
            "conflicts with device selectors",
        ),
        (
            &["--prefer-text", "--raw-key-events"],
            "cannot be used with",
        ),
        (
            &["--keyboard=uhid", "--no-key-repeat"],
            "require --keyboard=sdk",
        ),
        (
            &["--display-orientation=72"],
            "invalid --display-orientation",
        ),
        (&["--v4l2-buffer=20"], "--v4l2-sink"),
    ];
    for (args, expected) in cases {
        let output = std::process::Command::new(miravryn_bin())
            .args(*args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    #[cfg(not(target_os = "linux"))]
    {
        let output = std::process::Command::new(miravryn_bin())
            .args(["--v4l2-sink=/dev/video2"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("only on Linux"));
    }
}

#[test]
fn phase07_cli_generates_completion_and_manual() {
    for (flag, expected) in [
        ("--completions=powershell", "Register-ArgumentCompleter"),
        ("--manpage", ".TH miravryn"),
    ] {
        let output = std::process::Command::new(miravryn_bin())
            .arg(flag)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains(expected));
    }
}
