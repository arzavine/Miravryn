/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`audio/AudioRecordReader.java`) under Apache-2.0.
 */
package com.miravryn.server.audio;

import com.miravryn.server.AndroidVersions;

import android.annotation.TargetApi;
import android.media.AudioRecord;
import android.media.AudioTimestamp;
import android.media.MediaCodec;

import java.nio.ByteBuffer;

public class AudioRecordReader {

    private final AudioRecord recorder;

    private final AudioTimestamp timestamp = new AudioTimestamp();
    private long samplesRead;
    private long nextPts = -1;

    public AudioRecordReader(AudioRecord recorder) {
        this.recorder = recorder;
    }

    @TargetApi(AndroidVersions.API_24_ANDROID_7_0)
    public int read(ByteBuffer outDirectBuffer, MediaCodec.BufferInfo outBufferInfo) {
        int r = recorder.read(outDirectBuffer, Math.min(outDirectBuffer.capacity(), AudioConfig.MAX_READ_SIZE), AudioRecord.READ_NON_BLOCKING);
        if (r <= 0) {
            return r;
        }

        long pts = nextPts;
        long frames = r / (AudioConfig.BYTES_PER_SAMPLE * AudioConfig.CHANNELS);
        int status = recorder.getTimestamp(timestamp, AudioTimestamp.TIMEBASE_MONOTONIC);
        if (status == AudioRecord.SUCCESS) {
            long samplePts = timestamp.nanoTime / 1000
                    + (samplesRead - timestamp.framePosition) * 1000000L / AudioConfig.SAMPLE_RATE;
            if (pts < 0 || samplePts > pts + 100_000) {
                pts = samplePts;
            }
        }
        long durationUs = frames * 1000000L / AudioConfig.SAMPLE_RATE;
        if (pts < 0) {
            pts = System.nanoTime() / 1000 - durationUs;
        }
        samplesRead += frames;
        nextPts = pts + durationUs;

        outBufferInfo.set(0, r, pts, 0);
        return r;
    }
}
