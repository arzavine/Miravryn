/* Adapted from scrcpy 5.0.1 (opengl/OpenGLException.java), Apache-2.0.
 * Copyright (C) Genymobile and Romain Vimont. Modified for Miravryn.
 */
package com.miravryn.server.opengl;

import java.io.IOException;

public class OpenGLException extends IOException {
    public OpenGLException(String message) {
        super(message);
    }

    public OpenGLException(String message, Throwable cause) {
        super(message, cause);
    }
}
