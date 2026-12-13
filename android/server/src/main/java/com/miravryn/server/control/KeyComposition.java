/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`control/KeyComposition.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.control;

import java.util.HashMap;
import java.util.Map;

public final class KeyComposition {

    private static final String KEY_DEAD_GRAVE = "\u0300";
    private static final String KEY_DEAD_ACUTE = "\u0301";
    private static final String KEY_DEAD_CIRCUMFLEX = "\u0302";
    private static final String KEY_DEAD_TILDE = "\u0303";
    private static final String KEY_DEAD_UMLAUT = "\u0308";

    private static final Map<Character, String> COMPOSITION_MAP = createDecompositionMap();

    private KeyComposition() {
    }

    public static String decompose(char c) {
        return COMPOSITION_MAP.get(c);
    }

    private static Map<Character, String> createDecompositionMap() {
        Map<Character, String> map = new HashMap<>();
        String[][] groups = {
                {KEY_DEAD_GRAVE, "AEIOUaeiou"},
                {KEY_DEAD_ACUTE, "AEIOUYaeiouy"},
                {KEY_DEAD_CIRCUMFLEX, "AEIOUaeiou"},
                {KEY_DEAD_TILDE, "ANOano"},
                {KEY_DEAD_UMLAUT, "AEIOUYaeiouy"},
        };
        String[] accented = {
                "ÀÈÌÒÙàèìòù",
                "ÁÉÍÓÚÝáéíóúý",
                "ÂÊÎÔÛâêîôû",
                "ÃÑÕãñõ",
                "ÄËÏÖÜŸäëïöüÿ",
        };
        for (int g = 0; g < groups.length; ++g) {
            String dead = groups[g][0];
            String base = groups[g][1];
            String chars = accented[g];
            for (int i = 0; i < chars.length(); ++i) {
                map.put(chars.charAt(i), dead + base.charAt(i));
            }
        }
        return map;
    }
}
