/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`device/DesktopConnection.java`) for Miravryn Phase 04 under Apache-2.0.
 */
package com.miravryn.server;

import com.miravryn.server.control.ControlChannel;

import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.net.LocalSocketAddress;

import java.io.Closeable;
import java.io.FileDescriptor;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;

public final class BootstrapTunnel implements Closeable {

    private static final int DEVICE_NAME_FIELD_LENGTH = 64;
    private static final String SOCKET_NAME_PREFIX = "scrcpy";

    private final LocalSocket videoSocket;
    private final LocalSocket audioSocket;
    private final LocalSocket controlSocket;
    private final ControlChannel controlChannel;

    private BootstrapTunnel(LocalSocket videoSocket, LocalSocket audioSocket, LocalSocket controlSocket) throws IOException {
        this.videoSocket = videoSocket;
        this.audioSocket = audioSocket;
        this.controlSocket = controlSocket;
        this.controlChannel = controlSocket != null ? new ControlChannel(controlSocket) : null;
    }

    public static String getSocketName(int scid) {
        if (scid == -1) {
            return SOCKET_NAME_PREFIX;
        }
        return SOCKET_NAME_PREFIX + String.format("_%08x", scid);
    }

    public static BootstrapTunnel open(int scid, boolean tunnelForward, boolean sendDummyByte) throws IOException {
        return open(scid, tunnelForward, true, false, sendDummyByte);
    }

    public static BootstrapTunnel open(int scid, boolean tunnelForward, boolean video, boolean control, boolean sendDummyByte)
            throws IOException {
        return open(scid, tunnelForward, video, false, control, sendDummyByte);
    }

    public static BootstrapTunnel open(int scid, boolean tunnelForward, boolean video, boolean audio, boolean control, boolean sendDummyByte)
            throws IOException {
        String socketName = getSocketName(scid);
        LocalSocket videoSock = null;
        LocalSocket audioSock = null;
        LocalSocket controlSock = null;
        try {
            if (tunnelForward) {
                try (LocalServerSocket serverSocket = new LocalServerSocket(socketName)) {
                    if (video) {
                        videoSock = serverSocket.accept();
                        if (sendDummyByte) {
                            videoSock.getOutputStream().write(0);
                            videoSock.getOutputStream().flush();
                            sendDummyByte = false;
                        }
                    }
                    if (audio) {
                        audioSock = serverSocket.accept();
                        if (sendDummyByte) {
                            audioSock.getOutputStream().write(0);
                            audioSock.getOutputStream().flush();
                            sendDummyByte = false;
                        }
                    }
                    if (control) {
                        controlSock = serverSocket.accept();
                        if (sendDummyByte) {
                            controlSock.getOutputStream().write(0);
                            controlSock.getOutputStream().flush();
                        }
                    }
                }
            } else {
                if (video) {
                    videoSock = connect(socketName);
                }
                if (audio) {
                    audioSock = connect(socketName);
                }
                if (control) {
                    controlSock = connect(socketName);
                }
            }
        } catch (IOException | RuntimeException e) {
            if (videoSock != null) {
                videoSock.close();
            }
            if (audioSock != null) {
                audioSock.close();
            }
            if (controlSock != null) {
                controlSock.close();
            }
            throw e;
        }
        return new BootstrapTunnel(videoSock, audioSock, controlSock);
    }

    private static LocalSocket connect(String abstractName) throws IOException {
        LocalSocket sock = new LocalSocket();
        sock.connect(new LocalSocketAddress(abstractName));
        return sock;
    }

    static byte[] encodeDeviceMeta(String deviceName) {
        byte[] buffer = new byte[DEVICE_NAME_FIELD_LENGTH];
        byte[] nameBytes = deviceName != null ? deviceName.getBytes(StandardCharsets.UTF_8) : new byte[0];
        int maxLen = DEVICE_NAME_FIELD_LENGTH - 1;
        int copyLen = nameBytes.length;
        if (copyLen > maxLen) {
            copyLen = maxLen;
            while (copyLen > 0 && (nameBytes[copyLen] & 0xC0) == 0x80) {
                --copyLen;
            }
        }
        System.arraycopy(nameBytes, 0, buffer, 0, copyLen);
        return buffer;
    }

    public void sendDeviceMeta(String deviceName) throws IOException {
        LocalSocket first = videoSocket != null ? videoSocket : (audioSocket != null ? audioSocket : controlSocket);
        if (first == null) {
            return;
        }
        byte[] buffer = encodeDeviceMeta(deviceName);
        OutputStream out = first.getOutputStream();
        out.write(buffer);
        out.flush();
    }

    public void awaitClientClose(int timeoutMs) {
        LocalSocket first = videoSocket != null ? videoSocket : (audioSocket != null ? audioSocket : controlSocket);
        if (first == null) {
            return;
        }
        try {
            first.setSoTimeout(timeoutMs);
            while (first.getInputStream().read() != -1) {
                // Drain until client shutdown triggers EOF
            }
        } catch (IOException ignored) {
        }
    }

    public FileDescriptor getFileDescriptor() {
        return videoSocket != null ? videoSocket.getFileDescriptor() : null;
    }

    public FileDescriptor getAudioFileDescriptor() {
        return audioSocket != null ? audioSocket.getFileDescriptor() : null;
    }

    public void finishAudio() {
        if (audioSocket != null) {
            try {
                audioSocket.shutdownOutput();
            } catch (IOException ignored) {
                // Already closed by the desktop or session teardown.
            }
        }
    }

    public ControlChannel getControlChannel() {
        return controlChannel;
    }

    public void shutdown() throws IOException {
        if (videoSocket != null) {
            videoSocket.shutdownInput();
            videoSocket.shutdownOutput();
        }
        finishAudio();
        if (controlSocket != null) {
            controlSocket.shutdownInput();
            controlSocket.shutdownOutput();
        }
    }

    @Override
    public void close() throws IOException {
        try {
            if (videoSocket != null) {
                videoSocket.close();
            }
        } finally {
            try {
                if (audioSocket != null) {
                    audioSocket.close();
                }
            } finally {
                if (controlSocket != null) {
                    controlSocket.close();
                }
            }
        }
    }
}
