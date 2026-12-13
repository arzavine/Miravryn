/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`CleanUp.java`) for Miravryn Phase 04 under Apache-2.0.
 */
package com.miravryn.server;

import com.miravryn.server.device.Device;
import com.miravryn.server.util.Ln;
import com.miravryn.server.util.Settings;
import com.miravryn.server.util.SettingsException;

import android.os.BatteryManager;
import android.os.Looper;
import android.system.ErrnoException;
import android.system.Os;

import java.io.File;
import java.io.IOException;
import java.io.OutputStream;

public final class CleanUp {

    private static final int PENDING_CHANGE_DISPLAY_POWER = 1 << 0;
    private static final int PENDING_CHANGE_ROTATION_RESTORE = 1 << 1;

    static final int MSG_ROTATION_MASK = 0xF0;
    static final int MSG_ROTATION_TAG = 0x10;
    static final int MSG_ROTATION_AUTO_BIT = 1 << 0;
    static final int MSG_ROTATION_VALUE_SHIFT = 1;

    private int pendingChanges;
    private boolean pendingRestoreDisplayPower;
    private boolean pendingRestoreAutoRotate;
    private int pendingRestoreUserRotation;

    private final Thread thread;
    private boolean interrupted;

    private CleanUp(Options options) {
        thread = new Thread(() -> runCleanUp(options), "cleanup");
        thread.start();
    }

    public static CleanUp start(Options options) {
        return new CleanUp(options);
    }

    public synchronized void interrupt() {
        interrupted = true;
        notify();
    }

    public void join() throws InterruptedException {
        thread.join();
    }

    public synchronized void setRestoreDisplayPower(boolean restoreDisplayPower) {
        pendingRestoreDisplayPower = restoreDisplayPower;
        pendingChanges |= PENDING_CHANGE_DISPLAY_POWER;
        notify();
    }

    public synchronized void setRestoreRotation(boolean wasAutoRotate, int originalUserRotation) {
        pendingRestoreAutoRotate = wasAutoRotate;
        pendingRestoreUserRotation = originalUserRotation & 0x03;
        pendingChanges |= PENDING_CHANGE_ROTATION_RESTORE;
        notify();
    }

    static int encodeRotationMessage(boolean wasAutoRotate, int originalUserRotation) {
        return MSG_ROTATION_TAG
                | (wasAutoRotate ? MSG_ROTATION_AUTO_BIT : 0)
                | ((originalUserRotation & 0x03) << MSG_ROTATION_VALUE_SHIFT);
    }

    private void runCleanUp(Options options) {
        boolean disableShowTouches = false;
        if (options.getShowTouches()) {
            try {
                String oldValue = Settings.getAndPutValue(Settings.TABLE_SYSTEM, "show_touches", "1");
                disableShowTouches = !"1".equals(oldValue);
            } catch (SettingsException e) {
                Ln.e("Could not change \"show_touches\"", e);
            }
        }

        int restoreStayOn = -1;
        if (options.getStayAwake()) {
            int stayOn = BatteryManager.BATTERY_PLUGGED_AC | BatteryManager.BATTERY_PLUGGED_USB | BatteryManager.BATTERY_PLUGGED_WIRELESS;
            try {
                String oldValue = Settings.getAndPutValue(Settings.TABLE_GLOBAL, "stay_on_while_plugged_in", String.valueOf(stayOn));
                try {
                    int currentStayOn = Integer.parseInt(oldValue);
                    if (currentStayOn != stayOn) {
                        restoreStayOn = currentStayOn;
                    }
                } catch (NumberFormatException ignored) {
                }
            } catch (SettingsException e) {
                Ln.e("Could not change \"stay_on_while_plugged_in\"", e);
            }
        }

        int restoreScreenOffTimeout = -1;
        int screenOffTimeout = options.getScreenOffTimeout();
        if (screenOffTimeout != -1) {
            try {
                String oldValue = Settings.getAndPutValue(Settings.TABLE_SYSTEM, "screen_off_timeout", String.valueOf(screenOffTimeout));
                try {
                    int currentTimeout = Integer.parseInt(oldValue);
                    if (currentTimeout != screenOffTimeout) {
                        restoreScreenOffTimeout = currentTimeout;
                    }
                } catch (NumberFormatException ignored) {
                }
            } catch (SettingsException e) {
                Ln.e("Could not change \"screen_off_timeout\"", e);
            }
        }

        int displayId = options.getDisplayId();
        boolean powerOffScreen = options.getPowerOffScreenOnClose();
        boolean unlinkSelf = options.getCleanup();

        try {
            run(displayId, restoreStayOn, disableShowTouches, powerOffScreen, restoreScreenOffTimeout, unlinkSelf);
        } catch (IOException e) {
            Ln.e("Clean up I/O exception", e);
        }
    }

    private void run(int displayId, int restoreStayOn, boolean disableShowTouches, boolean powerOffScreen, int restoreScreenOffTimeout,
            boolean unlinkSelf)
            throws IOException {
        String[] cmd = {
                "app_process",
                "/",
                CleanUp.class.getName(),
                String.valueOf(displayId),
                String.valueOf(restoreStayOn),
                String.valueOf(disableShowTouches),
                String.valueOf(powerOffScreen),
                String.valueOf(restoreScreenOffTimeout),
                String.valueOf(unlinkSelf),
        };

        ProcessBuilder builder = new ProcessBuilder(cmd);
        builder.environment().put("CLASSPATH", Server.SERVER_PATH);
        Process process = builder.start();
        OutputStream out = process.getOutputStream();

        while (true) {
            int localPendingChanges;
            boolean localPendingRestoreDisplayPower;
            boolean localPendingRestoreAutoRotate;
            int localPendingRestoreUserRotation;
            synchronized (this) {
                while (!interrupted && pendingChanges == 0) {
                    try {
                        wait();
                    } catch (InterruptedException e) {
                        throw new AssertionError("Clean up thread MUST NOT be interrupted");
                    }
                }
                if (interrupted) {
                    break;
                }
                localPendingChanges = pendingChanges;
                localPendingRestoreDisplayPower = pendingRestoreDisplayPower;
                localPendingRestoreAutoRotate = pendingRestoreAutoRotate;
                localPendingRestoreUserRotation = pendingRestoreUserRotation;
                pendingChanges = 0;
            }
            if ((localPendingChanges & PENDING_CHANGE_DISPLAY_POWER) != 0) {
                out.write(localPendingRestoreDisplayPower ? 1 : 0);
                out.flush();
            }
            if ((localPendingChanges & PENDING_CHANGE_ROTATION_RESTORE) != 0) {
                out.write(encodeRotationMessage(localPendingRestoreAutoRotate, localPendingRestoreUserRotation));
                out.flush();
            }
        }
    }

    public static void unlinkSelf() {
        try {
            File f = new File(Server.SERVER_PATH);
            if (f.exists() && !f.delete()) {
                Ln.w("Could not delete server binary: " + Server.SERVER_PATH);
            }
        } catch (Exception e) {
            Ln.e("Could not unlink server", e);
        }
    }

    @SuppressWarnings("deprecation")
    private static void prepareMainLooper() {
        Looper.prepareMainLooper();
    }

    public static void main(String... args) {
        try {
            Os.setsid();
        } catch (ErrnoException e) {
            Ln.e("setsid() failed", e);
        }

        prepareMainLooper();
        Workarounds.apply();

        int displayId = Integer.parseInt(args[0]);
        int restoreStayOn = Integer.parseInt(args[1]);
        boolean disableShowTouches = Boolean.parseBoolean(args[2]);
        boolean powerOffScreen = Boolean.parseBoolean(args[3]);
        int restoreScreenOffTimeout = Integer.parseInt(args[4]);
        boolean shouldUnlink = args.length <= 5 || Boolean.parseBoolean(args[5]);
        if (shouldUnlink) {
            unlinkSelf();
        }

        boolean restoreDisplayPower = false;
        boolean restoreRotation = false;
        boolean restoreAutoRotate = false;
        int restoreUserRotation = 0;
        try {
            int msg;
            while ((msg = System.in.read()) != -1) {
                if ((msg & MSG_ROTATION_MASK) == MSG_ROTATION_TAG) {
                    restoreRotation = true;
                    restoreAutoRotate = (msg & MSG_ROTATION_AUTO_BIT) != 0;
                    restoreUserRotation = (msg >> MSG_ROTATION_VALUE_SHIFT) & 0x03;
                } else {
                    restoreDisplayPower = msg != 0;
                }
            }
        } catch (IOException ignored) {
        }

        Ln.i("Cleaning up");

        if (restoreRotation) {
            Ln.i("Restoring rotation (auto=" + restoreAutoRotate + ", user_rotation=" + restoreUserRotation + ")");
            Device.restoreRotation(displayId, restoreAutoRotate, restoreUserRotation);
        }

        if (disableShowTouches) {
            Ln.i("Disabling \"show touches\"");
            try {
                Settings.putValue(Settings.TABLE_SYSTEM, "show_touches", "0");
            } catch (SettingsException e) {
                Ln.e("Could not restore \"show_touches\"", e);
            }
        }

        if (restoreStayOn != -1) {
            Ln.i("Restoring \"stay awake\"");
            try {
                Settings.putValue(Settings.TABLE_GLOBAL, "stay_on_while_plugged_in", String.valueOf(restoreStayOn));
            } catch (SettingsException e) {
                Ln.e("Could not restore \"stay_on_while_plugged_in\"", e);
            }
        }

        if (restoreScreenOffTimeout != -1) {
            Ln.i("Restoring \"screen off timeout\"");
            try {
                Settings.putValue(Settings.TABLE_SYSTEM, "screen_off_timeout", String.valueOf(restoreScreenOffTimeout));
            } catch (SettingsException e) {
                Ln.e("Could not restore \"screen_off_timeout\"", e);
            }
        }

        if (powerOffScreen) {
            Ln.i("Powering off screen");
            Device.powerOffScreen(displayId);
        } else if (restoreDisplayPower) {
            Ln.i("Restoring display power");
            Device.setDisplayPower(displayId, true);
        }

        System.exit(0);
    }
}
