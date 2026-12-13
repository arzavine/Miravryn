/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`model/CodecOption.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.model;

import java.util.ArrayList;
import java.util.List;

public class CodecOption {
    private final String key;
    private final Object value;

    public CodecOption(String key, Object value) {
        this.key = key;
        this.value = value;
    }

    public String getKey() {
        return key;
    }

    public Object getValue() {
        return value;
    }

    public static List<CodecOption> parse(String codecOptions) {
        if (codecOptions == null || codecOptions.isEmpty()) {
            return null;
        }

        List<CodecOption> result = new ArrayList<>();
        boolean escape = false;
        StringBuilder buf = new StringBuilder();

        for (char c : codecOptions.toCharArray()) {
            switch (c) {
                case '\\':
                    if (escape) {
                        buf.append('\\');
                        escape = false;
                    } else {
                        escape = true;
                    }
                    break;
                case ',':
                    if (escape) {
                        buf.append(',');
                        escape = false;
                    } else {
                        result.add(parseOption(buf.toString()));
                        buf.setLength(0);
                    }
                    break;
                default:
                    if (escape) {
                        buf.append('\\');
                        escape = false;
                    }
                    buf.append(c);
                    break;
            }
        }

        if (buf.length() > 0) {
            result.add(parseOption(buf.toString()));
        }

        return result;
    }

    private static CodecOption parseOption(String option) {
        int equalSignIndex = option.indexOf('=');
        if (equalSignIndex == -1) {
            throw new IllegalArgumentException("'=' expected in codec option: " + option);
        }
        String keyAndType = option.substring(0, equalSignIndex);
        if (keyAndType.isEmpty()) {
            throw new IllegalArgumentException("Codec option key may not be empty");
        }

        String key;
        String type;
        int colonIndex = keyAndType.indexOf(':');
        if (colonIndex != -1) {
            key = keyAndType.substring(0, colonIndex);
            type = keyAndType.substring(colonIndex + 1);
        } else {
            key = keyAndType;
            type = "int";
        }
        if (key.isEmpty()) {
            throw new IllegalArgumentException("Codec option key may not be empty");
        }

        Object value;
        String valueString = option.substring(equalSignIndex + 1);
        switch (type) {
            case "int":
                value = Integer.parseInt(valueString);
                break;
            case "long":
                value = Long.parseLong(valueString);
                break;
            case "float":
                value = Float.parseFloat(valueString);
                break;
            case "string":
                value = valueString;
                break;
            default:
                throw new IllegalArgumentException("Invalid codec option type (int, long, float, string): " + type);
        }

        return new CodecOption(key, value);
    }
}
