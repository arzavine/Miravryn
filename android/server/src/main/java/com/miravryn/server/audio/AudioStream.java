/*
 * Copyright (C) 2026 Miravryn Contributors
 * MediaCodec configuration and timestamp handling adapted from scrcpy 5.0.1
 * (audio/AudioEncoder.java), Copyright (C) 2018 Genymobile and
 * Copyright (C) 2018-2026 Romain Vimont, Apache-2.0.
 */
package com.miravryn.server.audio;

import com.miravryn.server.AsyncProcessor;
import com.miravryn.server.AudioCodec;
import com.miravryn.server.Options;
import com.miravryn.server.device.Streamer;
import com.miravryn.server.model.CodecOption;
import com.miravryn.server.util.CodecUtils;
import com.miravryn.server.util.IO;
import com.miravryn.server.util.Ln;

import android.media.MediaCodec;
import android.media.MediaFormat;
import java.io.IOException;
import java.nio.ByteBuffer;

public final class AudioStream implements AsyncProcessor {

    private final Options options;
    private final Streamer streamer;
    private final AudioCapture capture;
    private Thread thread;

    public AudioStream(Options options, Streamer streamer) {
        this.options = options;
        this.streamer = streamer;
        AudioSource source = options.getAudioSource();
        capture = source.isDirect() ? new AudioDirectCapture(source) : new AudioPlaybackCapture(options.getAudioDup());
    }

    @Override
    public void start(TerminationListener listener) {
        thread = new Thread(() -> {
            boolean fatal = false;
            try {
                run();
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            } catch (IOException | RuntimeException e) {
                if (!IO.isBrokenPipe(e) && !Thread.currentThread().isInterrupted()) {
                    Ln.e("Audio stream stopped: " + e.getMessage());
                    fatal = true;
                }
            } finally {
                listener.onTerminated(fatal);
            }
        }, "miravryn-audio");
        thread.start();
    }

    private void run() throws IOException, InterruptedException {
        MediaCodec codec = null;
        boolean started = false;
        try {
            try {
                capture.checkCompatibility();
                capture.start();
            } catch (AudioCaptureException | RuntimeException e) {
                Ln.w("Android audio capture unavailable: " + e);
                streamer.writeDisableStream(false);
                return;
            }
            if (options.getAudioCodec() == AudioCodec.RAW) {
                streamer.writeCodecHeader();
                raw();
                return;
            }
            try {
                codec = createEncoder();
                codec.start();
                started = true;
            } catch (IOException | RuntimeException e) {
                Ln.e("Could not start " + options.getAudioCodec().getName() + " audio encoder: " + e);
                boolean explicit = options.getAudioEncoder() != null || options.getAudioCodecOptions() != null;
                streamer.writeDisableStream(explicit);
                return;
            }
            streamer.writeCodecHeader();
            encode(codec);
        } finally {
            try {
                if (codec != null) {
                    try {
                        if (started) {
                            codec.stop();
                        }
                    } finally {
                        codec.release();
                    }
                }
            } finally {
                capture.stop();
            }
        }
    }

    private MediaCodec createEncoder() throws IOException {
        String mime = options.getAudioCodec().getMimeType();
        String name = options.getAudioEncoder();
        MediaCodec codec = name == null ? MediaCodec.createEncoderByType(mime) : MediaCodec.createByCodecName(name);
        boolean configured = false;
        try {
            if (!codec.getCodecInfo().isEncoder()) {
                throw new IllegalArgumentException("Selected codec is not an encoder");
            }
            codec.getCodecInfo().getCapabilitiesForType(mime);
            MediaFormat format = MediaFormat.createAudioFormat(mime, AudioConfig.SAMPLE_RATE, AudioConfig.CHANNELS);
            if (options.getAudioCodec() != AudioCodec.FLAC) {
                format.setInteger(MediaFormat.KEY_BIT_RATE, options.getAudioBitRate());
            }
            if (options.getAudioCodecOptions() != null) {
                for (CodecOption option : options.getAudioCodecOptions()) {
                    CodecUtils.setCodecOption(format, option.getKey(), option.getValue());
                }
            }
            codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
            configured = true;
            Ln.i("Audio encoder: " + codec.getName());
            return codec;
        } finally {
            if (!configured) {
                codec.release();
            }
        }
    }

    private void raw() throws IOException, InterruptedException {
        ByteBuffer samples = ByteBuffer.allocateDirect(AudioConfig.MAX_READ_SIZE);
        MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        while (!Thread.currentThread().isInterrupted()) {
            samples.clear();
            int length = capture.read(samples, info);
            if (length < 0) {
                throw new IOException("AudioRecord read error " + length);
            }
            if (length == 0) {
                Thread.sleep(2);
                continue;
            }
            samples.limit(length);
            streamer.writePacket(samples, info);
        }
    }

    private void encode(MediaCodec codec) throws IOException, InterruptedException {
        String name = codec.getCanonicalName();
        boolean reconstructPts = "c2.android.opus.encoder".equals(name) || "c2.android.flac.encoder".equals(name);
        MediaCodec.BufferInfo input = new MediaCodec.BufferInfo();
        MediaCodec.BufferInfo output = new MediaCodec.BufferInfo();
        long firstCapturePts = -1;
        long firstCodecPts = Long.MIN_VALUE;
        int inputIndex = -1;
        boolean ending = false;
        while (!Thread.currentThread().isInterrupted()) {
            if (!ending && inputIndex < 0) {
                inputIndex = codec.dequeueInputBuffer(0);
            }
            if (inputIndex >= 0) {
                ByteBuffer pcm = codec.getInputBuffer(inputIndex);
                int length = capture.read(pcm, input);
                if (length < 0) {
                    // Drain the encoded prefix before reporting an unexpected capture EOF.
                    codec.queueInputBuffer(inputIndex, 0, 0, System.nanoTime() / 1000, MediaCodec.BUFFER_FLAG_END_OF_STREAM);
                    inputIndex = -1;
                    ending = true;
                } else if (length > 0) {
                    if (firstCapturePts < 0) {
                        firstCapturePts = input.presentationTimeUs;
                    }
                    codec.queueInputBuffer(inputIndex, 0, length, input.presentationTimeUs, 0);
                    inputIndex = -1;
                }
            }
            int index = codec.dequeueOutputBuffer(output, 2_000);
            if (index < 0) {
                continue;
            }
            try {
                if (output.size > 0) {
                    if (reconstructPts && (output.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                        long codecPts = output.presentationTimeUs;
                        if (firstCodecPts == Long.MIN_VALUE) {
                            firstCodecPts = codecPts;
                        }
                        // Anchor the encoder's sample clock to the first captured sample
                        // in Android monotonic time, independently of socket write timing.
                        output.presentationTimeUs = firstCapturePts + codecPts - firstCodecPts;
                    }
                    ByteBuffer encoded = codec.getOutputBuffer(index);
                    encoded.limit(output.offset + output.size);
                    encoded.position(output.offset);
                    streamer.writePacket(encoded, output);
                }
                if ((output.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) {
                    throw new IOException("Android audio capture ended");
                }
            } finally {
                codec.releaseOutputBuffer(index, false);
            }
        }
    }

    @Override
    public void stop() {
        if (thread != null) {
            thread.interrupt();
        }
    }

    @Override
    public void join() throws InterruptedException {
        if (thread != null) {
            thread.join();
        }
    }
}
