package com.miravryn.server.model;

public interface Codec {
    enum Type {
        VIDEO,
        AUDIO
    }

    Type getType();

    int getId();

    String getName();

    String getMimeType();
}
