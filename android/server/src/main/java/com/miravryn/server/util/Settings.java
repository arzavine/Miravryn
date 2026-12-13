/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`util/Settings.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.util;

import com.miravryn.server.wrappers.ContentProvider;
import com.miravryn.server.wrappers.ServiceManager;

public final class Settings {

    public static final String TABLE_SYSTEM = ContentProvider.TABLE_SYSTEM;
    public static final String TABLE_SECURE = ContentProvider.TABLE_SECURE;
    public static final String TABLE_GLOBAL = ContentProvider.TABLE_GLOBAL;

    private Settings() {
    }

    public static String getValue(String table, String key) throws SettingsException {
        try (ContentProvider provider = ServiceManager.getActivityManager().createSettingsProvider()) {
            if (provider == null) {
                return null;
            }
            return provider.getValue(table, key);
        }
    }

    public static void putValue(String table, String key, String value) throws SettingsException {
        try (ContentProvider provider = ServiceManager.getActivityManager().createSettingsProvider()) {
            if (provider == null) {
                throw new SettingsException(table, "put", key, value, new IllegalStateException("null settings provider"));
            }
            provider.putValue(table, key, value);
        }
    }

    public static String getAndPutValue(String table, String key, String value) throws SettingsException {
        try (ContentProvider provider = ServiceManager.getActivityManager().createSettingsProvider()) {
            if (provider == null) {
                throw new SettingsException(table, "get_and_put", key, value, new IllegalStateException("null settings provider"));
            }
            String oldValue = provider.getValue(table, key);
            if (!value.equals(oldValue)) {
                provider.putValue(table, key, value);
            }
            return oldValue;
        }
    }
}
