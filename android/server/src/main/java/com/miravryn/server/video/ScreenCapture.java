/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`video/ScreenCapture.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.video;

import com.miravryn.server.AndroidVersions;
import com.miravryn.server.Options;
import com.miravryn.server.model.Orientation;
import com.miravryn.server.opengl.AffineOpenGLFilter;
import com.miravryn.server.opengl.OpenGLRunner;
import com.miravryn.server.util.AffineMatrix;
import com.miravryn.server.control.PositionMapper;
import com.miravryn.server.display.DisplayMonitor;
import com.miravryn.server.model.ConfigurationException;
import com.miravryn.server.model.DisplayInfo;
import com.miravryn.server.model.DisplayProperties;
import com.miravryn.server.model.Size;
import com.miravryn.server.util.CapabilityEnumerator;
import com.miravryn.server.util.Ln;
import com.miravryn.server.wrappers.ServiceManager;
import com.miravryn.server.wrappers.SurfaceControl;

import android.graphics.Rect;
import android.hardware.display.VirtualDisplay;
import android.os.Build;
import android.os.IBinder;
import android.view.Surface;

import java.io.IOException;
import java.util.Locale;

public class ScreenCapture extends SurfaceCapture {

    private final int displayId;
    private final VirtualDisplayListener vdListener;
    private final Rect crop;
    private final float angle;
    private Orientation captureOrientation;
    private Orientation.Lock orientationLock;
    private VideoConstraints videoConstraints;
    private AffineMatrix transform;
    private OpenGLRunner glRunner;

    private DisplayInfo displayInfo;
    private Size videoSize;

    private final DisplayMonitor displayMonitor = new DisplayMonitor();

    private IBinder display;
    private VirtualDisplay virtualDisplay;

    public ScreenCapture(int displayId) {
        this(displayId, null);
    }

    public ScreenCapture(int displayId, VirtualDisplayListener vdListener) {
        this(displayId, vdListener, null);
    }

    public ScreenCapture(int displayId, VirtualDisplayListener vdListener, Options options) {
        this.displayId = displayId;
        this.vdListener = vdListener;
        crop = options == null ? null : options.getCrop();
        angle = options == null ? 0 : options.getAngle();
        captureOrientation = options == null ? Orientation.Orient0 : options.getCaptureOrientation();
        orientationLock = options == null ? Orientation.Lock.Unlocked : options.getCaptureOrientationLock();
    }

    protected void init(VideoConstraints videoConstraints) {
        this.videoConstraints = videoConstraints;
        displayMonitor.start(displayId, props ->
                getCaptureControl().reset(CaptureControl.RESET_REASON_DISPLAY_PROPERTIES_CHANGED));
    }

    public void prepare() throws ConfigurationException {
        displayInfo = ServiceManager.getDisplayManager().getDisplayInfo(displayId);
        if (displayInfo == null) {
            Ln.e("Display " + displayId + " not found\n" + CapabilityEnumerator.buildDisplayListMessage());
            throw new ConfigurationException("Unknown display id: " + displayId);
        }

        if ((displayInfo.getFlags() & DisplayInfo.FLAG_SUPPORTS_PROTECTED_BUFFERS) == 0) {
            Ln.w("Display doesn't have FLAG_SUPPORTS_PROTECTED_BUFFERS flag, mirroring can be restricted");
        }

        Size displaySize = displayInfo.getSize();
        int displayRotation = displayInfo.getRotation();
        displayMonitor.setSessionDisplayProperties(new DisplayProperties(displaySize, displayRotation));

        if (orientationLock == Orientation.Lock.LockedInitial) {
            orientationLock = Orientation.Lock.LockedValue;
            captureOrientation = Orientation.fromRotation(displayRotation);
        }
        VideoFilter filter = new VideoFilter(displaySize);
        if (crop != null) {
            filter.addCrop(crop, (displayRotation & 1) != 0);
        }
        filter.addOrientation(displayRotation, orientationLock != Orientation.Lock.Unlocked, captureOrientation);
        filter.addAngle(angle);
        transform = filter.getInverseTransform();
        videoSize = filter.getOutputSize().constrain(videoConstraints);
    }

    public void start(Surface surface) throws IOException {
        if (display != null) {
            SurfaceControl.destroyDisplay(display);
            display = null;
        }
        if (virtualDisplay != null) {
            virtualDisplay.release();
            virtualDisplay = null;
        }

        Size inputSize = videoSize;
        if (transform != null) {
            inputSize = displayInfo.getSize();
            glRunner = new OpenGLRunner(new AffineOpenGLFilter(transform));
            surface = glRunner.start(inputSize, videoSize, surface);
        }
        try {
            virtualDisplay = ServiceManager.getDisplayManager()
                    .createVirtualDisplay("miravryn", inputSize.getWidth(), inputSize.getHeight(), displayId, surface);
            Ln.d("Display: using DisplayManager API (" + inputSize + ")");
        } catch (Exception displayManagerException) {
            if ("oculus".equalsIgnoreCase(Build.BRAND)
                    && Build.MODEL.toLowerCase(Locale.ROOT).startsWith("quest")) {
                try {
                    virtualDisplay = (VirtualDisplay) VirtualDisplay.class
                            .getDeclaredConstructors()[0].newInstance(null, null, null, surface);
                } catch (ReflectiveOperationException e) {
                    Ln.e("Could not create VirtualDisplay", e);
                }
            } else {
                try {
                    display = createDisplay();
                    Size deviceSize = displayInfo.getSize();
                    int layerStack = displayInfo.getLayerStack();
                    setDisplaySurface(display, surface, deviceSize.toRect(), inputSize.toRect(), layerStack);
                    Ln.d("Display: using SurfaceControl API (" + inputSize + ")");
                } catch (Exception surfaceControlException) {
                    Ln.e("Could not create display using DisplayManager", displayManagerException);
                    Ln.e("Could not create display using SurfaceControl", surfaceControlException);
                    throw new AssertionError("Could not create display");
                }
            }
        }

        if (vdListener != null) {
            int virtualDisplayId;
            PositionMapper positionMapper;
            if (virtualDisplay == null || displayId == 0) {
                Size deviceSize = displayInfo.getSize();
                positionMapper = PositionMapper.create(videoSize, transform, deviceSize);
                virtualDisplayId = displayId;
            } else {
                positionMapper = PositionMapper.create(videoSize, transform, inputSize);
                virtualDisplayId = virtualDisplay.getDisplay().getDisplayId();
            }
            vdListener.onNewVirtualDisplay(virtualDisplayId, positionMapper);
        }
    }

    public void stop() {
        if (glRunner != null) {
            glRunner.stopAndRelease();
            glRunner = null;
        }
    }

    public void release() {
        stop();
        displayMonitor.stopAndRelease();
        if (display != null) {
            SurfaceControl.destroyDisplay(display);
            display = null;
        }
        if (virtualDisplay != null) {
            virtualDisplay.release();
            virtualDisplay = null;
        }
    }

    public Size getSize() {
        return videoSize;
    }

    public boolean applyNewVideoConstraints(VideoConstraints videoConstraints) {
        this.videoConstraints = videoConstraints;
        return true;
    }

    private static IBinder createDisplay() throws Exception {
        boolean secure = Build.VERSION.SDK_INT < AndroidVersions.API_30_ANDROID_11
                || (Build.VERSION.SDK_INT == AndroidVersions.API_30_ANDROID_11 && !"S".equals(Build.VERSION.CODENAME));
        return SurfaceControl.createDisplay("miravryn", secure);
    }

    private static void setDisplaySurface(IBinder display, Surface surface, Rect deviceRect, Rect displayRect, int layerStack) {
        SurfaceControl.openTransaction();
        try {
            SurfaceControl.setDisplaySurface(display, surface);
            SurfaceControl.setDisplayProjection(display, 0, deviceRect, displayRect);
            SurfaceControl.setDisplayLayerStack(display, layerStack);
        } finally {
            SurfaceControl.closeTransaction();
        }
    }
}
