/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`video/SurfaceEncoder.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.video;

import com.miravryn.server.AndroidVersions;
import com.miravryn.server.Options;
import com.miravryn.server.device.Streamer;
import com.miravryn.server.model.Codec;
import com.miravryn.server.model.CodecOption;
import com.miravryn.server.model.ConfigurationException;
import com.miravryn.server.model.Size;
import com.miravryn.server.util.CapabilityEnumerator;
import com.miravryn.server.util.CodecUtils;
import com.miravryn.server.util.IO;
import com.miravryn.server.util.Ln;

import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.os.Build;
import android.os.SystemClock;
import android.view.Surface;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

public class SurfaceEncoder {

    private static final int DEFAULT_I_FRAME_INTERVAL = 10;
    private static final int REPEAT_FRAME_DELAY_US = 100_000;
    private static final String KEY_MAX_FPS_TO_ENCODER = "max-fps-to-encoder";

    private static final int[] MAX_SIZE_FALLBACK = {2560, 1920, 1600, 1280, 1024, 800};
    private static final int MAX_CONSECUTIVE_ERRORS = 3;

    private final SurfaceCapture capture;
    private final Streamer streamer;
    private final String encoderName;
    private final List<CodecOption> codecOptions;
    private final int videoBitRate;
    private final int maxSize;
    private final float maxFps;
    private final boolean downsizeOnError;
    private final int minSizeAlignment;
    private final boolean ignoreVideoEncoderConstraints;

    private boolean firstFrameSent;
    private int consecutiveErrors;

    private final AtomicBoolean stopped = new AtomicBoolean();
    private final CaptureControl captureControl = new CaptureControl();
    private VideoConstraints videoConstraints;

    public SurfaceEncoder(SurfaceCapture capture, Streamer streamer, Options options) {
        this.capture = capture;
        this.streamer = streamer;
        this.videoBitRate = options.getVideoBitRate();
        this.maxSize = options.getMaxSize();
        this.maxFps = options.getMaxFps();
        this.codecOptions = options.getVideoCodecOptions();
        this.encoderName = options.getVideoEncoder();
        this.downsizeOnError = options.getDownsizeOnError();
        this.minSizeAlignment = options.getMinSizeAlignment();
        this.ignoreVideoEncoderConstraints = options.getIgnoreVideoEncoderConstraints();
    }

    public void stop() {
        stopped.set(true);
        captureControl.reset(CaptureControl.RESET_REASON_TERMINATED);
    }

    public CaptureControl getCaptureControl() {
        return captureControl;
    }

    public void run() throws IOException, ConfigurationException {
        boolean headerWritten = false;
        Codec codec = streamer.getCodec();
        MediaCodec mediaCodec;
        MediaFormat format;
        MediaCodecInfo.VideoCapabilities caps;
        try {
            mediaCodec = createMediaCodec(codec, encoderName);
            format = createFormat(codec.getMimeType(), videoBitRate, maxFps, codecOptions);

            int alignment;
            if (ignoreVideoEncoderConstraints) {
                caps = null;
                alignment = 1;
            } else {
                caps = mediaCodec.getCodecInfo().getCapabilitiesForType(codec.getMimeType()).getVideoCapabilities();
                if (caps == null) {
                    alignment = 1;
                } else {
                    alignment = Math.max(caps.getWidthAlignment(), caps.getHeightAlignment());
                }
                Ln.d("Video codec size alignment requirement: " + alignment + "px");
            }
            if (alignment < minSizeAlignment) {
                alignment = minSizeAlignment;
                Ln.d("Actual video size alignment: " + alignment + "px");
            }

            videoConstraints = new VideoConstraints(maxSize, alignment, null);
            capture.init(captureControl, videoConstraints);
        } catch (ConfigurationException | IOException | IllegalArgumentException | IllegalStateException e) {
            streamer.writeDisableStream(true);
            throw e;
        }

        try {
            boolean alive;
            streamer.writeVideoHeader();
            headerWritten = true;

            int retainedResetReasons = 0;

            do {
                int resetReasons = captureControl.consumeReset();
                if ((resetReasons & CaptureControl.RESET_REASON_TERMINATED) != 0) {
                    break;
                }
                if (retainedResetReasons != 0) {
                    resetReasons |= retainedResetReasons;
                    retainedResetReasons = 0;
                }

                capture.prepare();
                Size size = capture.getSize();

                format.setInteger(MediaFormat.KEY_WIDTH, size.getWidth());
                format.setInteger(MediaFormat.KEY_HEIGHT, size.getHeight());

                Surface surface = null;
                boolean mediaCodecStarted = false;
                boolean captureStarted = false;
                try {
                    mediaCodec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                    surface = mediaCodec.createInputSurface();

                    capture.start(surface);
                    captureStarted = true;

                    mediaCodec.start();
                    mediaCodecStarted = true;

                    captureControl.setRunningMediaCodec(mediaCodec);

                    if (stopped.get()) {
                        alive = false;
                    } else {
                        if (!captureControl.isResetRequested()) {
                            boolean clientResized = (resetReasons & CaptureControl.RESET_REASON_CLIENT_RESIZED) != 0
                                    && (resetReasons & CaptureControl.RESET_REASON_DISPLAY_PROPERTIES_CHANGED) == 0;
                            streamer.writeSessionMeta(size.getWidth(), size.getHeight(), clientResized);
                            encode(mediaCodec, streamer);
                        }
                        alive = !stopped.get() && !capture.isClosed();
                    }
                } catch (IllegalStateException | IllegalArgumentException | IOException e) {
                    if (IO.isBrokenPipe(e)) {
                        throw e;
                    }
                    Ln.e("Capture/encoding error: " + e.getClass().getName() + ": " + e.getMessage());
                    if (!prepareRetry(caps, size)) {
                        throw e;
                    }
                    retainedResetReasons = resetReasons;
                    alive = true;
                } finally {
                    captureControl.setRunningMediaCodec(null);
                    if (captureStarted) {
                        capture.stop();
                    }
                    if (mediaCodecStarted) {
                        try {
                            mediaCodec.stop();
                        } catch (IllegalStateException ignored) {
                        }
                    }
                    mediaCodec.reset();
                    if (surface != null) {
                        surface.release();
                    }
                }
            } while (alive);
        } catch (ConfigurationException e) {
            if (!headerWritten) {
                streamer.writeDisableStream(true);
            }
            throw e;
        } finally {
            mediaCodec.release();
            capture.release();
        }
    }

    private boolean prepareRetry(MediaCodecInfo.VideoCapabilities caps, Size currentSize) {
        if (firstFrameSent) {
            ++consecutiveErrors;
            if (consecutiveErrors < MAX_CONSECUTIVE_ERRORS) {
                SystemClock.sleep(50);
                return true;
            }
        }

        if (!downsizeOnError) {
            return false;
        }

        if (caps != null && videoConstraints.getEncoderCapabilities() == null) {
            Ln.i("Applying video encoder constraints");
            videoConstraints = videoConstraints.withCapabilities(caps);
            if (capture.applyNewVideoConstraints(videoConstraints)) {
                return true;
            }
        }

        if (consecutiveErrors >= MAX_CONSECUTIVE_ERRORS) {
            return false;
        }

        int newMaxSize = chooseMaxSizeFallback(currentSize);
        if (newMaxSize == 0) {
            return false;
        }

        if (!capture.applyNewVideoConstraints(videoConstraints.withMaxSize(newMaxSize))) {
            return false;
        }

        Ln.i("Retrying with -m" + newMaxSize + "...");
        return true;
    }

    private static int chooseMaxSizeFallback(Size failedSize) {
        int currentMaxSize = failedSize.getMax();
        for (int value : MAX_SIZE_FALLBACK) {
            if (value < currentMaxSize) {
                return value;
            }
        }
        return 0;
    }

    private void encode(MediaCodec codec, Streamer streamer) throws IOException {
        MediaCodec.BufferInfo bufferInfo = new MediaCodec.BufferInfo();
        boolean eos;
        do {
            int outputBufferId = codec.dequeueOutputBuffer(bufferInfo, -1);
            try {
                eos = (bufferInfo.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
                if (outputBufferId >= 0 && bufferInfo.size > 0) {
                    boolean isConfig = (bufferInfo.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0;
                    if (!isConfig) {
                        firstFrameSent = true;
                        consecutiveErrors = 0;
                    }
                    ByteBuffer codecBuffer = codec.getOutputBuffer(outputBufferId);
                    if (codecBuffer != null) {
                        streamer.writePacket(codecBuffer, bufferInfo);
                    }
                }
            } finally {
                if (outputBufferId >= 0) {
                    codec.releaseOutputBuffer(outputBufferId, false);
                }
            }
        } while (!eos);
    }

    private static MediaCodec createMediaCodec(Codec codec, String encoderName) throws IOException, ConfigurationException {
        if (encoderName != null) {
            Ln.d("Creating encoder by name: '" + encoderName + "'");
            try {
                MediaCodec mediaCodec = MediaCodec.createByCodecName(encoderName);
                String[] supportedTypes = mediaCodec.getCodecInfo().getSupportedTypes();
                if (!Arrays.asList(supportedTypes).contains(codec.getMimeType())) {
                    mediaCodec.release();
                    Ln.e("Video encoder type for \"" + encoderName + "\" does not match codec type (" + codec.getMimeType() + ")");
                    throw new ConfigurationException("Incorrect encoder type: " + encoderName);
                }
                return mediaCodec;
            } catch (IllegalArgumentException e) {
                Ln.e("Video encoder '" + encoderName + "' for " + codec.getName() + " not found\n" + CapabilityEnumerator.buildVideoEncoderListMessage());
                throw new ConfigurationException("Unknown encoder: " + encoderName);
            } catch (IOException e) {
                Ln.e("Could not create video encoder '" + encoderName + "' for " + codec.getName() + "\n" + CapabilityEnumerator.buildVideoEncoderListMessage());
                throw e;
            }
        }

        try {
            MediaCodec mediaCodec = MediaCodec.createEncoderByType(codec.getMimeType());
            Ln.d("Using video encoder: '" + mediaCodec.getName() + "'");
            return mediaCodec;
        } catch (IOException | IllegalArgumentException e) {
            Ln.e("Could not create default video encoder for " + codec.getName() + "\n" + CapabilityEnumerator.buildVideoEncoderListMessage());
            throw new ConfigurationException("No video encoder available for " + codec.getName());
        }
    }

    private static MediaFormat createFormat(String videoMimeType, int bitRate, float maxFps, List<CodecOption> codecOptions) {
        MediaFormat format = new MediaFormat();
        format.setString(MediaFormat.KEY_MIME, videoMimeType);
        format.setInteger(MediaFormat.KEY_BIT_RATE, bitRate);
        format.setInteger(MediaFormat.KEY_FRAME_RATE, 60);
        format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        if (Build.VERSION.SDK_INT >= AndroidVersions.API_24_ANDROID_7_0) {
            format.setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED);
        }
        format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, DEFAULT_I_FRAME_INTERVAL);
        format.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, REPEAT_FRAME_DELAY_US);
        if (Build.VERSION.SDK_INT >= AndroidVersions.API_23_ANDROID_6_0) {
            format.setInteger(MediaFormat.KEY_PRIORITY, 0);
        }
        if (Build.VERSION.SDK_INT >= AndroidVersions.API_26_ANDROID_8_0) {
            format.setInteger(MediaFormat.KEY_LATENCY, 1);
        }
        if (maxFps > 0) {
            format.setFloat(KEY_MAX_FPS_TO_ENCODER, maxFps);
        }

        if (codecOptions != null) {
            for (CodecOption option : codecOptions) {
                CodecUtils.setCodecOption(format, option.getKey(), option.getValue());
                Ln.d("Video codec option set: " + option.getKey() + " = " + option.getValue());
            }
        }

        return format;
    }
}
