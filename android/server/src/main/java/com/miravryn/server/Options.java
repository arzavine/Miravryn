/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`Options.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server;

import android.graphics.Rect;
import android.util.Pair;
import com.miravryn.server.model.NewDisplay;
import com.miravryn.server.model.Orientation;
import com.miravryn.server.model.Size;
import com.miravryn.server.video.CameraFacing;
import com.miravryn.server.video.CameraAspectRatio;
import com.miravryn.server.video.VideoSource;
import com.miravryn.server.wrappers.WindowManager;

import com.miravryn.server.audio.AudioSource;
import com.miravryn.server.model.CodecOption;
import com.miravryn.server.util.Ln;

import java.util.List;
import java.util.Locale;

public final class Options {
    private VideoSource videoSource = VideoSource.DISPLAY;
    private float angle;
    private Rect crop;
    private String cameraId;
    private Size cameraSize;
    private CameraFacing cameraFacing;
    private CameraAspectRatio cameraAspectRatio;
    private float cameraZoom = 1;
    private int cameraFps;
    private boolean cameraHighSpeed;
    private boolean cameraTorch;
    private int displayImePolicy = -1;
    private NewDisplay newDisplay;
    private boolean vdDestroyContent = true;
    private boolean vdSystemDecorations = true;
    private boolean flexDisplay;
    private Orientation.Lock captureOrientationLock = Orientation.Lock.Unlocked;
    private Orientation captureOrientation = Orientation.Orient0;
    private boolean listCameras;
    private boolean listCameraSizes;
    private boolean listApps;
    private boolean listAppCatalog;


    private boolean clipboardAutosync = true;
    private boolean powerOn = true;
    private boolean powerOffOnClose;
    private boolean stayAwake;
    private int screenOffTimeout = -1;
    private boolean showTouches;
    private boolean keepActive;
    private Ln.Level logLevel = Ln.Level.INFO;
    private int scid = -1;
    private boolean video = true;
    private boolean audio = false;
    private AudioSource audioSource = AudioSource.OUTPUT;
    private AudioCodec audioCodec = AudioCodec.OPUS;
    private boolean audioDup;
    private int audioBitRate = 128_000;
    private String audioEncoder;
    private List<CodecOption> audioCodecOptions;
    private boolean control = false;
    private int displayId = 0;
    private int maxSize = 0;
    private int minSizeAlignment = 1;
    private VideoCodec videoCodec = VideoCodec.H264;
    private String videoEncoder;
    private int videoBitRate = 8_000_000;
    private float maxFps = 0;
    private List<CodecOption> videoCodecOptions;
    private boolean downsizeOnError = true;
    private boolean ignoreVideoEncoderConstraints;
    private boolean tunnelForward;
    private boolean cleanup = true;
    private boolean sendDeviceMeta = true;
    private boolean sendFrameMeta = true;
    private boolean sendDummyByte = true;
    private boolean sendStreamMeta = true;
    private boolean listEncoders;
    private boolean listDisplays;
    private boolean bootstrapProbe;

    public Ln.Level getLogLevel() {
        return logLevel;
    }

    public boolean getClipboardAutosync() {
        return clipboardAutosync;
    }

    public boolean getPowerOn() {
        return powerOn;
    }

    public boolean getPowerOffScreenOnClose() {
        return powerOffOnClose;
    }

    public boolean getStayAwake() {
        return stayAwake;
    }

    public int getScreenOffTimeout() {
        return screenOffTimeout;
    }

    public boolean getShowTouches() {
        return showTouches;
    }

    public boolean getKeepActive() {
        return keepActive;
    }

    public int getScid() {
        return scid;
    }

    public boolean getVideo() {
        return video;
    }

    public boolean getAudio() {
        return audio;
    }

    public AudioSource getAudioSource() {
        return audioSource;
    }

    public AudioCodec getAudioCodec() {
        return audioCodec;
    }

    public boolean getAudioDup() {
        return audioDup;
    }

    public int getAudioBitRate() {
        return audioBitRate;
    }

    public String getAudioEncoder() {
        return audioEncoder;
    }

    public List<CodecOption> getAudioCodecOptions() {
        return audioCodecOptions;
    }

    public boolean getControl() {
        return control;
    }

    public int getDisplayId() {
        return displayId;
    }

    public int getMaxSize() {
        return maxSize;
    }

    public int getMinSizeAlignment() {
        return minSizeAlignment;
    }

    public VideoCodec getVideoCodec() {
        return videoCodec;
    }

    public String getVideoEncoder() {
        return videoEncoder;
    }

    public int getVideoBitRate() {
        return videoBitRate;
    }

    public float getMaxFps() {
        return maxFps;
    }

    public List<CodecOption> getVideoCodecOptions() {
        return videoCodecOptions;
    }

    public boolean getDownsizeOnError() {
        return downsizeOnError;
    }

    public boolean getIgnoreVideoEncoderConstraints() {
        return ignoreVideoEncoderConstraints;
    }

    public boolean isTunnelForward() {
        return tunnelForward;
    }

    public boolean getCleanup() {
        return cleanup;
    }

    public boolean getSendDeviceMeta() {
        return sendDeviceMeta;
    }

    public boolean getSendFrameMeta() {
        return sendFrameMeta;
    }

    public boolean getSendDummyByte() {
        return sendDummyByte;
    }

    public boolean getSendStreamMeta() {
        return sendStreamMeta;
    }

    public boolean getListEncoders() {
        return listEncoders;
    }

    public boolean getListDisplays() {
        return listDisplays;
    }

    public boolean isBootstrapProbe() {
        return bootstrapProbe;
    }

    public boolean isListMode() {
        return listEncoders || listDisplays || listCameras || listCameraSizes || listApps || listAppCatalog;
    }

    public static Options parse(String expectedProtoVersion, String... args) {
        if (args == null || args.length == 0) {
            throw new IllegalArgumentException("Missing protocol version argument");
        }
        String clientProtoVersion = args[0];
        if (!expectedProtoVersion.equals(clientProtoVersion)) {
            throw new IllegalArgumentException(
                    "Protocol version mismatch: client=" + clientProtoVersion + ", server_compat=" + expectedProtoVersion);
        }

        Options options = new Options();
        for (int i = 1; i < args.length; ++i) {
            String arg = args[i];
            int equalIndex = arg.indexOf('=');
            if (equalIndex == -1) {
                throw new IllegalArgumentException("Expected key=value parameter: \"" + arg + "\"");
            }
            String key = arg.substring(0, equalIndex);
            String value = arg.substring(equalIndex + 1);
            switch (key) {
                case "scid":
                    int scid = Integer.parseInt(value, 16);
                    if (scid < -1) {
                        throw new IllegalArgumentException("scid may not be negative (except -1): " + scid);
                    }
                    options.scid = scid;
                    break;
                case "log_level":
                    options.logLevel = Ln.Level.valueOf(value.toUpperCase(Locale.ENGLISH));
                    break;
                case "video":
                    options.video = Boolean.parseBoolean(value);
                    break;
                case "audio":
                    options.audio = Boolean.parseBoolean(value);
                    break;
                case "audio_source":
                    options.audioSource = AudioSource.findByName(value);
                    if (options.audioSource == null) {
                        throw new IllegalArgumentException("Unsupported audio source: " + value);
                    }
                    break;
                case "audio_codec":
                    options.audioCodec = AudioCodec.findByName(value);
                    if (options.audioCodec == null) {
                        throw new IllegalArgumentException("Unsupported audio codec: " + value);
                    }
                    break;
                case "audio_dup":
                    options.audioDup = Boolean.parseBoolean(value);
                    break;
                case "audio_bit_rate":
                    options.audioBitRate = Integer.parseInt(value);
                    if (options.audioBitRate <= 0) {
                        throw new IllegalArgumentException("audio_bit_rate must be positive");
                    }
                    break;
                case "audio_encoder":
                    options.audioEncoder = value;
                    break;
                case "audio_codec_options":
                    options.audioCodecOptions = CodecOption.parse(value);
                    break;
                case "control":
                    options.control = Boolean.parseBoolean(value);
                    break;
                case "clipboard_autosync":
                    options.clipboardAutosync = Boolean.parseBoolean(value);
                    break;
                case "power_on":
                    options.powerOn = Boolean.parseBoolean(value);
                    break;
                case "power_off_on_close":
                    options.powerOffOnClose = Boolean.parseBoolean(value);
                    break;
                case "stay_awake":
                    options.stayAwake = Boolean.parseBoolean(value);
                    break;
                case "screen_off_timeout":
                    options.screenOffTimeout = Integer.parseInt(value);
                    break;
                case "show_touches":
                    options.showTouches = Boolean.parseBoolean(value);
                    break;
                case "keep_active":
                    options.keepActive = Boolean.parseBoolean(value);
                    break;
                case "display_id":
                    options.displayId = Integer.parseInt(value);
                    if (options.displayId < 0) {
                        throw new IllegalArgumentException("display_id must not be negative: " + options.displayId);
                    }
                    break;
                case "max_size":
                    options.maxSize = Integer.parseInt(value);
                    if (options.maxSize < 0) {
                        throw new IllegalArgumentException("max_size must not be negative: " + options.maxSize);
                    }
                    break;
                case "min_size_alignment":
                    int alignment = Integer.parseInt(value);
                    if (alignment <= 0 || (alignment & (alignment - 1)) != 0) {
                        throw new IllegalArgumentException("min_size_alignment must be a positive power of 2: " + alignment);
                    }
                    options.minSizeAlignment = alignment;
                    break;
                case "video_codec":
                    VideoCodec videoCodec = VideoCodec.findByName(value);
                    if (videoCodec == null) {
                        throw new IllegalArgumentException("Video codec " + value + " not supported");
                    }
                    options.videoCodec = videoCodec;
                    break;
                case "video_encoder":
                    if (!value.isEmpty()) {
                        options.videoEncoder = value;
                    }
                    break;
                case "video_bit_rate":
                    options.videoBitRate = Integer.parseInt(value);
                    if (options.videoBitRate <= 0) {
                        throw new IllegalArgumentException("video_bit_rate must be positive: " + options.videoBitRate);
                    }
                    break;
                case "max_fps":
                    options.maxFps = Float.parseFloat(value);
                    if (options.maxFps < 0) {
                        throw new IllegalArgumentException("max_fps must not be negative: " + options.maxFps);
                    }
                    break;
                case "video_codec_options":
                    options.videoCodecOptions = CodecOption.parse(value);
                    break;
                case "downsize_on_error":
                    options.downsizeOnError = Boolean.parseBoolean(value);
                    break;
                case "ignore_video_encoder_constraints":
                    options.ignoreVideoEncoderConstraints = Boolean.parseBoolean(value);
                    break;
                case "tunnel_forward":
                    options.tunnelForward = Boolean.parseBoolean(value);
                    break;
                case "cleanup":
                    options.cleanup = Boolean.parseBoolean(value);
                    break;
                case "send_device_meta":
                    options.sendDeviceMeta = Boolean.parseBoolean(value);
                    break;
                case "send_frame_meta":
                    options.sendFrameMeta = Boolean.parseBoolean(value);
                    break;
                case "send_dummy_byte":
                    options.sendDummyByte = Boolean.parseBoolean(value);
                    break;
                case "send_codec_meta":
                case "send_stream_meta":
                    options.sendStreamMeta = Boolean.parseBoolean(value);
                    break;
                case "list_encoders":
                    options.listEncoders = Boolean.parseBoolean(value);
                    break;
                case "list_displays":
                    options.listDisplays = Boolean.parseBoolean(value);
                    break;
                case "bootstrap_probe":
                    options.bootstrapProbe = Boolean.parseBoolean(value);
                    break;
                case "video_source":
                    VideoSource videoSource = VideoSource.findByName(value);
                    if (videoSource == null) {
                        throw new IllegalArgumentException("Video source " + value + " not supported");
                    }
                    options.videoSource = videoSource;
                    break;
                case "angle":
                    options.angle = parseFloat("angle", value);
                    break;
                case "crop":
                    if (!value.isEmpty()) {
                        options.crop = parseCrop(value);
                    }
                    break;
                case "list_cameras":
                    options.listCameras = Boolean.parseBoolean(value);
                    break;
                case "list_camera_sizes":
                    options.listCameraSizes = Boolean.parseBoolean(value);
                    break;
                case "list_apps":
                    options.listApps = Boolean.parseBoolean(value);
                    break;
                case "list_app_catalog":
                    options.listAppCatalog = Boolean.parseBoolean(value);
                    break;
                case "camera_id":
                    if (!value.isEmpty()) {
                        options.cameraId = value;
                    }
                    break;
                case "camera_size":
                    if (!value.isEmpty()) {
                        options.cameraSize = parseSize(value);
                    }
                    break;
                case "camera_facing":
                    if (!value.isEmpty()) {
                        CameraFacing facing = CameraFacing.findByName(value);
                        if (facing == null) {
                            throw new IllegalArgumentException("Camera facing " + value + " not supported");
                        }
                        options.cameraFacing = facing;
                    }
                    break;
                case "camera_ar":
                    if (!value.isEmpty()) {
                        options.cameraAspectRatio = parseCameraAspectRatio(value);
                    }
                    break;
                case "camera_zoom":
                    if (!value.isEmpty()) {
                        options.cameraZoom = Float.parseFloat(value);
                    }
                    break;
                case "camera_fps":
                    options.cameraFps = Integer.parseInt(value);
                    break;
                case "camera_high_speed":
                    options.cameraHighSpeed = Boolean.parseBoolean(value);
                    break;
                case "camera_torch":
                    options.cameraTorch = Boolean.parseBoolean(value);
                    break;
                case "new_display":
                    options.newDisplay = parseNewDisplay(value);
                    break;
                case "vd_destroy_content":
                    options.vdDestroyContent = Boolean.parseBoolean(value);
                    break;
                case "vd_system_decorations":
                    options.vdSystemDecorations = Boolean.parseBoolean(value);
                    break;
                case "flex_display":
                    options.flexDisplay = Boolean.parseBoolean(value);
                    break;
                case "capture_orientation":
                    Pair<Orientation.Lock, Orientation> pair = parseCaptureOrientation(value);
                    options.captureOrientationLock = pair.first;
                    options.captureOrientation = pair.second;
                    break;
                case "display_ime_policy":
                    options.displayImePolicy = parseDisplayImePolicy(value);
                    break;
                default:
                    Ln.w("Ignored unsupported option in Miravryn server: " + key);
                    break;
            }
        }
        if (options.audioDup && (!options.audio || options.audioSource != AudioSource.PLAYBACK)) {
            throw new IllegalArgumentException("audio_dup requires playback capture");
        }
        return options;
    }

    public VideoSource getVideoSource() {
        return videoSource;
    }

    public float getAngle() {
        return angle;
    }

    public Rect getCrop() {
        return crop;
    }

    public String getCameraId() {
        return cameraId;
    }

    public Size getCameraSize() {
        return cameraSize;
    }

    public CameraFacing getCameraFacing() {
        return cameraFacing;
    }

    public CameraAspectRatio getCameraAspectRatio() {
        return cameraAspectRatio;
    }

    public float getCameraZoom() {
        return cameraZoom;
    }

    public int getCameraFps() {
        return cameraFps;
    }

    public boolean getCameraHighSpeed() {
        return cameraHighSpeed;
    }

    public boolean getCameraTorch() {
        return cameraTorch;
    }

    public int getDisplayImePolicy() {
        return displayImePolicy;
    }

    public NewDisplay getNewDisplay() {
        return newDisplay;
    }

    public boolean getVDDestroyContent() {
        return vdDestroyContent;
    }

    public boolean getVDSystemDecorations() {
        return vdSystemDecorations;
    }

    public boolean getFlexDisplay() {
        return flexDisplay;
    }

    public Orientation.Lock getCaptureOrientationLock() {
        return captureOrientationLock;
    }

    public Orientation getCaptureOrientation() {
        return captureOrientation;
    }

    public boolean getListCameras() {
        return listCameras;
    }

    public boolean getListCameraSizes() {
        return listCameraSizes;
    }

    public boolean getListApps() {
        return listApps;
    }

    public boolean getListAppCatalog() {
        return listAppCatalog;
    }

    private static Rect parseCrop(String crop) {
        // input format: "width:height:x:y"
        String[] tokens = crop.split(":");
        if (tokens.length != 4) {
            throw new IllegalArgumentException("Crop must contains 4 values separated by colons: \"" + crop + "\"");
        }
        int width = Integer.parseInt(tokens[0]);
        int height = Integer.parseInt(tokens[1]);
        if (width <= 0 || height <= 0) {
            throw new IllegalArgumentException("Invalid crop size: " + width + "x" + height);
        }
        int x = Integer.parseInt(tokens[2]);
        int y = Integer.parseInt(tokens[3]);
        if (x < 0 || y < 0) {
            throw new IllegalArgumentException("Invalid crop offset: " + x + ":" + y);
        }
        return new Rect(x, y, x + width, y + height);
    }

    private static Size parseSize(String size) {
        // input format: "<width>x<height>"
        String[] tokens = size.split("x");
        if (tokens.length != 2) {
            throw new IllegalArgumentException("Invalid size format (expected <width>x<height>): \"" + size + "\"");
        }
        int width = Integer.parseInt(tokens[0]);
        int height = Integer.parseInt(tokens[1]);
        if (width <= 0 || height <= 0) {
            throw new IllegalArgumentException("Invalid non-positive size dimension: \"" + size + "\"");
        }
        return new Size(width, height);
    }

    private static CameraAspectRatio parseCameraAspectRatio(String ar) {
        if ("sensor".equals(ar)) {
            return CameraAspectRatio.sensorAspectRatio();
        }

        String[] tokens = ar.split(":");
        if (tokens.length == 2) {
            int w = Integer.parseInt(tokens[0]);
            int h = Integer.parseInt(tokens[1]);
            return CameraAspectRatio.fromFraction(w, h);
        }

        float floatAr = Float.parseFloat(tokens[0]);
        return CameraAspectRatio.fromFloat(floatAr);
    }

    private static NewDisplay parseNewDisplay(String newDisplay) {
        // Possible inputs:
        //  - "" (empty string)
        //  - "<width>x<height>/<dpi>"
        //  - "<width>x<height>"
        //  - "/<dpi>"
        if (newDisplay.isEmpty()) {
            return new NewDisplay();
        }

        String[] tokens = newDisplay.split("/");

        Size size;
        if (!tokens[0].isEmpty()) {
            size = parseSize(tokens[0]);
        } else {
            size = null;
        }

        int dpi;
        if (tokens.length >= 2) {
            dpi = Integer.parseInt(tokens[1]);
            if (dpi <= 0) {
                throw new IllegalArgumentException("Invalid non-positive dpi: " + tokens[1]);
            }
        } else {
            dpi = 0;
        }

        return new NewDisplay(size, dpi);
    }

    private static Pair<Orientation.Lock, Orientation> parseCaptureOrientation(String value) {
        if (value.isEmpty()) {
            throw new IllegalArgumentException("Empty capture orientation string");
        }

        Orientation.Lock lock;
        if (value.charAt(0) == '@') {
            // Consume '@'
            value = value.substring(1);
            if (value.isEmpty()) {
                // Only '@': lock to the initial orientation (orientation is unused)
                return Pair.create(Orientation.Lock.LockedInitial, Orientation.Orient0);
            }
            lock = Orientation.Lock.LockedValue;
        } else {
            lock = Orientation.Lock.Unlocked;
        }

        return Pair.create(lock, Orientation.getByName(value));
    }

    private static float parseFloat(String key, String value) {
        try {
            return Float.parseFloat(value);
        } catch (NumberFormatException e) {
            throw new IllegalArgumentException("Invalid float value for " + key + ": \"" + value + "\"");
        }
    }

    private static int parseDisplayImePolicy(String value) {
        switch (value) {
            case "local":
                return WindowManager.DISPLAY_IME_POLICY_LOCAL;
            case "fallback":
                return WindowManager.DISPLAY_IME_POLICY_FALLBACK_DISPLAY;
            case "hide":
                return WindowManager.DISPLAY_IME_POLICY_HIDE;
            default:
                throw new IllegalArgumentException("Invalid display IME policy: " + value);
        }
    }
}
