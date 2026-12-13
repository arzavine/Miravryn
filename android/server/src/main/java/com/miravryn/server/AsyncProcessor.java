/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`AsyncProcessor.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server;

public interface AsyncProcessor {
    interface TerminationListener {
        void onTerminated(boolean fatalError);
    }

    void start(TerminationListener listener);

    void stop();

    void join() throws InterruptedException;
}
