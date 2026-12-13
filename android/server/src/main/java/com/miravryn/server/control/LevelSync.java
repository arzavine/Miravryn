/*
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Miravryn extension (not part of scrcpy): keeps the phone's media volume and screen brightness
 * in sync with the desktop. The phone value is reported on start and whenever it changes; desktop
 * requests are applied without being echoed back.
 */
package com.miravryn.server.control;

import com.miravryn.server.FakeContext;
import com.miravryn.server.util.Ln;
import com.miravryn.server.util.Settings;

import android.content.Context;
import android.media.AudioManager;

public final class LevelSync {

    private static final long POLL_INTERVAL_MS = 300L;
    private static final int STREAM_MUSIC = AudioManager.STREAM_MUSIC;
    private static final String KEY_BRIGHTNESS = "screen_brightness";
    private static final int BRIGHTNESS_MAX = 255;

    private final DeviceMessageSender sender;
    private Thread thread;
    private AudioManager audioManager;

    // Last value this side knows the phone to have (reported or applied). Guarded by `this`.
    private int lastVolumeLevel = -1;
    private int lastBrightness = -1;

    public LevelSync(DeviceMessageSender sender) {
        this.sender = sender;
    }

    public void start() {
        try {
            audioManager = (AudioManager) FakeContext.get().getSystemService(Context.AUDIO_SERVICE);
        } catch (Throwable e) {
            Ln.w("Volume sync unavailable: " + e);
        }
        thread = new Thread(() -> {
            try {
                while (!Thread.currentThread().isInterrupted()) {
                    poll();
                    Thread.sleep(POLL_INTERVAL_MS);
                }
            } catch (InterruptedException ignored) {
            } catch (Throwable e) {
                Ln.e("Level sync error", e);
            }
        }, "level-sync");
        thread.setDaemon(true);
        thread.start();
    }

    public void stop() {
        if (thread != null) {
            thread.interrupt();
        }
    }

    private synchronized void poll() {
        if (audioManager != null) {
            try {
                int max = audioManager.getStreamMaxVolume(STREAM_MUSIC);
                int level = audioManager.getStreamVolume(STREAM_MUSIC);
                if (max > 0 && level != lastVolumeLevel) {
                    lastVolumeLevel = level;
                    sender.send(DeviceMessage.createVolume(toPermille(level, max)));
                }
            } catch (Throwable e) {
                Ln.w("Volume read failed: " + e);
                audioManager = null;
            }
        }
        int brightness = readBrightness();
        if (brightness >= 0 && brightness != lastBrightness) {
            lastBrightness = brightness;
            sender.send(DeviceMessage.createBrightness(toPermille(brightness, BRIGHTNESS_MAX)));
        }
    }

    public synchronized void setVolume(int permille) {
        if (audioManager == null) {
            return;
        }
        try {
            int max = audioManager.getStreamMaxVolume(STREAM_MUSIC);
            int level = Math.round(permille * max / 1000f);
            level = Math.max(0, Math.min(max, level));
            if (level != audioManager.getStreamVolume(STREAM_MUSIC)) {
                audioManager.setStreamVolume(STREAM_MUSIC, level, 0);
            }
            lastVolumeLevel = audioManager.getStreamVolume(STREAM_MUSIC);
        } catch (Throwable e) {
            Ln.w("Could not set volume: " + e);
        }
    }

    public synchronized void setBrightness(int permille) {
        int value = Math.round(permille * BRIGHTNESS_MAX / 1000f);
        value = Math.max(1, Math.min(BRIGHTNESS_MAX, value));
        try {
            if (value != readBrightness()) {
                Settings.putValue(Settings.TABLE_SYSTEM, KEY_BRIGHTNESS, Integer.toString(value));
            }
            lastBrightness = value;
        } catch (Throwable e) {
            Ln.w("Could not set brightness: " + e);
        }
    }

    private static int readBrightness() {
        try {
            String raw = Settings.getValue(Settings.TABLE_SYSTEM, KEY_BRIGHTNESS);
            return raw == null ? -1 : Integer.parseInt(raw.trim());
        } catch (Throwable e) {
            return -1;
        }
    }

    private static int toPermille(int value, int max) {
        return Math.max(0, Math.min(1000, Math.round(value * 1000f / max)));
    }
}
