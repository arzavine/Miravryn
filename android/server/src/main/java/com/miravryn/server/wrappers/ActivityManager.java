/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`wrappers/ActivityManager.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.wrappers;

import com.miravryn.server.FakeContext;
import com.miravryn.server.util.Ln;

import android.annotation.SuppressLint;
import android.content.IContentProvider;
import android.content.Intent;
import android.os.Binder;
import android.os.Bundle;
import android.os.IBinder;

import java.lang.reflect.Field;
import java.lang.reflect.Method;

@SuppressLint("PrivateApi,DiscouragedPrivateApi")
public final class ActivityManager {
    private Method forceStopPackageMethod;


    private final Object manager;
    private Method getContentProviderExternalMethod;
    private boolean getContentProviderExternalMethodNewVersion = true;
    private Method removeContentProviderExternalMethod;
    private Method startActivityAsUserMethod;
    private Method broadcastIntentMethod;

    static ActivityManager create() {
        try {
            Class<?> activityManagerNativeClass = Class.forName("android.app.ActivityManagerNative");
            Method getDefaultMethod = activityManagerNativeClass.getDeclaredMethod("getDefault");
            Object am = getDefaultMethod.invoke(null);
            return new ActivityManager(am);
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    private ActivityManager(Object manager) {
        this.manager = manager;
    }

    private Method getGetContentProviderExternalMethod() throws NoSuchMethodException {
        if (getContentProviderExternalMethod == null) {
            try {
                getContentProviderExternalMethod = manager.getClass()
                        .getMethod("getContentProviderExternal", String.class, int.class, IBinder.class, String.class);
                getContentProviderExternalMethodNewVersion = true;
            } catch (NoSuchMethodException e) {
                getContentProviderExternalMethod = manager.getClass()
                        .getMethod("getContentProviderExternal", String.class, int.class, IBinder.class);
                getContentProviderExternalMethodNewVersion = false;
            }
        }
        return getContentProviderExternalMethod;
    }

    public IContentProvider getContentProviderExternal(String name, IBinder token) {
        try {
            Method method = getGetContentProviderExternalMethod();
            Object[] args = getContentProviderExternalMethodNewVersion
                    ? new Object[]{name, com.miravryn.server.FakeContext.ROOT_UID, token, null}
                    : new Object[]{name, com.miravryn.server.FakeContext.ROOT_UID, token};
            Object contentProviderHolder = method.invoke(manager, args);
            if (contentProviderHolder == null) {
                return null;
            }
            Field providerField = contentProviderHolder.getClass().getDeclaredField("provider");
            providerField.setAccessible(true);
            return (IContentProvider) providerField.get(contentProviderHolder);
        } catch (ReflectiveOperationException e) {
            Ln.e("Could not invoke ActivityManager.getContentProviderExternal", e);
            return null;
        }
    }

    private Method getRemoveContentProviderExternalMethod() throws NoSuchMethodException {
        if (removeContentProviderExternalMethod == null) {
            removeContentProviderExternalMethod = manager.getClass().getMethod("removeContentProviderExternal", String.class, IBinder.class);
        }
        return removeContentProviderExternalMethod;
    }

    void removeContentProviderExternal(String name, IBinder token) {
        try {
            getRemoveContentProviderExternalMethod().invoke(manager, name, token);
        } catch (ReflectiveOperationException e) {
            Ln.e("Could not invoke ActivityManager.removeContentProviderExternal", e);
        }
    }

    public ContentProvider createSettingsProvider() {
        IBinder token = new Binder();
        IContentProvider provider = getContentProviderExternal("settings", token);
        if (provider == null) {
            return null;
        }
        return new ContentProvider(this, provider, "settings", token);
    }

    private Method getStartActivityAsUserMethod() throws NoSuchMethodException, ClassNotFoundException {
        if (startActivityAsUserMethod == null) {
            Class<?> iApplicationThreadClass = Class.forName("android.app.IApplicationThread");
            Class<?> profilerInfo = Class.forName("android.app.ProfilerInfo");
            startActivityAsUserMethod = manager.getClass().getMethod("startActivityAsUser", iApplicationThreadClass, String.class, Intent.class,
                    String.class, IBinder.class, String.class, int.class, int.class, profilerInfo, Bundle.class, int.class);
        }
        return startActivityAsUserMethod;
    }

    public int startActivity(Intent intent) {
        return startActivity(intent, null);
    }

    public int startActivity(Intent intent, Bundle options) {
        try {
            return (int) getStartActivityAsUserMethod().invoke(manager, null, FakeContext.PACKAGE_NAME, intent, null, null, null, 0, 0, null,
                    options, -2);
        } catch (Throwable e) {
            Ln.e("Could not invoke ActivityManager.startActivityAsUser", e);
            return 0;
        }
    }

    private Method getBroadcastIntentMethod() throws NoSuchMethodException, ClassNotFoundException {
        if (broadcastIntentMethod == null) {
            Class<?> iApplicationThreadClass = Class.forName("android.app.IApplicationThread");
            Class<?> iIntentReceiverClass = Class.forName("android.content.IIntentReceiver");
            broadcastIntentMethod = manager.getClass().getMethod("broadcastIntent", iApplicationThreadClass, Intent.class, String.class,
                    iIntentReceiverClass, int.class, String.class, Bundle.class, String[].class, int.class, Bundle.class, boolean.class,
                    boolean.class, int.class);
        }
        return broadcastIntentMethod;
    }

    public void sendBroadcast(Intent intent) {
        try {
            getBroadcastIntentMethod().invoke(manager, null, intent, null, null, 0, null, null, null, -1, null, true, false, -2);
        } catch (Throwable e) {
            Ln.e("Could not invoke ActivityManager.broadcastIntent", e);
        }
    }

    private Method getForceStopPackageMethod() throws NoSuchMethodException {
        if (forceStopPackageMethod == null) {
            forceStopPackageMethod = manager.getClass().getMethod("forceStopPackage", String.class, int.class);
        }
        return forceStopPackageMethod;
    }

    public void forceStopPackage(String packageName) {
        try {
            Method method = getForceStopPackageMethod();
            method.invoke(manager, packageName, /* userId */ /* UserHandle.USER_CURRENT */ -2);
        } catch (Throwable e) {
            Ln.e("Could not invoke method", e);
        }
    }
}
