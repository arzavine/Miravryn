/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`display/DisplayMonitor.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.display;

import com.miravryn.server.AndroidVersions;
import com.miravryn.server.model.DisplayInfo;
import com.miravryn.server.model.DisplayProperties;
import com.miravryn.server.util.Ln;
import com.miravryn.server.wrappers.DisplayManager;
import com.miravryn.server.wrappers.DisplayWindowListener;
import com.miravryn.server.wrappers.ServiceManager;

import android.content.res.Configuration;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.view.IDisplayWindowListener;

public class DisplayMonitor {

    public interface Listener {
        void onDisplayPropertiesChanged(DisplayProperties props);
    }

    // Use IDisplayWindowListener on API 34+ (Android 14/15 DisplayListener gaps) and DisplayListener on < 34.
    private static final boolean USE_DEFAULT_METHOD = Build.VERSION.SDK_INT < AndroidVersions.API_34_ANDROID_14;

    private DisplayManager.DisplayListenerHandle displayListenerHandle;
    private HandlerThread handlerThread;
    private IDisplayWindowListener displayWindowListener;

    private int displayId = -1;
    private DisplayProperties props;
    private Listener listener;

    public void start(int displayId, Listener listener) {
        assert listener != null;
        this.listener = listener;
        assert this.displayId == -1;
        this.displayId = displayId;

        if (USE_DEFAULT_METHOD) {
            handlerThread = new HandlerThread("DisplayListener");
            handlerThread.start();
            Handler handler = new Handler(handlerThread.getLooper());
            displayListenerHandle = ServiceManager.getDisplayManager().registerDisplayListener(eventDisplayId -> {
                if (eventDisplayId == displayId) {
                    checkDisplayPropertiesChanged();
                }
            }, handler);
        } else {
            displayWindowListener = new DisplayWindowListener() {
                @Override
                public void onDisplayConfigurationChanged(int eventDisplayId, Configuration newConfig) {
                    if (eventDisplayId == displayId) {
                        checkDisplayPropertiesChanged();
                    }
                }
            };
            ServiceManager.getWindowManager().registerDisplayWindowListener(displayWindowListener);
        }
    }

    public void stopAndRelease() {
        if (USE_DEFAULT_METHOD) {
            if (displayListenerHandle != null) {
                ServiceManager.getDisplayManager().unregisterDisplayListener(displayListenerHandle);
                displayListenerHandle = null;
            }
            if (handlerThread != null) {
                handlerThread.quitSafely();
                handlerThread = null;
            }
        } else if (displayWindowListener != null) {
            ServiceManager.getWindowManager().unregisterDisplayWindowListener(displayWindowListener);
            displayWindowListener = null;
        }
    }

    private synchronized DisplayProperties getAndSetDisplayProperties(DisplayProperties props) {
        DisplayProperties oldProps = this.props;
        this.props = props;
        return oldProps;
    }

    public synchronized void setSessionDisplayProperties(DisplayProperties props) {
        this.props = props;
    }

    private void checkDisplayPropertiesChanged() {
        DisplayInfo di = ServiceManager.getDisplayManager().getDisplayInfo(displayId);
        if (di == null) {
            Ln.w("DisplayInfo for " + displayId + " cannot be retrieved");
            getAndSetDisplayProperties(null);
            listener.onDisplayPropertiesChanged(null);
        } else {
            DisplayProperties newProps = new DisplayProperties(di.getSize(), di.getRotation());
            DisplayProperties oldProps = getAndSetDisplayProperties(newProps);
            if (!newProps.equals(oldProps)) {
                Ln.d("DisplayMonitor: " + oldProps + " -> " + newProps);
                listener.onDisplayPropertiesChanged(newProps);
            }
        }
    }
}
