/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`AndroidVersions.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server;

import android.os.Build;

public final class AndroidVersions {

    private AndroidVersions() {
    }

    public static final int API_21_ANDROID_5_0 = Build.VERSION_CODES.LOLLIPOP;
    public static final int API_23_ANDROID_6_0 = Build.VERSION_CODES.M;
    public static final int API_24_ANDROID_7_0 = Build.VERSION_CODES.N;
    public static final int API_26_ANDROID_8_0 = Build.VERSION_CODES.O;
    public static final int API_29_ANDROID_10 = Build.VERSION_CODES.Q;
    public static final int API_30_ANDROID_11 = Build.VERSION_CODES.R;
    public static final int API_31_ANDROID_12 = Build.VERSION_CODES.S;
    public static final int API_33_ANDROID_13 = Build.VERSION_CODES.TIRAMISU;
    public static final int API_34_ANDROID_14 = Build.VERSION_CODES.UPSIDE_DOWN_CAKE;
    public static final int API_35_ANDROID_15 = Build.VERSION_CODES.VANILLA_ICE_CREAM;
}
