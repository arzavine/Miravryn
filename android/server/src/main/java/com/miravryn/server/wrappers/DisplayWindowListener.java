/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`wrappers/DisplayWindowListener.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.wrappers;

import com.miravryn.server.util.Ln;

import android.content.res.Configuration;
import android.os.Parcel;
import android.os.RemoteException;
import android.view.IDisplayWindowListener;

public class DisplayWindowListener extends IDisplayWindowListener.Stub {
    @Override
    public void onDisplayAdded(int displayId) {
    }

    @Override
    public void onDisplayConfigurationChanged(int displayId, Configuration newConfig) {
    }

    @Override
    public void onDisplayRemoved(int displayId) {
    }

    @Override
    public boolean onTransact(int code, Parcel data, Parcel reply, int flags) throws RemoteException {
        try {
            return super.onTransact(code, data, reply, flags);
        } catch (AbstractMethodError e) {
            Ln.v("Ignoring AbstractMethodError: " + e.getMessage());
            reply.writeNoException();
            return true;
        }
    }
}
