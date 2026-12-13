/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`control/DeviceMessage.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.control;

public final class DeviceMessage {

    public static final int TYPE_CLIPBOARD = 0;
    public static final int TYPE_ACK_CLIPBOARD = 1;
    public static final int TYPE_UHID_OUTPUT = 2;
    /** Miravryn extension: media volume, per mille (0..1000). */
    public static final int TYPE_VOLUME = 3;
    /** Miravryn extension: screen brightness, per mille (0..1000). */
    public static final int TYPE_BRIGHTNESS = 4;

    private int type;
    private String text;
    private long sequence;
    private int id;
    private byte[] data;
    private int permille;

    private DeviceMessage() {
    }

    public static DeviceMessage createClipboard(String text) {
        DeviceMessage msg = new DeviceMessage();
        msg.type = TYPE_CLIPBOARD;
        msg.text = text;
        return msg;
    }

    public static DeviceMessage createAckClipboard(long sequence) {
        DeviceMessage msg = new DeviceMessage();
        msg.type = TYPE_ACK_CLIPBOARD;
        msg.sequence = sequence;
        return msg;
    }

    public static DeviceMessage createUhidOutput(int id, byte[] data) {
        DeviceMessage msg = new DeviceMessage();
        msg.type = TYPE_UHID_OUTPUT;
        msg.id = id;
        msg.data = data;
        return msg;
    }

    public static DeviceMessage createVolume(int permille) {
        DeviceMessage msg = new DeviceMessage();
        msg.type = TYPE_VOLUME;
        msg.permille = permille;
        return msg;
    }

    public static DeviceMessage createBrightness(int permille) {
        DeviceMessage msg = new DeviceMessage();
        msg.type = TYPE_BRIGHTNESS;
        msg.permille = permille;
        return msg;
    }

    public int getPermille() {
        return permille;
    }

    public int getType() {
        return type;
    }

    public String getText() {
        return text;
    }

    public long getSequence() {
        return sequence;
    }

    public int getId() {
        return id;
    }

    public byte[] getData() {
        return data;
    }
}
