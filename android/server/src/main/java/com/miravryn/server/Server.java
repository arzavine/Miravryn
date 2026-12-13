/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`Server.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server;

import com.miravryn.server.audio.AudioStream;
import com.miravryn.server.control.ControlChannel;
import com.miravryn.server.control.Controller;
import com.miravryn.server.device.Streamer;
import com.miravryn.server.util.CapabilityEnumerator;
import com.miravryn.server.util.IO;
import com.miravryn.server.util.Ln;
import com.miravryn.server.video.ScreenCapture;
import com.miravryn.server.video.SurfaceCapture;
import com.miravryn.server.video.NewDisplayCapture;
import com.miravryn.server.video.CameraCapture;
import com.miravryn.server.video.VideoSource;
import com.miravryn.server.video.SurfaceEncoder;

import android.annotation.SuppressLint;
import android.os.Build;
import android.os.Looper;
import android.system.Os;

import java.io.File;
import java.io.IOException;
import java.lang.reflect.Field;
import java.util.concurrent.atomic.AtomicBoolean;

public final class Server {

    public static final String MIRAVRYN_SERVER_VERSION = BuildConfig.VERSION_NAME;
    public static final String PROTOCOL_COMPAT_VERSION = "5.0.1";
    public static final String SERVER_PATH;

    static {
        String cp = System.getProperty("java.class.path");
        if (cp != null && !cp.isEmpty()) {
            String[] classPaths = cp.split(File.pathSeparator);
            SERVER_PATH = classPaths[0];
        } else {
            SERVER_PATH = "";
        }
    }

    private Server() {
    }

    @SuppressLint("DiscouragedPrivateApi")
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

    @SuppressWarnings("deprecation")
    private static void dropRootPrivileges() {
        try {
            if (Os.getuid() == 0) {
                Os.setuid(2000);
            }
        } catch (Exception e) {
            Ln.w("Cannot set UID to 2000", e);
        }
    }

    public static void main(String... args) {
        int status = 0;
        try {
            internalMain(args);
        } catch (Throwable t) {
            Ln.e(t.getMessage() != null ? t.getMessage() : t.getClass().getName(), t);
            status = 1;
        } finally {
            System.exit(status);
        }
    }

    private static void internalMain(String... args) throws Exception {
        Thread.UncaughtExceptionHandler defaultHandler = Thread.getDefaultUncaughtExceptionHandler();
        Thread.setDefaultUncaughtExceptionHandler((t, e) -> {
            Ln.e("Exception on thread " + t, e);
            if (defaultHandler != null) {
                defaultHandler.uncaughtException(t, e);
            }
        });

        dropRootPrivileges();
        prepareMainLooper();

        Options options = Options.parse(PROTOCOL_COMPAT_VERSION, args);

        Ln.disableSystemStreams();
        Ln.initLogLevel(options.getLogLevel());

        Ln.i("Miravryn server " + MIRAVRYN_SERVER_VERSION
                + " (protocol=" + PROTOCOL_COMPAT_VERSION + ") | Device: ["
                + Build.MANUFACTURER + "] " + Build.BRAND + " " + Build.MODEL
                + " (Android " + Build.VERSION.RELEASE + ", API " + Build.VERSION.SDK_INT + ")");

        Workarounds.apply();

        if (options.isListMode()) {
            if (options.getCleanup()) {
                CleanUp.unlinkSelf();
            }
            if (options.getListEncoders()) {
                Ln.i(CapabilityEnumerator.buildVideoEncoderListMessage());
                Ln.i(CapabilityEnumerator.buildAudioEncoderListMessage());
            }
            if (options.getListDisplays()) {
                Ln.i(CapabilityEnumerator.buildDisplayListMessage());
            }
            if (options.getListCameras() || options.getListCameraSizes()) {
                Ln.i(CapabilityEnumerator.buildCameraListMessage(options.getListCameraSizes()));
            }
            if (options.getListApps()) {
                Ln.i(CapabilityEnumerator.buildAppListMessage());
            }
            if (options.getListAppCatalog()) {
                com.miravryn.server.util.AppCatalog.print();
            }
            return;
        }

        if (options.isBootstrapProbe()) {
            if (options.getCleanup()) {
                CleanUp.unlinkSelf();
            }
            try (BootstrapTunnel tunnel = BootstrapTunnel.open(
                    options.getScid(), options.isTunnelForward(), options.getSendDummyByte())) {
                if (options.getSendDeviceMeta()) {
                    tunnel.sendDeviceMeta(Build.MODEL);
                }
                tunnel.awaitClientClose(2000);
                Ln.i("Bootstrap tunnel verified (scid=" + String.format("%08x", options.getScid())
                        + ", forward=" + options.isTunnelForward() + ")");
            }
            return;
        }

        if (options.getVideoSource() == VideoSource.CAMERA && Build.VERSION.SDK_INT < AndroidVersions.API_31_ANDROID_12) {
            if (options.getCleanup()) {
                CleanUp.unlinkSelf();
            }
            throw new IllegalArgumentException("Camera capture requires Android 12+");
        }
        if (options.getNewDisplay() != null && Build.VERSION.SDK_INT < AndroidVersions.API_29_ANDROID_10) {
            if (options.getCleanup()) {
                CleanUp.unlinkSelf();
            }
            throw new IllegalArgumentException("Virtual display requires Android 10+");
        }

        if (!options.getVideo() && !options.getAudio() && !options.getControl()) {
            if (options.getCleanup()) {
                CleanUp.unlinkSelf();
            }
            throw new IllegalStateException("At least video, audio, or control must be enabled");
        }

        CleanUp cleanUp = null;
        if (options.getCleanup()
                || options.getStayAwake()
                || options.getShowTouches()
                || options.getScreenOffTimeout() != -1
                || options.getPowerOffScreenOnClose()
                || options.getControl()) {
            cleanUp = CleanUp.start(options);
        }

        boolean control = options.getControl();
        boolean video = options.getVideo();

        BootstrapTunnel tunnel = BootstrapTunnel.open(
                options.getScid(), options.isTunnelForward(), video, options.getAudio(), control, options.getSendDummyByte());
        AtomicBoolean fatalError = new AtomicBoolean(false);
        SurfaceEncoder encoder = null;
        Controller controller = null;
        AudioStream audio = options.getAudio() ? new AudioStream(options, new Streamer(tunnel.getAudioFileDescriptor(),
                options.getAudioCodec(), options.getSendStreamMeta(), options.getSendFrameMeta())) : null;
        Thread videoThread = null;
        try {
            if (options.getSendDeviceMeta()) {
                tunnel.sendDeviceMeta(Build.MODEL);
            }

            if (control) {
                ControlChannel controlChannel = tunnel.getControlChannel();
                controller = new Controller(controlChannel, cleanUp, options);
            }

            if (video) {
                Streamer videoStreamer = new Streamer(
                        tunnel.getFileDescriptor(),
                        options.getVideoCodec(),
                        options.getSendStreamMeta(),
                        options.getSendFrameMeta());
                SurfaceCapture capture;
                if (options.getVideoSource() == VideoSource.CAMERA) {
                    capture = new CameraCapture(options);
                } else if (options.getNewDisplay() != null) {
                    capture = new NewDisplayCapture(controller, options);
                } else {
                    capture = new ScreenCapture(options.getDisplayId(), controller, options);
                }
                if (controller != null) {
                    controller.setCapture(capture);
                }
                encoder = new SurfaceEncoder(capture, videoStreamer, options);
                if (controller != null) {
                    controller.setCaptureControl(encoder.getCaptureControl());
                }
            }

            final SurfaceEncoder activeEncoder = encoder;
            final Controller activeController = controller;

            Thread stdinWatcher = new Thread(() -> {
                try {
                    while (System.in.read() != -1) {
                        // Wait until desktop closes ADB shell stream
                    }
                } catch (IOException ignored) {
                } finally {
                    if (activeEncoder != null) {
                        activeEncoder.stop();
                    }
                    if (activeController != null) {
                        activeController.stop();
                    }
                    if (audio != null) {
                        audio.stop();
                    }
                    Looper mainLooper = Looper.getMainLooper();
                    if (mainLooper != null) {
                        mainLooper.quitSafely();
                    }
                }
            }, "miravryn-stdin-eof");
            stdinWatcher.setDaemon(true);
            stdinWatcher.start();

            if (activeController != null) {
                activeController.start(isFatal -> {
                    if (isFatal) {
                        fatalError.set(true);
                    }
                    if (activeEncoder != null) {
                        activeEncoder.stop();
                    }
                    Looper mainLooper = Looper.getMainLooper();
                    if (mainLooper != null) {
                        mainLooper.quitSafely();
                    }
                });
            }

            if (audio != null) {
                audio.start(audioError -> {
                    tunnel.finishAudio();
                    if (!video) {
                        if (audioError) {
                            fatalError.set(true);
                        }
                        Looper.getMainLooper().quitSafely();
                    }
                });
            }

            if (activeEncoder != null) {
                videoThread = new Thread(() -> {
                    Looper.prepare();
                    try {
                        activeEncoder.run();
                    } catch (IOException e) {
                        if (!IO.isBrokenPipe(e)) {
                            Ln.e("Video encoding error", e);
                            fatalError.set(true);
                        }
                    } catch (Throwable t) {
                        Ln.e(t.getMessage() != null ? t.getMessage() : t.getClass().getName(), t);
                        fatalError.set(true);
                    } finally {
                        Ln.d("Screen streaming stopped");
                        if (activeController != null) {
                            activeController.stop();
                        }
                        Looper mainLooper = Looper.getMainLooper();
                        if (mainLooper != null) {
                            mainLooper.quitSafely();
                        }
                    }
                }, "video");
                videoThread.start();
            }

            Looper.loop();
        } finally {
            if (cleanUp != null) {
                cleanUp.interrupt();
            }
            if (encoder != null) {
                encoder.stop();
            }
            if (controller != null) {
                controller.stop();
            }
            if (audio != null) {
                audio.stop();
            }
            try {
                tunnel.shutdown();
            } catch (IOException ignored) {
            }
            if (audio != null) {
                try {
                    audio.join();
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                }
            }
            if (videoThread != null) {
                try {
                    videoThread.join(3000);
                } catch (InterruptedException ignored) {
                    Thread.currentThread().interrupt();
                }
            }
            if (controller != null) {
                try {
                    controller.join();
                } catch (InterruptedException ignored) {
                    Thread.currentThread().interrupt();
                }
            }
            if (cleanUp != null) {
                try {
                    cleanUp.join();
                } catch (InterruptedException ignored) {
                    Thread.currentThread().interrupt();
                }
            }
            tunnel.close();
        }

        if (fatalError.get()) {
            throw new IllegalStateException("Miravryn session terminated with fatal error");
        }
    }
}
