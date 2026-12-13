/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`display/DisplayProperties.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.model;

import java.util.Objects;

public final class DisplayProperties {
    private final Size size;
    private final int rotation;

    public DisplayProperties(Size size, int rotation) {
        this.size = size;
        this.rotation = rotation;
    }

    public Size getSize() {
        return size;
    }

    public int getRotation() {
        return rotation;
    }

    @Override
    public boolean equals(Object o) {
        if (o == null || getClass() != o.getClass()) {
            return false;
        }
        DisplayProperties that = (DisplayProperties) o;
        return rotation == that.rotation && Objects.equals(size, that.size);
    }

    @Override
    public int hashCode() {
        return Objects.hash(size, rotation);
    }

    @Override
    public String toString() {
        return size + " [rotation=" + rotation + "]";
    }
}
