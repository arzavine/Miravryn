/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`util/BinarySearch.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.util;

import com.miravryn.server.AndroidVersions;

import android.annotation.TargetApi;

import java.util.function.Predicate;

public final class BinarySearch {
    private BinarySearch() {
    }

    @TargetApi(AndroidVersions.API_24_ANDROID_7_0)
    public static int findHighestTrue(int low, int high, Predicate<Integer> predicate) {
        if (low <= high) {
            if (predicate.test(high)) {
                return high;
            }
            --high;
        }

        int result = low - 1;
        while (low <= high) {
            int mid = low + (high - low + 1) / 2;
            if (predicate.test(mid)) {
                result = mid;
                low = mid + 1;
            } else {
                high = mid - 1;
            }
        }

        return result;
    }
}
