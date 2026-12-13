/* Adapted from scrcpy 5.0.1 (video/VideoSource.java), Apache-2.0.
 * Copyright (C) Genymobile and Romain Vimont. Modified for Miravryn.
 */
package com.miravryn.server.video;

public enum VideoSource {
    DISPLAY("display"),
    CAMERA("camera");

    private final String name;

    VideoSource(String name) {
        this.name = name;
    }

    public static VideoSource findByName(String name) {
        for (VideoSource videoSource : VideoSource.values()) {
            if (name.equals(videoSource.name)) {
                return videoSource;
            }
        }

        return null;
    }
}
