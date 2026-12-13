/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`util/StringUtils.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.util;

public final class StringUtils {
    private StringUtils() {
    }

    public static int getUtf8TruncationIndex(byte[] utf8, int maxLength) {
        int len = utf8.length;
        if (len <= maxLength) {
            return len;
        }
        len = maxLength;
        while ((utf8[len] & 0x80) != 0 && (utf8[len] & 0xC0) != 0xC0) {
            --len;
        }
        return len;
    }
}
