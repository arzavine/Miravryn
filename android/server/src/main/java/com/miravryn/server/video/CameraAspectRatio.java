/* Adapted from scrcpy 5.0.1 (video/CameraAspectRatio.java), Apache-2.0.
 * Copyright (C) Genymobile and Romain Vimont. Modified for Miravryn.
 */
package com.miravryn.server.video;

public final class CameraAspectRatio {
    private static final float SENSOR = -1;

    private float ar;

    private CameraAspectRatio(float ar) {
        this.ar = ar;
    }

    public static CameraAspectRatio fromFloat(float ar) {
        if (ar < 0) {
            throw new IllegalArgumentException("Invalid aspect ratio: " + ar);
        }
        return new CameraAspectRatio(ar);
    }

    public static CameraAspectRatio fromFraction(int w, int h) {
        if (w <= 0 || h <= 0) {
            throw new IllegalArgumentException("Invalid aspect ratio: " + w + ":" + h);
        }
        return new CameraAspectRatio((float) w / h);
    }

    public static CameraAspectRatio sensorAspectRatio() {
        return new CameraAspectRatio(SENSOR);
    }

    public boolean isSensor() {
        return ar == SENSOR;
    }

    public float getAspectRatio() {
        return ar;
    }
}
