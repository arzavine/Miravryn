package com.miravryn.server.util;

import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.util.Base64;

import com.miravryn.server.FakeContext;
import com.miravryn.server.device.Device;
import com.miravryn.server.model.DeviceApp;

import java.io.ByteArrayOutputStream;
import org.json.JSONObject;

/** Structured launcher discovery, separate from the human-readable CLI output. */
public final class AppCatalog {
    private static final int EDGE = 48;

    private AppCatalog() {
    }

    public static void print() {
        PackageManager packages = FakeContext.get().getPackageManager();
        for (DeviceApp app : Device.listApps()) {
            String icon = null;
            try {
                Drawable drawable = launcherIcon(packages, app.getPackageName());
                if (drawable == null) {
                    throw new PackageManager.NameNotFoundException(app.getPackageName());
                }
                int sourceWidth = Math.max(1, drawable.getIntrinsicWidth());
                int sourceHeight = Math.max(1, drawable.getIntrinsicHeight());
                float scale = EDGE / (float) Math.max(sourceWidth, sourceHeight);
                int width = Math.max(1, Math.round(sourceWidth * scale));
                int height = Math.max(1, Math.round(sourceHeight * scale));
                int left = (EDGE - width) / 2;
                int top = (EDGE - height) / 2;
                Bitmap bitmap = Bitmap.createBitmap(EDGE, EDGE, Bitmap.Config.ARGB_8888);
                try {
                    drawable.setBounds(left, top, left + width, top + height);
                    drawable.draw(new Canvas(bitmap));
                    ByteArrayOutputStream png = new ByteArrayOutputStream();
                    if (bitmap.compress(Bitmap.CompressFormat.PNG, 100, png)) {
                        icon = Base64.encodeToString(png.toByteArray(), Base64.NO_WRAP);
                    }
                } finally {
                    bitmap.recycle();
                }
            } catch (PackageManager.NameNotFoundException | RuntimeException ignored) {
                // Keep the app launchable when its icon is unavailable.
            }
            Ln.dataLine("MIRAVRYN_APP [" + JSONObject.quote(app.getName()) + ","
                    + JSONObject.quote(app.getPackageName()) + "," + (icon == null ? "null" : JSONObject.quote(icon)) + "]");
        }
        Ln.dataLine("MIRAVRYN_APP_END");
    }

    private static Drawable launcherIcon(PackageManager packages, String packageName) throws PackageManager.NameNotFoundException {
        Intent launch = packages.getLaunchIntentForPackage(packageName);
        ResolveInfo activity = launch == null ? null : packages.resolveActivity(launch, 0);
        if (activity != null && activity.getIconResource() != 0) {
            return activity.loadIcon(packages);
        }
        if (packages.getApplicationInfo(packageName, 0).icon != 0) {
            return packages.getApplicationIcon(packageName);
        }
        return null;
    }
}
