/*
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */
package com.miravryn.server;

import com.miravryn.server.util.Ln;

import android.annotation.SuppressLint;
import android.app.DownloadManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.IBinder;
import android.os.Looper;
import android.os.Process;
import android.os.SystemClock;
import android.provider.Settings;

import java.io.BufferedReader;
import java.io.File;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * Stdin/stdout bidirectional Android status-bar notification helper invoked over
 * {@code app_process} during desktop-to-device file transfers and APK installs.
 */
@SuppressLint("PrivateApi,DiscouragedPrivateApi,BlockedPrivateApi")
public final class TransferNotifier {

    static final String CHANNEL_PROGRESS = "miravryn_xfer_progress_v2";
    static final String CHANNEL_RESULT = "miravryn_xfer_result_v2";
    static final String FALLBACK_CHANNEL = "shell_cmd";
    static final String PROG_TAG_PREFIX = "miravryn_xfer_prog_";
    static final String DONE_TAG_PREFIX = "miravryn_xfer_done_";
    static final String ACTION_CANCEL_TRANSFER = "com.miravryn.action.CANCEL_TRANSFER";
    static final String EXTRA_TRANSFER_ID = "miravryn_transfer_id";
    static final String SUBST_APP_NAME_EXTRA = "android.substName";
    static final String APP_BRAND_NAME = "Miravryn";

    private static final int COLOR_SAPPHIRE = 0xFF2563EB;
    private static final int COLOR_GLACIER = 0xFF38BDF8;
    private static final int COLOR_MUTED = 0xFF94A3B8;
    private static final int COLOR_ROSE = 0xFFFB7185;
    private static final long MIN_RESULT_GAP_MS = 260L;
    private static final long CANCEL_BANNER_TIMEOUT_MS = 4000L;

    public static final class ParsedCommand {
        public final String verb;
        public final String[] fields;

        ParsedCommand(String verb, String[] fields) {
            this.verb = verb;
            this.fields = fields;
        }
    }

    private static final class BrandIcons {
        final Bitmap largeLogo;
        final Bitmap smallStatus;

        BrandIcons(Bitmap largeLogo, Bitmap smallStatus) {
            this.largeLogo = largeLogo;
            this.smallStatus = smallStatus;
        }

        static BrandIcons load() {
            return new BrandIcons(
                    decodeAssetBitmap("assets/miravryn_logo.png"),
                    decodeAssetBitmap("assets/miravryn_status_icon.png"));
        }

        private static Bitmap decodeAssetBitmap(String entryPath) {
            try {
                ClassLoader cl = TransferNotifier.class.getClassLoader();
                if (cl != null) {
                    try (InputStream clStream = cl.getResourceAsStream(entryPath)) {
                        if (clStream != null) {
                            Bitmap bmp = BitmapFactory.decodeStream(clStream);
                            if (bmp != null) {
                                return bmp;
                            }
                        }
                    }
                }
            } catch (Throwable ignored) {
            }

            String cp = System.getProperty("java.class.path");
            if (cp != null && !cp.isEmpty()) {
                for (String jar : cp.split(File.pathSeparator)) {
                    if (jar.isEmpty()) {
                        continue;
                    }
                    try (ZipFile zip = new ZipFile(jar)) {
                        ZipEntry entry = zip.getEntry(entryPath);
                        if (entry != null) {
                            try (InputStream zis = zip.getInputStream(entry)) {
                                Bitmap bmp = BitmapFactory.decodeStream(zis);
                                if (bmp != null) {
                                    return bmp;
                                }
                            }
                        }
                    } catch (Throwable ignored) {
                    }
                }
            }
            return null;
        }
    }

    private TransferNotifier() {
    }

    public static void main(String... args) {
        NotificationBackend backend = null;
        EventLogCancelWatcher cancelWatcher = null;
        Map<Long, Long> activeProgressPostMs = new ConcurrentHashMap<>();
        try {
            prepareMainLooper();
            Workarounds.apply();

            boolean dismissOnly = hasArg(args, "--dismiss-stdin");

            // Load embedded Miravryn icons BEFORE deleting the temporary notifier JAR from disk.
            BrandIcons icons = BrandIcons.load();
            unlinkJarIfRequested(args);

            backend = NotificationBackend.connect();
            String progressCh = CHANNEL_PROGRESS;
            String resultCh = CHANNEL_RESULT;
            if (!dismissOnly && !backend.ensureChannels(progressCh, resultCh)) {
                progressCh = FALLBACK_CHANNEL;
                resultCh = FALLBACK_CHANNEL;
            }

            NotificationBackend finalBackend = backend;
            if (!dismissOnly) {
                cancelWatcher = EventLogCancelWatcher.start(id -> {
                    if (activeProgressPostMs.remove(id) != null) {
                        finalBackend.cancel(progressTagForTransfer(id), progressIdForTransfer(id));
                    }
                    synchronized (System.out) {
                        System.out.println("CANCEL_REQ\t" + id);
                        System.out.flush();
                    }
                });
            }

            BufferedReader reader = new BufferedReader(
                    new InputStreamReader(System.in, StandardCharsets.UTF_8));
            String line;
            while ((line = reader.readLine()) != null) {
                ParsedCommand cmd = parseCommandLine(line);
                if (cmd == null) {
                    continue;
                }
                if ("QUIT".equals(cmd.verb)) {
                    break;
                }
                handleCommand(
                        backend,
                        icons,
                        activeProgressPostMs,
                        cmd,
                        progressCh,
                        resultCh);
            }
        } catch (Throwable t) {
            Ln.w("TransferNotifier terminated with error: " + t.getMessage());
        } finally {
            if (cancelWatcher != null) {
                cancelWatcher.stop();
            }
            if (backend != null) {
                clearActiveProgressNotifications(backend, activeProgressPostMs);
            }
        }
    }

    private static void clearActiveProgressNotifications(
            NotificationBackend backend,
            Map<Long, Long> activeProgressPostMs) {
        for (Long id : activeProgressPostMs.keySet()) {
            if (id != null) {
                backend.cancel(progressTagForTransfer(id), progressIdForTransfer(id));
            }
        }
        activeProgressPostMs.clear();
    }

    static boolean hasArg(String[] args, String flag) {
        if (args == null) {
            return false;
        }
        for (String a : args) {
            if (flag.equals(a)) {
                return true;
            }
        }
        return false;
    }

    static void unlinkJarIfRequested(String[] args) {
        String path = extractUnlinkJarArg(args);
        if (path != null && !path.isEmpty()) {
            try {
                //noinspection ResultOfMethodCallIgnored
                new File(path).delete();
            } catch (Throwable ignored) {
            }
        }
    }

    static String extractUnlinkJarArg(String[] args) {
        if (args == null) {
            return null;
        }
        for (int i = 0; i < args.length; i++) {
            String a = args[i];
            if ("--unlink-jar".equals(a) && i + 1 < args.length) {
                return args[i + 1];
            }
            if (a != null && a.startsWith("--unlink-jar=")) {
                return a.substring("--unlink-jar=".length());
            }
        }
        return null;
    }

    static ParsedCommand parseCommandLine(String line) {
        if (line == null) {
            return null;
        }
        String trimmed = line.trim();
        if (trimmed.isEmpty()) {
            return null;
        }
        String[] parts = line.split("\t", -1);
        if (parts.length == 0 || parts[0].isEmpty()) {
            return null;
        }
        String[] fields = Arrays.copyOfRange(parts, 1, parts.length);
        return new ParsedCommand(parts[0].trim(), fields);
    }

    /**
     * Parses Android {@code logcat -b events} lines for Miravryn progress-notification
     * {@code notification_action_clicked} taps or user swipe/clear {@code notification_canceled}
     * (reasons 2 = user cancel, 3 = cancel all), returning the transfer ID when triggered by user.
     */
    static Long parseCancelEventLine(String line) {
        if (line == null || line.isEmpty()) {
            return null;
        }
        int prefixIdx = line.indexOf(PROG_TAG_PREFIX);
        if (prefixIdx < 0) {
            return null;
        }
        int idStart = prefixIdx + PROG_TAG_PREFIX.length();
        int idEnd = idStart;
        while (idEnd < line.length() && Character.isDigit(line.charAt(idEnd))) {
            idEnd++;
        }
        if (idEnd == idStart) {
            return null;
        }
        long id;
        try {
            id = Long.parseLong(line.substring(idStart, idEnd));
        } catch (NumberFormatException e) {
            return null;
        }

        if (line.contains("notification_action_clicked")) {
            return id;
        }
        if (line.contains("notification_canceled")) {
            int bracket = line.indexOf('[', idEnd);
            // Key ends at ',' before the numeric reason field in `[key,reason,...]`
            int commaAfterKey = line.indexOf(',', idEnd);
            if (commaAfterKey > 0 && (bracket < 0 || commaAfterKey > bracket)) {
                int rStart = commaAfterKey + 1;
                int rEnd = rStart;
                while (rEnd < line.length() && Character.isDigit(line.charAt(rEnd))) {
                    rEnd++;
                }
                if (rEnd > rStart) {
                    int reason = Integer.parseInt(line.substring(rStart, rEnd));
                    if (reason == 2 || reason == 3) {
                        return id;
                    }
                }
            }
        }
        return null;
    }

    static int progressIdForTransfer(long transferId) {
        long mod = Math.abs(transferId) % 5000L;
        return 4100 + (int) mod;
    }

    static int resultIdForTransfer(long transferId) {
        long mod = Math.abs(transferId) % 5000L;
        return 9100 + (int) mod;
    }

    static String progressTagForTransfer(long transferId) {
        return PROG_TAG_PREFIX + transferId;
    }

    static String resultTagForTransfer(long transferId) {
        return DONE_TAG_PREFIX + transferId;
    }

    static boolean isDownloadsLocation(String destPath) {
        if (destPath == null || destPath.isEmpty()) {
            return true;
        }
        String lower = destPath.trim().toLowerCase(Locale.ROOT);
        return lower.equals("/sdcard/download")
                || lower.startsWith("/sdcard/download/")
                || lower.equals("/sdcard/downloads")
                || lower.startsWith("/sdcard/downloads/")
                || lower.equals("/storage/emulated/0/download")
                || lower.startsWith("/storage/emulated/0/download/")
                || lower.equals("/storage/self/primary/download")
                || lower.startsWith("/storage/self/primary/download/");
    }

    static String extractRelativeDir(String destPath) {
        if (destPath == null || destPath.isEmpty()) {
            return "Download";
        }
        String p = destPath.trim();
        String[] prefixes = {
                "/storage/emulated/0/",
                "/storage/self/primary/",
                "/sdcard/"
        };
        for (String prefix : prefixes) {
            if (p.toLowerCase(Locale.ROOT).startsWith(prefix)) {
                p = p.substring(prefix.length());
                break;
            }
        }
        int lastSlash = p.lastIndexOf('/');
        if (lastSlash > 0) {
            return p.substring(0, lastSlash);
        }
        if (lastSlash == 0) {
            return "";
        }
        return p.isEmpty() ? "Download" : p;
    }

    static Intent buildOpenLocationIntent(boolean isApk, String destPath) {
        if (isApk) {
            Intent appIntent = new Intent(Settings.ACTION_MANAGE_APPLICATIONS_SETTINGS);
            appIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP);
            return appIntent;
        }
        if (isDownloadsLocation(destPath)) {
            Intent dlIntent = new Intent(DownloadManager.ACTION_VIEW_DOWNLOADS);
            dlIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP);
            return dlIntent;
        }
        String relDir = extractRelativeDir(destPath);
        String encoded = Uri.encode(relDir);
        Uri uri = Uri.parse("content://com.android.externalstorage.documents/document/primary%3A" + encoded);
        Intent dirIntent = new Intent(Intent.ACTION_VIEW);
        dirIntent.setDataAndType(uri, "vnd.android.document/directory");
        dirIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION);
        return dirIntent;
    }

    static Intent buildCancelBroadcastIntent(long transferId) {
        Intent cancelIntent = new Intent(ACTION_CANCEL_TRANSFER);
        cancelIntent.setPackage(FakeContext.PACKAGE_NAME);
        cancelIntent.putExtra(EXTRA_TRANSFER_ID, transferId);
        return cancelIntent;
    }

    private static void handleCommand(
            NotificationBackend backend,
            BrandIcons icons,
            Map<Long, Long> activeProgressPostMs,
            ParsedCommand cmd,
            String progressChannel,
            String resultChannel) {
        if ("DISMISS".equals(cmd.verb)) {
            if (cmd.fields.length >= 2) {
                try {
                    backend.cancel(
                            cmd.fields[0].trim(),
                            Integer.parseInt(cmd.fields[1].trim()));
                } catch (NumberFormatException ignored) {
                }
            }
            return;
        }
        if (cmd.fields.length < 1) {
            return;
        }
        long id;
        try {
            id = Long.parseLong(cmd.fields[0].trim());
        } catch (NumberFormatException e) {
            return;
        }
        int progId = progressIdForTransfer(id);
        String progTag = progressTagForTransfer(id);
        int doneId = resultIdForTransfer(id);
        String doneTag = resultTagForTransfer(id);

        switch (cmd.verb) {
            case "PROGRESS": {
                if (cmd.fields.length < 5) {
                    return;
                }
                int pct = parseClampedInt(cmd.fields[1], 0, 0, 100);
                boolean indeterminate = "1".equals(cmd.fields[2].trim());
                String fileName = cmd.fields[3];
                String metrics = cmd.fields[4];
                Notification n = buildProgressNotification(
                        progressChannel,
                        icons,
                        id,
                        progId,
                        pct,
                        indeterminate,
                        fileName,
                        metrics);
                backend.post(progTag, progId, n);
                activeProgressPostMs.put(id, SystemClock.elapsedRealtime());
                break;
            }
            case "COMPLETE": {
                if (cmd.fields.length < 5) {
                    return;
                }
                boolean isApk = "1".equals(cmd.fields[1].trim());
                String fileName = cmd.fields[2];
                String detail = cmd.fields[3];
                String destPath = cmd.fields[4];

                backend.cancel(progTag, progId);
                awaitResultRateLimitWindow(activeProgressPostMs.remove(id));

                Notification n = buildCompleteNotification(
                        resultChannel,
                        icons,
                        id,
                        doneId,
                        isApk,
                        fileName,
                        detail,
                        destPath);
                backend.post(doneTag, doneId, n);
                break;
            }
            case "FAILED": {
                if (cmd.fields.length < 3) {
                    return;
                }
                String fileName = cmd.fields[1];
                String errText = cmd.fields[2];

                backend.cancel(progTag, progId);
                awaitResultRateLimitWindow(activeProgressPostMs.remove(id));

                Notification n = buildFailedNotification(resultChannel, icons, id, fileName, errText);
                backend.post(doneTag, doneId, n);
                break;
            }
            case "CANCEL": {
                backend.cancel(progTag, progId);
                awaitResultRateLimitWindow(activeProgressPostMs.remove(id));
                if (cmd.fields.length >= 2 && !cmd.fields[1].trim().isEmpty()) {
                    Notification n = buildCancelledNotification(
                            resultChannel,
                            icons,
                            id,
                            cmd.fields[1].trim());
                    backend.post(doneTag, doneId, n);
                }
                break;
            }
            default:
                break;
        }
    }

    private static void awaitResultRateLimitWindow(Long lastProgressMs) {
        if (lastProgressMs == null) {
            return;
        }
        long elapsed = SystemClock.elapsedRealtime() - lastProgressMs;
        long remain = MIN_RESULT_GAP_MS - elapsed;
        if (remain > 0) {
            SystemClock.sleep(remain);
        }
    }

    private static int parseClampedInt(String s, int fallback, int min, int max) {
        try {
            int val = Integer.parseInt(s.trim());
            return Math.max(min, Math.min(max, val));
        } catch (NumberFormatException e) {
            return fallback;
        }
    }

    @SuppressWarnings("deprecation")
    private static Notification.Builder newBrandBuilder(
            String channelId,
            BrandIcons icons,
            long transferId,
            int fallbackSmallIconRes,
            int accentColor) {
        Context ctx = FakeContext.get();
        Notification.Builder b = (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O)
                ? new Notification.Builder(ctx, channelId)
                : new Notification.Builder(ctx);

        Bundle extras = new Bundle();
        extras.putString(SUBST_APP_NAME_EXTRA, APP_BRAND_NAME);
        b.addExtras(extras);

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.KITKAT_WATCH) {
            // Keep each transfer in its own notification group so Android's
            // auto-bundler does not collapse active progress behind prior items.
            b.setGroup("miravryn_xfer_grp_" + transferId);
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M && icons.smallStatus != null) {
            b.setSmallIcon(Icon.createWithBitmap(icons.smallStatus));
        } else {
            b.setSmallIcon(fallbackSmallIconRes);
        }
        if (icons.largeLogo != null) {
            b.setLargeIcon(icons.largeLogo);
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) {
            b.setColor(accentColor);
        }
        return b;
    }

    @SuppressWarnings("deprecation")
    private static Notification buildProgressNotification(
            String channelId,
            BrandIcons icons,
            long transferId,
            int requestCode,
            int pct,
            boolean indeterminate,
            String fileName,
            String metrics) {
        String title = indeterminate
                ? "Installing APK"
                : String.format(Locale.ROOT, "Receiving · %d%%", pct);

        Notification.Builder b = newBrandBuilder(
                channelId,
                icons,
                transferId,
                android.R.drawable.stat_sys_download,
                COLOR_SAPPHIRE)
                .setContentTitle(title)
                .setContentText(fileName)
                .setSubText(metrics)
                .setProgress(100, pct, indeterminate)
                .setOngoing(true)
                .setOnlyAlertOnce(true);

        try {
            Intent cancelIntent = buildCancelBroadcastIntent(transferId);
            int flags = PendingIntent.FLAG_UPDATE_CURRENT;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                flags |= PendingIntent.FLAG_IMMUTABLE;
            }
            PendingIntent cancelPi = PendingIntent.getBroadcast(
                    FakeContext.get(),
                    requestCode,
                    cancelIntent,
                    flags);
            if (cancelPi != null) {
                Notification.Action cancelAction;
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    cancelAction = new Notification.Action.Builder(null, "Cancel", cancelPi).build();
                } else {
                    cancelAction = new Notification.Action.Builder(0, "Cancel", cancelPi).build();
                }
                b.addAction(cancelAction);
            }
        } catch (Throwable t) {
            Ln.w("Could not attach Cancel action: " + t.getMessage());
        }
        return b.build();
    }

    @SuppressWarnings("deprecation")
    private static Notification buildCompleteNotification(
            String channelId,
            BrandIcons icons,
            long transferId,
            int requestCode,
            boolean isApk,
            String fileName,
            String detail,
            String destPath) {
        String title = isApk ? "APK installed" : "File received";
        String openLabel = isApk ? "View Apps" : "Open Folder";
        String bigBody = fileName + "\n" + detail;

        Notification.Builder b = newBrandBuilder(
                channelId,
                icons,
                transferId,
                android.R.drawable.stat_sys_download_done,
                COLOR_GLACIER)
                .setContentTitle(title)
                .setContentText(fileName)
                .setSubText(detail)
                .setStyle(new Notification.BigTextStyle().bigText(bigBody))
                .setProgress(0, 0, false)
                .setOngoing(false)
                .setAutoCancel(true);

        try {
            Intent target = buildOpenLocationIntent(isApk, destPath);
            int flags = PendingIntent.FLAG_UPDATE_CURRENT;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                flags |= PendingIntent.FLAG_IMMUTABLE;
            }
            PendingIntent pi = PendingIntent.getActivity(
                    FakeContext.get(),
                    requestCode,
                    target,
                    flags);
            if (pi != null) {
                b.setContentIntent(pi);
                Notification.Action openAction;
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    openAction = new Notification.Action.Builder(null, openLabel, pi).build();
                } else {
                    openAction = new Notification.Action.Builder(0, openLabel, pi).build();
                }
                b.addAction(openAction);
            }
        } catch (Throwable t) {
            Ln.w("Could not attach open PendingIntent: " + t.getMessage());
        }
        return b.build();
    }

    private static Notification buildCancelledNotification(
            String channelId,
            BrandIcons icons,
            long transferId,
            String fileName) {
        Notification.Builder b = newBrandBuilder(
                channelId,
                icons,
                transferId,
                android.R.drawable.stat_sys_download_done,
                COLOR_MUTED)
                .setContentTitle("Transfer cancelled")
                .setContentText(fileName)
                .setOngoing(false)
                .setAutoCancel(true);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            b.setTimeoutAfter(CANCEL_BANNER_TIMEOUT_MS);
        }
        return b.build();
    }

    private static Notification buildFailedNotification(
            String channelId,
            BrandIcons icons,
            long transferId,
            String fileName,
            String errText) {
        String body = fileName + "\n" + errText;
        return newBrandBuilder(
                channelId,
                icons,
                transferId,
                android.R.drawable.stat_notify_error,
                COLOR_ROSE)
                .setContentTitle("Transfer failed")
                .setContentText(fileName)
                .setStyle(new Notification.BigTextStyle().bigText(body))
                .setOngoing(false)
                .setAutoCancel(true)
                .build();
    }

    private static void prepareMainLooper() {
        Looper.prepare();
        synchronized (Looper.class) {
            try {
                Field field = Looper.class.getDeclaredField("sMainLooper");
                field.setAccessible(true);
                field.set(null, Looper.myLooper());
            } catch (ReflectiveOperationException e) {
                throw new AssertionError(e);
            }
        }
    }

    private interface CancelCallback {
        void onCancelRequested(long transferId);
    }

    private static final class EventLogCancelWatcher {
        private final java.lang.Process proc;
        private final Thread thread;
        private volatile boolean stopped;

        private EventLogCancelWatcher(java.lang.Process proc, Thread thread) {
            this.proc = proc;
            this.thread = thread;
        }

        static EventLogCancelWatcher start(CancelCallback cb) {
            try {
                ProcessBuilder pb = new ProcessBuilder(
                        "logcat",
                        "-b", "events",
                        "-v", "brief",
                        "-T", "1",
                        "-s", "notification_action_clicked", "notification_canceled");
                pb.redirectErrorStream(true);
                java.lang.Process p = pb.start();
                EventLogCancelWatcher[] holder = new EventLogCancelWatcher[1];
                Thread t = new Thread(() -> {
                    try (BufferedReader br = new BufferedReader(
                            new InputStreamReader(p.getInputStream(), StandardCharsets.UTF_8))) {
                        String line;
                        while ((line = br.readLine()) != null) {
                            EventLogCancelWatcher w = holder[0];
                            if (w != null && w.stopped) {
                                break;
                            }
                            Long cancelId = parseCancelEventLine(line);
                            if (cancelId != null) {
                                cb.onCancelRequested(cancelId);
                            }
                        }
                    } catch (Throwable ignored) {
                    }
                }, "miravryn-cancel-events");
                t.setDaemon(true);
                EventLogCancelWatcher watcher = new EventLogCancelWatcher(p, t);
                holder[0] = watcher;
                t.start();
                return watcher;
            } catch (Throwable t) {
                Ln.w("Could not start event-log cancel watcher: " + t.getMessage());
                return null;
            }
        }

        void stop() {
            stopped = true;
            try {
                proc.destroyForcibly();
            } catch (Throwable ignored) {
            }
            thread.interrupt();
        }
    }

    private static final class NotificationBackend {
        private final Object service;
        private final Method enqueueMethod;
        private final Method cancelMethod5;
        private final Method cancelMethod4;
        private final Method createChannelsMethod;

        private NotificationBackend(
                Object service,
                Method enqueueMethod,
                Method cancelMethod5,
                Method cancelMethod4,
                Method createChannelsMethod) {
            this.service = service;
            this.enqueueMethod = enqueueMethod;
            this.cancelMethod5 = cancelMethod5;
            this.cancelMethod4 = cancelMethod4;
            this.createChannelsMethod = createChannelsMethod;
        }

        static NotificationBackend connect() throws Exception {
            Method getService = Class.forName("android.os.ServiceManager")
                    .getDeclaredMethod("getService", String.class);
            IBinder binder = (IBinder) getService.invoke(null, Context.NOTIFICATION_SERVICE);
            Class<?> nmClass = Class.forName("android.app.INotificationManager");
            Method asInterface = Class.forName("android.app.INotificationManager$Stub")
                    .getMethod("asInterface", IBinder.class);
            Object service = asInterface.invoke(null, binder);

            Method enqueue = nmClass.getMethod(
                    "enqueueNotificationWithTag",
                    String.class,
                    String.class,
                    String.class,
                    int.class,
                    Notification.class,
                    int.class);

            Method cancel5 = null;
            Method cancel4 = null;
            try {
                cancel5 = nmClass.getMethod(
                        "cancelNotificationWithTag",
                        String.class,
                        String.class,
                        String.class,
                        int.class,
                        int.class);
            } catch (NoSuchMethodException ignored) {
                cancel4 = nmClass.getMethod(
                        "cancelNotificationWithTag",
                        String.class,
                        String.class,
                        int.class,
                        int.class);
            }

            Method createCh = null;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                try {
                    Class<?> sliceClass = Class.forName("android.content.pm.ParceledListSlice");
                    createCh = nmClass.getMethod(
                            "createNotificationChannelsForPackage",
                            String.class,
                            int.class,
                            sliceClass);
                } catch (Throwable ignored) {
                    createCh = null;
                }
            }
            return new NotificationBackend(service, enqueue, cancel5, cancel4, createCh);
        }

        boolean ensureChannels(String progressChannelId, String resultChannelId) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
                return true;
            }
            if (createChannelsMethod == null) {
                return false;
            }
            try {
                NotificationChannel progress = new NotificationChannel(
                        progressChannelId,
                        "Miravryn Transfer Progress",
                        NotificationManager.IMPORTANCE_DEFAULT);
                progress.setDescription("Active file transfer progress from Miravryn desktop");
                progress.setSound(null, null);
                progress.enableVibration(false);
                progress.setShowBadge(false);

                NotificationChannel result = new NotificationChannel(
                        resultChannelId,
                        "Miravryn Transfers",
                        NotificationManager.IMPORTANCE_HIGH);
                result.setDescription("Completed and failed file transfers from Miravryn desktop");
                result.setSound(null, null);
                result.enableVibration(false);

                Class<?> sliceClass = Class.forName("android.content.pm.ParceledListSlice");
                Constructor<?> sliceCtor = sliceClass.getConstructor(List.class);
                Object slice = sliceCtor.newInstance(Arrays.asList(progress, result));
                createChannelsMethod.invoke(service, FakeContext.PACKAGE_NAME, Process.SHELL_UID, slice);
                return true;
            } catch (Throwable t) {
                Ln.w("Could not register Miravryn notification channels; using shell_cmd: " + t.getMessage());
                return false;
            }
        }

        void post(String tag, int id, Notification n) {
            try {
                enqueueMethod.invoke(
                        service,
                        FakeContext.PACKAGE_NAME,
                        FakeContext.PACKAGE_NAME,
                        tag,
                        id,
                        n,
                        0);
            } catch (Throwable t) {
                Ln.w("Notification post failed (" + tag + "): " + t.getMessage());
            }
        }

        void cancel(String tag, int id) {
            try {
                if (cancelMethod5 != null) {
                    cancelMethod5.invoke(
                            service,
                            FakeContext.PACKAGE_NAME,
                            FakeContext.PACKAGE_NAME,
                            tag,
                            id,
                            0);
                } else if (cancelMethod4 != null) {
                    cancelMethod4.invoke(
                            service,
                            FakeContext.PACKAGE_NAME,
                            tag,
                            id,
                            0);
                }
            } catch (Throwable t) {
                Ln.w("Notification cancel failed (" + tag + "): " + t.getMessage());
            }
        }
    }
}
