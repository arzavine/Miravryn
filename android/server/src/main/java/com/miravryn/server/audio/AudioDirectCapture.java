/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (audio/AudioDirectCapture.java) under Apache-2.0.
 */
package com.miravryn.server.audio;

import com.miravryn.server.AndroidVersions;
import com.miravryn.server.FakeContext;
import com.miravryn.server.util.Ln;

import android.annotation.SuppressLint;
import android.media.AudioRecord;
import android.media.MediaCodec;
import android.os.Build;
import java.nio.ByteBuffer;

public final class AudioDirectCapture implements AudioCapture {

    private final AudioSource source;
    private AudioRecord recorder;
    private AudioRecordReader reader;

    public AudioDirectCapture(AudioSource source) {
        this.source = source;
    }

    @Override
    public void checkCompatibility() throws AudioCaptureException {
        if (Build.VERSION.SDK_INT < AndroidVersions.API_30_ANDROID_11) {
            Ln.w("Audio capture requires Android 11 or later");
            throw new AudioCaptureException();
        }
    }

    @Override
    @SuppressLint({"MissingPermission", "WrongConstant"})
    public void start() {
        AudioRecord.Builder builder = new AudioRecord.Builder()
                .setAudioSource(source.getDirectAudioSource())
                .setAudioFormat(AudioConfig.createAudioFormat());
        if (Build.VERSION.SDK_INT >= AndroidVersions.API_31_ANDROID_12) {
            builder.setContext(FakeContext.get());
        }
        int minBufferSize = AudioRecord.getMinBufferSize(AudioConfig.SAMPLE_RATE, AudioConfig.CHANNEL_CONFIG, AudioConfig.ENCODING);
        if (minBufferSize > 0) {
            builder.setBufferSizeInBytes(8 * minBufferSize);
        }
        recorder = builder.build();
        recorder.startRecording();
        if (recorder.getRecordingState() != AudioRecord.RECORDSTATE_RECORDING) {
            throw new IllegalStateException("Android did not authorize the selected source");
        }
        reader = new AudioRecordReader(recorder);
    }

    @Override
    public void stop() {
        if (recorder != null) {
            recorder.release();
        }
    }

    @Override
    public int read(ByteBuffer buffer, MediaCodec.BufferInfo info) {
        return reader.read(buffer, info);
    }
}
