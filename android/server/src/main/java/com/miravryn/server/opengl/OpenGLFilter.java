/* Adapted from scrcpy 5.0.1 (opengl/OpenGLFilter.java), Apache-2.0.
 * Copyright (C) Genymobile and Romain Vimont. Modified for Miravryn.
 */
package com.miravryn.server.opengl;

public interface OpenGLFilter {

    /**
     * Initialize the OpenGL filter (typically compile the shaders and create the program).
     *
     * @throws OpenGLException if an initialization error occurs
     */
    void init() throws OpenGLException;

    /**
     * Render a frame (call for each frame).
     */
    void draw(int textureId, float[] texMatrix);

    /**
     * Release resources.
     */
    void release();
}
