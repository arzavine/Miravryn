/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`model/Size.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.model;

import com.miravryn.server.util.BinarySearch;
import com.miravryn.server.util.Ln;
import com.miravryn.server.video.VideoConstraints;

import android.graphics.Rect;
import android.media.MediaCodecInfo;
import android.util.Range;

import java.util.Objects;

public final class Size {
    private final int width;
    private final int height;

    public Size(int width, int height) {
        this.width = width;
        this.height = height;
    }

    public int getWidth() {
        return width;
    }

    public int getHeight() {
        return height;
    }

    public int getMax() {
        return Math.max(width, height);
    }

    public Size rotate() {
        return new Size(height, width);
    }

    public Size constrain(VideoConstraints constraints) {
        return constrain(constraints, true);
    }

    public Size constrain(VideoConstraints constraints, boolean preserveAspectRatio) {
        int maxSize = constraints.getMaxSize();
        int alignment = constraints.getAlignment();
        MediaCodecInfo.VideoCapabilities caps = constraints.getEncoderCapabilities();

        assert maxSize >= 0 : "Max size may not be negative";
        assert alignment > 0 : "Alignment must be positive";
        assert (alignment & (alignment - 1)) == 0 : "Alignment must be a power-of-two";

        if (caps == null) {
            int w;
            int h;
            if (maxSize > 0 && (width > maxSize || height > maxSize)) {
                if (preserveAspectRatio) {
                    if (width > height) {
                        w = maxSize;
                        h = height * maxSize / width;
                    } else {
                        w = width * maxSize / height;
                        h = maxSize;
                    }
                } else {
                    w = Math.min(width, maxSize);
                    h = Math.min(height, maxSize);
                }
            } else {
                w = width;
                h = height;
            }

            w = Math.max(align(w, alignment), alignment);
            h = Math.max(align(h, alignment), alignment);

            return new Size(w, h);
        }

        boolean landscape = width >= height;
        int major = landscape ? width : height;
        int minor = landscape ? height : width;

        Range<Integer> majorRange = landscape ? caps.getSupportedWidths() : caps.getSupportedHeights();
        int minMajor = majorRange.getLower();
        int maxMajor = majorRange.getUpper();
        if (maxMajor > major) {
            maxMajor = major;
        }
        if (maxSize > 0 && maxMajor > maxSize) {
            maxMajor = maxSize;
        }

        int minBlock = (minMajor + alignment - 1) / alignment;
        int maxBlock = maxMajor / alignment;

        int bestBlock = BinarySearch.findHighestTrue(
                minBlock, maxBlock, block -> {
                    int pixels = block * alignment;
                    int w = align(width * pixels / major, alignment);
                    int h = align(height * pixels / major, alignment);
                    return caps.isSizeSupported(w, h);
                });

        if (bestBlock < minBlock) {
            Ln.d("No matching size found, ignore encoder size validation");
            bestBlock = maxBlock;
        }

        int bestMajor = bestBlock * alignment;
        int bestMinor;

        if (preserveAspectRatio) {
            bestMinor = align(minor * bestMajor / major, alignment);
        } else {
            int maxMinor = landscape ? caps.getSupportedHeightsFor(bestMajor).getUpper() : caps.getSupportedWidthsFor(bestMajor).getUpper();
            if (maxMinor > minor) {
                maxMinor = minor;
            }
            if (maxSize > 0 && maxMinor > maxSize) {
                maxMinor = maxSize;
            }
            int minMinorBlock = Math.max(1, (landscape ? caps.getSupportedHeightsFor(bestMajor).getLower() : caps.getSupportedWidthsFor(bestMajor).getLower() + alignment - 1) / alignment);
            int maxMinorBlock = maxMinor / alignment;
            int bestMinorBlock = BinarySearch.findHighestTrue(
                    minMinorBlock, maxMinorBlock, block -> {
                        int pixels = block * alignment;
                        return caps.isSizeSupported(landscape ? bestMajor : pixels, landscape ? pixels : bestMajor);
                    });
            bestMinor = bestMinorBlock >= minMinorBlock ? bestMinorBlock * alignment : align(minor * bestMajor / major, alignment);
        }

        return landscape ? new Size(bestMajor, bestMinor) : new Size(bestMinor, bestMajor);
    }

    public Size align(int alignment) {
        return new Size(Math.max(align(width, alignment), alignment), Math.max(align(height, alignment), alignment));
    }

    private static int align(int value, int alignment) {
        return (value + alignment / 2) & ~(alignment - 1);
    }

    public Rect toRect() {
        return new Rect(0, 0, width, height);
    }

    @Override
    public boolean equals(Object o) {
        if (this == o) {
            return true;
        }
        if (o == null || getClass() != o.getClass()) {
            return false;
        }
        Size size = (Size) o;
        return width == size.width && height == size.height;
    }

    @Override
    public int hashCode() {
        return Objects.hash(width, height);
    }

    @Override
    public String toString() {
        return width + "x" + height;
    }
}
