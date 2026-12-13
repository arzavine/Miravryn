use miravryn_media::probe_ffmpeg_runtime;

#[test]
fn gate_ffmpeg_01_runtime_lgpl_and_codec_discovery() {
    let report = probe_ffmpeg_runtime().expect("GATE-FFMPEG-01 probe must succeed at runtime");

    println!("Binding: {}", report.binding_name);
    println!("avutil:     {}", report.avutil_version);
    println!("avcodec:    {}", report.avcodec_version);
    println!("avformat:   {}", report.avformat_version);
    println!("swresample: {}", report.swresample_version);
    println!("license:    {}", report.avcodec_license);
    println!("is_gpl:     {}", report.is_gpl_enabled);
    println!("hw_types:   {:?}", report.hw_device_types);
    println!("alloc_ok:   {}", report.packet_frame_alloc_ok);

    assert!(
        !report.is_gpl_enabled,
        "GPL/nonfree FFmpeg build is forbidden"
    );
    assert!(
        report.avcodec_license.contains("LGPL"),
        "expected LGPL license, got {}",
        report.avcodec_license
    );
    assert!(report.has_h264_decoder, "missing h264 decoder");
    assert!(report.has_hevc_decoder, "missing hevc decoder");
    assert!(report.has_av1_decoder, "missing av1/libdav1d decoder");
    assert!(report.has_vp8_decoder, "missing vp8 decoder");
    assert!(report.has_vp9_decoder, "missing vp9 decoder");
    assert!(report.has_opus_decoder, "missing opus decoder");
    assert!(report.has_aac_decoder, "missing aac decoder");
    assert!(report.has_flac_decoder, "missing flac decoder");
    assert!(report.has_pcm_s16le_decoder, "missing pcm_s16le decoder");
    assert!(
        report.packet_frame_alloc_ok,
        "AVFrame buffer allocation failed"
    );
    assert!(
        report.hw_device_types.iter().any(|t| t == "d3d11va"),
        "expected d3d11va hwdevice support on Windows FFmpeg build"
    );
    assert!(
        report.avutil_configuration.contains("--enable-shared"),
        "expected shared/dynamic FFmpeg build"
    );
}
