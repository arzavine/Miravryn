/* Adapted from scrcpy 5.0.1 (util/HandlerExecutor.java), Apache-2.0.
 * Copyright (C) Genymobile and Romain Vimont. Modified for Miravryn.
 */
package com.miravryn.server.util;

import android.os.Handler;

import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;

// Inspired from hidden android.os.HandlerExecutor

public class HandlerExecutor implements Executor {
    private final Handler handler;

    public HandlerExecutor(Handler handler) {
        this.handler = handler;
    }

    @Override
    public void execute(Runnable command) {
        if (!handler.post(command)) {
            throw new RejectedExecutionException(handler + " is shutting down");
        }
    }
}
