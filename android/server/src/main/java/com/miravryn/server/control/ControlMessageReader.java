/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`control/ControlMessageReader.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.control;

import com.miravryn.server.model.Position;
import com.miravryn.server.util.Binary;

import java.io.BufferedInputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;

public class ControlMessageReader {

    public static final int MESSAGE_MAX_SIZE = 1 << 18;
    public static final int CLIPBOARD_TEXT_MAX_LENGTH = MESSAGE_MAX_SIZE - 14;
    public static final int INJECT_TEXT_MAX_LENGTH = 300;
    public static final int SCAN_FILE_PATH_MAX_LENGTH = 256;

    private final DataInputStream dis;

    public ControlMessageReader(InputStream rawInputStream) {
        dis = new DataInputStream(new BufferedInputStream(rawInputStream));
    }

    public ControlMessage read() throws IOException {
        int type = dis.readUnsignedByte();
        switch (type) {
            case ControlMessage.TYPE_INJECT_KEYCODE:
                return parseInjectKeycode();
            case ControlMessage.TYPE_INJECT_TEXT:
                return parseInjectText();
            case ControlMessage.TYPE_INJECT_TOUCH_EVENT:
                return parseInjectTouchEvent();
            case ControlMessage.TYPE_INJECT_SCROLL_EVENT:
                return parseInjectScrollEvent();
            case ControlMessage.TYPE_BACK_OR_SCREEN_ON:
                return parseBackOrScreenOnEvent();
            case ControlMessage.TYPE_GET_CLIPBOARD:
                return parseGetClipboard();
            case ControlMessage.TYPE_SET_CLIPBOARD:
                return parseSetClipboard();
            case ControlMessage.TYPE_SET_DISPLAY_POWER:
                return parseSetDisplayPower();
            case ControlMessage.TYPE_EXPAND_NOTIFICATION_PANEL:
            case ControlMessage.TYPE_EXPAND_SETTINGS_PANEL:
            case ControlMessage.TYPE_COLLAPSE_PANELS:
            case ControlMessage.TYPE_ROTATE_DEVICE:
            case ControlMessage.TYPE_OPEN_HARD_KEYBOARD_SETTINGS:
            case ControlMessage.TYPE_RESET_VIDEO:
            case ControlMessage.TYPE_CAMERA_ZOOM_IN:
            case ControlMessage.TYPE_CAMERA_ZOOM_OUT:
                return ControlMessage.createEmpty(type);
            case ControlMessage.TYPE_UHID_CREATE:
                return parseUhidCreate();
            case ControlMessage.TYPE_UHID_INPUT:
                return parseUhidInput();
            case ControlMessage.TYPE_UHID_DESTROY:
                return parseUhidDestroy();
            case ControlMessage.TYPE_START_APP:
                return parseStartApp();
            case ControlMessage.TYPE_CAMERA_SET_TORCH:
                return parseCameraSetTorch();
            case ControlMessage.TYPE_RESIZE_DISPLAY:
                return parseResizeDisplay();
            case ControlMessage.TYPE_SCAN_FILE:
                return parseScanFile();
            case ControlMessage.TYPE_SET_VOLUME:
            case ControlMessage.TYPE_SET_BRIGHTNESS:
                return ControlMessage.createLevel(type, Math.min(1000, dis.readUnsignedShort()));
            default:
                throw new ControlProtocolException("Unknown control event type: " + type);
        }
    }

    private int parseBufferLength(int sizeBytes, int maxAllowed) throws IOException {
        int value = 0;
        for (int i = 0; i < sizeBytes; ++i) {
            value = (value << 8) | dis.readUnsignedByte();
        }
        if (value < 0 || value > maxAllowed) {
            throw new ControlProtocolException("Control payload exceeds max length: " + value + " > " + maxAllowed);
        }
        return value;
    }

    private byte[] parseByteArray(int sizeBytes, int maxAllowed) throws IOException {
        int len = parseBufferLength(sizeBytes, maxAllowed);
        byte[] data = new byte[len];
        dis.readFully(data);
        return data;
    }

    private String parseString(int sizeBytes, int maxAllowed) throws IOException {
        return new String(parseByteArray(sizeBytes, maxAllowed), StandardCharsets.UTF_8);
    }

    private ControlMessage parseInjectKeycode() throws IOException {
        int action = dis.readUnsignedByte();
        int keycode = dis.readInt();
        int repeat = dis.readInt();
        int metaState = dis.readInt();
        return ControlMessage.createInjectKeycode(action, keycode, repeat, metaState);
    }

    private ControlMessage parseInjectText() throws IOException {
        String text = parseString(4, INJECT_TEXT_MAX_LENGTH);
        return ControlMessage.createInjectText(text);
    }

    private ControlMessage parseInjectTouchEvent() throws IOException {
        int action = dis.readUnsignedByte();
        long pointerId = dis.readLong();
        Position position = parsePosition();
        float pressure = Binary.u16FixedPointToFloat(dis.readShort());
        int actionButton = dis.readInt();
        int buttons = dis.readInt();
        return ControlMessage.createInjectTouchEvent(action, pointerId, position, pressure, actionButton, buttons);
    }

    private ControlMessage parseInjectScrollEvent() throws IOException {
        Position position = parsePosition();
        float hScroll = Binary.i16FixedPointToFloat(dis.readShort()) * 16;
        float vScroll = Binary.i16FixedPointToFloat(dis.readShort()) * 16;
        int buttons = dis.readInt();
        return ControlMessage.createInjectScrollEvent(position, hScroll, vScroll, buttons);
    }

    private ControlMessage parseBackOrScreenOnEvent() throws IOException {
        int action = dis.readUnsignedByte();
        return ControlMessage.createBackOrScreenOn(action);
    }

    private ControlMessage parseGetClipboard() throws IOException {
        int copyKey = dis.readUnsignedByte();
        return ControlMessage.createGetClipboard(copyKey);
    }

    private ControlMessage parseSetClipboard() throws IOException {
        long sequence = dis.readLong();
        boolean paste = dis.readByte() != 0;
        String text = parseString(4, CLIPBOARD_TEXT_MAX_LENGTH);
        return ControlMessage.createSetClipboard(sequence, text, paste);
    }

    private ControlMessage parseSetDisplayPower() throws IOException {
        boolean on = dis.readBoolean();
        return ControlMessage.createSetDisplayPower(on);
    }

    private ControlMessage parseUhidCreate() throws IOException {
        int id = dis.readUnsignedShort();
        int vendorId = dis.readUnsignedShort();
        int productId = dis.readUnsignedShort();
        String name = parseString(1, 127);
        byte[] data = parseByteArray(2, MESSAGE_MAX_SIZE - 8);
        return ControlMessage.createUhidCreate(id, vendorId, productId, name, data);
    }

    private ControlMessage parseUhidInput() throws IOException {
        int id = dis.readUnsignedShort();
        byte[] data = parseByteArray(2, 15);
        return ControlMessage.createUhidInput(id, data);
    }

    private ControlMessage parseUhidDestroy() throws IOException {
        int id = dis.readUnsignedShort();
        return ControlMessage.createUhidDestroy(id);
    }

    private ControlMessage parseStartApp() throws IOException {
        String name = parseString(1, 255);
        return ControlMessage.createStartApp(name);
    }

    private ControlMessage parseCameraSetTorch() throws IOException {
        boolean on = dis.readBoolean();
        return ControlMessage.createCameraSetTorch(on);
    }

    private ControlMessage parseResizeDisplay() throws IOException {
        int width = dis.readUnsignedShort();
        int height = dis.readUnsignedShort();
        return ControlMessage.createResizeDisplay(width, height);
    }

    private ControlMessage parseScanFile() throws IOException {
        String path = parseString(4, SCAN_FILE_PATH_MAX_LENGTH);
        return ControlMessage.createScanFile(path);
    }

    private Position parsePosition() throws IOException {
        int x = dis.readInt();
        int y = dis.readInt();
        int screenWidth = dis.readUnsignedShort();
        int screenHeight = dis.readUnsignedShort();
        return new Position(x, y, screenWidth, screenHeight);
    }
}
