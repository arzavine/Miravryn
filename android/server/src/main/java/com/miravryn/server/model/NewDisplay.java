/* Adapted from scrcpy 5.0.1 (model/NewDisplay.java), Apache-2.0.
 * Copyright (C) Genymobile and Romain Vimont. Modified for Miravryn.
 */
package com.miravryn.server.model;

public final class NewDisplay {
    private Size size;
    private int dpi;

    public NewDisplay() {
        // Auto size and dpi
    }

    public NewDisplay(Size size, int dpi) {
        this.size = size;
        this.dpi = dpi;
    }

    public Size getSize() {
        return size;
    }

    public int getDpi() {
        return dpi;
    }

    public boolean hasExplicitSize() {
        return size != null;
    }

    public boolean hasExplicitDpi() {
        return dpi != 0;
    }
}
