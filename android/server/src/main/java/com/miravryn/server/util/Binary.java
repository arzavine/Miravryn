/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`util/Binary.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.util;

public final class Binary {
    private Binary() {
    }

    public static int toUnsigned(short value) {
        return value & 0xffff;
    }

    public static int toUnsigned(byte value) {
        return value & 0xff;
    }

    public static float u16FixedPointToFloat(short value) {
        int unsignedShort = Binary.toUnsigned(value);
        return unsignedShort == 0xffff ? 1f : (unsignedShort / 0x1p16f);
    }

    public static float i16FixedPointToFloat(short value) {
        return value == 0x7fff ? 1f : (value / 0x1p15f);
    }
}
