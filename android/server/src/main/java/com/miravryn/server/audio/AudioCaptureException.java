/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`audio/AudioCaptureException.java`) under Apache-2.0.
 */
package com.miravryn.server.audio;

/**
 * Exception for any audio capture issue.
 * <p/>
 * This includes the case where audio capture failed on Android 11 specifically because the running App (Shell) was not in foreground.
 * <p/>
 * Its purpose is to disable audio without errors (that's why the exception is empty, any error message must be printed by the caller before
 * throwing the exception).
 */
public class AudioCaptureException extends Exception {
}
