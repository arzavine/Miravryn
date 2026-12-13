/* Adapted from scrcpy 5.0.1 (video/CameraFacing.java), Apache-2.0.
 * Copyright (C) Genymobile and Romain Vimont. Modified for Miravryn.
 */
package com.miravryn.server.video;

import android.annotation.SuppressLint;
import android.hardware.camera2.CameraCharacteristics;

public enum CameraFacing {
    FRONT("front", CameraCharacteristics.LENS_FACING_FRONT),
    BACK("back", CameraCharacteristics.LENS_FACING_BACK),
    @SuppressLint("InlinedApi") // introduced in API 23
    EXTERNAL("external", CameraCharacteristics.LENS_FACING_EXTERNAL);

    private final String name;
    private final int value;

    CameraFacing(String name, int value) {
        this.name = name;
        this.value = value;
    }

    int value() {
        return value;
    }

    public static CameraFacing findByName(String name) {
        for (CameraFacing facing : CameraFacing.values()) {
            if (name.equals(facing.name)) {
                return facing;
            }
        }

        return null;
    }
}
