/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`util/SettingsException.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.util;

public class SettingsException extends Exception {
    public SettingsException(String table, String mode, String key, String value, Throwable cause) {
        super("Command " + mode + " on table \"" + table + "\" key \"" + key + "\""
                + (value != null ? " value \"" + value + "\"" : "") + " failed", cause);
    }
}
