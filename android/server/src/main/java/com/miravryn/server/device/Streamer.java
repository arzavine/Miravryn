/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`device/Streamer.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.device;

import com.miravryn.server.AudioCodec;
import com.miravryn.server.model.Codec;
import com.miravryn.server.util.IO;

import android.media.MediaCodec;

import java.io.FileDescriptor;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;

public final class Streamer {

    private static final long PACKET_FLAG_SESSION = 1L << 63;
    private static final long PACKET_FLAG_CONFIG = 1L << 62;
    private static final long PACKET_FLAG_KEY_FRAME = 1L << 61;

    private final FileDescriptor fd;
    private final Codec codec;
    private final boolean sendStreamMeta;
    private final boolean sendFrameMeta;

    private final ByteBuffer headerBuffer = ByteBuffer.allocate(12);

    public Streamer(FileDescriptor fd, Codec codec, boolean sendStreamMeta, boolean sendFrameMeta) {
        this.fd = fd;
        this.codec = codec;
        this.sendStreamMeta = sendStreamMeta;
        this.sendFrameMeta = sendFrameMeta;
    }

    public Codec getCodec() {
        return codec;
    }

    public void writeVideoHeader() throws IOException {
        writeCodecHeader();
    }

    public void writeCodecHeader() throws IOException {
        if (sendStreamMeta) {
            ByteBuffer buffer = ByteBuffer.allocate(4);
            buffer.putInt(codec.getId());
            buffer.flip();
            IO.writeFully(fd, buffer);
        }
    }

    public void writeDisableStream(boolean error) throws IOException {
        byte[] code = new byte[4];
        if (error) {
            code[3] = 1;
        }
        IO.writeFully(fd, code, 0, code.length);
    }

    public void writeSessionMeta(int width, int height, boolean isClientResize) throws IOException {
        if (sendStreamMeta) {
            headerBuffer.clear();
            int flags = (int) (PACKET_FLAG_SESSION >> 32);
            if (isClientResize) {
                flags |= 1;
            }
            headerBuffer.putInt(flags);
            headerBuffer.putInt(width);
            headerBuffer.putInt(height);
            headerBuffer.flip();
            IO.writeFully(fd, headerBuffer);
        }
    }

    public void writePacket(ByteBuffer codecBuffer, MediaCodec.BufferInfo bufferInfo) throws IOException {
        long pts = bufferInfo.presentationTimeUs;
        boolean config = (bufferInfo.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0;
        boolean keyFrame = (bufferInfo.flags & MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0;
        if (config && codec == AudioCodec.OPUS) {
            codecBuffer = audioConfig(codecBuffer, "AOPUSHDR", true);
        } else if (config && codec == AudioCodec.FLAC) {
            codecBuffer = audioConfig(codecBuffer, "fLaC", false);
        }
        if (sendFrameMeta) {
            writeFrameMeta(codecBuffer.remaining(), pts, config, keyFrame);
        }
        IO.writeFully(fd, codecBuffer);
    }

    // MediaCodec wraps OpusHead in a native-endian section and FLAC STREAMINFO in a metadata block.
    private static ByteBuffer audioConfig(ByteBuffer source, String marker, boolean opus) throws IOException {
        ByteBuffer data = source.duplicate().order(opus ? ByteOrder.nativeOrder() : ByteOrder.BIG_ENDIAN);
        byte[] prefix = marker.getBytes(StandardCharsets.US_ASCII);
        if (data.remaining() < prefix.length + (opus ? 8 : 4)) {
            throw new IOException("Truncated " + marker + " codec configuration");
        }
        for (byte expected : prefix) {
            if (data.get() != expected) {
                throw new IOException("Missing " + marker + " codec configuration marker");
            }
        }
        long size = opus ? data.getLong() : data.getInt() & 0x00ff_ffff;
        if (size <= 0 || size > data.remaining()) {
            throw new IOException("Invalid " + marker + " codec configuration length");
        }
        data.limit(data.position() + (int) size);
        return data;
    }

    private void writeFrameMeta(int packetSize, long pts, boolean config, boolean keyFrame) throws IOException {
        headerBuffer.clear();
        long ptsAndFlags;
        if (config) {
            ptsAndFlags = PACKET_FLAG_CONFIG;
        } else {
            ptsAndFlags = pts;
            if (keyFrame) {
                ptsAndFlags |= PACKET_FLAG_KEY_FRAME;
            }
        }
        headerBuffer.putLong(ptsAndFlags);
        headerBuffer.putInt(packetSize);
        headerBuffer.flip();
        IO.writeFully(fd, headerBuffer);
    }
}
