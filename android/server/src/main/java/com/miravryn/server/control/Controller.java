/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`control/Controller.java`) for Miravryn Phase 04 under Apache-2.0.
 */
package com.miravryn.server.control;

import com.miravryn.server.model.DeviceApp;
import com.miravryn.server.model.DisplayInfo;
import com.miravryn.server.util.CapabilityEnumerator;
import com.miravryn.server.video.CameraCapture;
import com.miravryn.server.video.NewDisplayCapture;
import com.miravryn.server.video.SurfaceCapture;
import com.miravryn.server.video.VideoSource;

import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

import com.miravryn.server.AndroidVersions;
import com.miravryn.server.AsyncProcessor;
import com.miravryn.server.CleanUp;
import com.miravryn.server.Options;
import com.miravryn.server.device.Device;
import com.miravryn.server.model.Point;
import com.miravryn.server.model.Position;
import com.miravryn.server.model.Size;
import com.miravryn.server.util.Ln;
import com.miravryn.server.video.CaptureControl;
import com.miravryn.server.video.VirtualDisplayListener;
import com.miravryn.server.wrappers.ClipboardManager;
import com.miravryn.server.wrappers.InputManager;
import com.miravryn.server.wrappers.ServiceManager;

import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.SystemClock;
import android.util.Pair;
import android.view.InputDevice;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.MotionEvent;

import java.io.File;
import java.io.IOException;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

public class Controller implements AsyncProcessor, VirtualDisplayListener {

    private static final class DisplayData {
        private final int virtualDisplayId;
        private final PositionMapper positionMapper;

        private DisplayData(int virtualDisplayId, PositionMapper positionMapper) {
            this.virtualDisplayId = virtualDisplayId;
            this.positionMapper = positionMapper;
        }
    }

    private static final int DEFAULT_DEVICE_ID = 0;
    private static final long POINTER_ID_MOUSE = -1L;
    private static final long KEEP_ACTIVE_INTERVAL_MS = 4000L;
    private static final ScheduledExecutorService EXECUTOR = Executors.newSingleThreadScheduledExecutor();

    private Thread thread;
    private Thread keepActiveThread;
    private CaptureControl captureControl;

    private final int displayId;
    private final Object displayDataAvailable = new Object();
    private final boolean camera;
    private SurfaceCapture capture;
    private UhidManager uhidManager;
    private ExecutorService startAppExecutor;
    private final boolean supportsInputEvents;
    private final ControlChannel controlChannel;
    private final CleanUp cleanUp;
    private final DeviceMessageSender sender;
    private final LevelSync levelSync;
    private final boolean clipboardAutosync;
    private final boolean powerOn;
    private final boolean keepActive;

    private final KeyCharacterMap charMap = KeyCharacterMap.load(KeyCharacterMap.VIRTUAL_KEYBOARD);
    private final AtomicBoolean isSettingClipboard = new AtomicBoolean();
    private final AtomicReference<DisplayData> displayData = new AtomicReference<>();

    private long lastTouchDown;
    private final PointersState pointersState = new PointersState();
    private final MotionEvent.PointerProperties[] pointerProperties = new MotionEvent.PointerProperties[PointersState.MAX_POINTERS];
    private final MotionEvent.PointerCoords[] pointerCoords = new MotionEvent.PointerCoords[PointersState.MAX_POINTERS];

    private boolean keepDisplayPowerOff;
    private boolean rotationBaselineCaptured;

    public Controller(ControlChannel controlChannel, CleanUp cleanUp, Options options) {
        this.controlChannel = controlChannel;
        this.cleanUp = cleanUp;
        this.camera = options.getVideoSource() == VideoSource.CAMERA;
        this.displayId = camera || options.getNewDisplay() != null ? Device.DISPLAY_ID_NONE : options.getDisplayId();
        this.clipboardAutosync = options.getClipboardAutosync();
        this.powerOn = options.getPowerOn();
        this.keepActive = options.getKeepActive();

        initPointers();
        this.sender = new DeviceMessageSender(controlChannel);
        this.levelSync = new LevelSync(sender);
        this.supportsInputEvents = !camera && (displayId == Device.DISPLAY_ID_NONE || Device.supportsInputEvents(displayId));
        if (!camera && !supportsInputEvents) {
            Ln.w("Input events are not supported for secondary displays before Android 10");
        }

        ClipboardManager clipboardManager = ServiceManager.getClipboardManager();
        if (clipboardAutosync) {
            if (clipboardManager != null) {
                clipboardManager.addPrimaryClipChangedListener(() -> {
                    if (isSettingClipboard.get()) {
                        return;
                    }
                    String text = Device.getClipboardText();
                    if (text != null) {
                        sender.send(DeviceMessage.createClipboard(text));
                    }
                });
            } else {
                Ln.w("No clipboard manager, copy-paste between device and computer will not work");
            }
        }
    }

    public void setCaptureControl(CaptureControl captureControl) {
        this.captureControl = captureControl;
    }

    @Override
    public void onNewVirtualDisplay(int virtualDisplayId, PositionMapper positionMapper) {
        synchronized (displayDataAvailable) {
            displayData.set(new DisplayData(virtualDisplayId, positionMapper));
            displayDataAvailable.notifyAll();
        }
    }

    private void initPointers() {
        for (int i = 0; i < PointersState.MAX_POINTERS; ++i) {
            MotionEvent.PointerProperties props = new MotionEvent.PointerProperties();
            props.toolType = MotionEvent.TOOL_TYPE_FINGER;
            MotionEvent.PointerCoords coords = new MotionEvent.PointerCoords();
            coords.orientation = 0;
            coords.size = 0;
            pointerProperties[i] = props;
            pointerCoords[i] = coords;
        }
    }

    private void control() throws IOException {
        if (powerOn && displayId == 0 && !Device.isScreenOn(displayId)) {
            Device.pressReleaseKeycode(KeyEvent.KEYCODE_POWER, displayId, Device.INJECT_MODE_ASYNC);
            SystemClock.sleep(500);
        }
        boolean alive = true;
        while (!Thread.currentThread().isInterrupted() && alive) {
            alive = handleEvent();
        }
    }

    private void startKeepActiveThread() {
        keepActiveThread = new Thread(() -> {
            try {
                while (!Thread.currentThread().isInterrupted()) {
                    Thread.sleep(KEEP_ACTIVE_INTERVAL_MS);
                    if (displayId != Device.DISPLAY_ID_NONE) {
                        Device.keepActive(displayId);
                    }
                }
            } catch (InterruptedException ignored) {
            } catch (Throwable e) {
                Ln.e("Keep active error", e);
            }
        }, "keep-active");
        keepActiveThread.setDaemon(true);
        keepActiveThread.start();
    }

    @Override
    public void start(TerminationListener listener) {
        if (keepActive) {
            startKeepActiveThread();
        }
        thread = new Thread(() -> {
            try {
                control();
            } catch (IOException e) {
                Ln.e("Controller error", e);
            } finally {
                if (uhidManager != null) {
                    uhidManager.closeAll();
                }
                if (startAppExecutor != null) {
                    startAppExecutor.shutdownNow();
                }
                Ln.d("Controller stopped");
                listener.onTerminated(false);
            }
        }, "control-recv");
        thread.start();
        sender.start();
        levelSync.start();
    }

    @Override
    public void stop() {
        if (keepActiveThread != null) {
            keepActiveThread.interrupt();
        }
        if (thread != null) {
            thread.interrupt();
        }
        levelSync.stop();
        sender.stop();
    }

    @Override
    public void join() throws InterruptedException {
        if (thread != null) {
            thread.join(2000);
        }
        sender.join();
    }

    private boolean handleEvent() throws IOException {
        ControlMessage msg;
        try {
            msg = controlChannel.recv();
        } catch (ControlProtocolException e) {
            Ln.e("Control protocol error", e);
            return false;
        } catch (IOException e) {
            return false;
        }

        int type = msg.getType();
        switch (type) {
            case ControlMessage.TYPE_RESET_VIDEO:
                resetVideo();
                return true;
            case ControlMessage.TYPE_INJECT_KEYCODE:
                if (supportsInputEvents) {
                    injectKeycode(msg.getAction(), msg.getKeycode(), msg.getRepeat(), msg.getMetaState());
                }
                return true;
            case ControlMessage.TYPE_INJECT_TEXT:
                if (supportsInputEvents) {
                    injectText(msg.getText());
                }
                return true;
            case ControlMessage.TYPE_INJECT_TOUCH_EVENT:
                if (supportsInputEvents) {
                    injectTouch(msg.getAction(), msg.getPointerId(), msg.getPosition(), msg.getPressure(),
                            msg.getActionButton(), msg.getButtons());
                }
                return true;
            case ControlMessage.TYPE_INJECT_SCROLL_EVENT:
                if (supportsInputEvents) {
                    injectScroll(msg.getPosition(), msg.getHScroll(), msg.getVScroll(), msg.getButtons());
                }
                return true;
            case ControlMessage.TYPE_BACK_OR_SCREEN_ON:
                if (supportsInputEvents) {
                    pressBackOrTurnScreenOn(msg.getAction());
                }
                return true;
            case ControlMessage.TYPE_EXPAND_NOTIFICATION_PANEL:
                Device.expandNotificationPanel();
                return true;
            case ControlMessage.TYPE_EXPAND_SETTINGS_PANEL:
                Device.expandSettingsPanel();
                return true;
            case ControlMessage.TYPE_COLLAPSE_PANELS:
                Device.collapsePanels();
                return true;
            case ControlMessage.TYPE_GET_CLIPBOARD:
                getClipboard(msg.getCopyKey());
                return true;
            case ControlMessage.TYPE_SET_CLIPBOARD:
                setClipboard(msg.getText(), msg.getPaste(), msg.getSequence());
                return true;
            case ControlMessage.TYPE_SET_DISPLAY_POWER:
                if (supportsInputEvents) {
                    setDisplayPower(msg.getOn());
                }
                return true;
            case ControlMessage.TYPE_ROTATE_DEVICE:
                if (displayId == Device.DISPLAY_ID_NONE) {
                    int target = getActionDisplayId();
                    if (target != Device.DISPLAY_ID_NONE) {
                        Device.rotateDevice(target, false);
                    }
                    return true;
                }
                if (!rotationBaselineCaptured) {
                    rotationBaselineCaptured = true;
                    if (cleanUp != null) {
                        boolean wasAutoRotate = Device.isAutoRotationEnabled(displayId);
                        int origRot = Device.readCurrentRotation(displayId);
                        cleanUp.setRestoreRotation(wasAutoRotate, origRot);
                    }
                }
                Device.rotateDevice(displayId, true);
                return true;
            case ControlMessage.TYPE_OPEN_HARD_KEYBOARD_SETTINGS:
                ServiceManager.getActivityManager().startActivity(new Intent("android.settings.HARD_KEYBOARD_SETTINGS"));
                return true;
            case ControlMessage.TYPE_SCAN_FILE:
                scanFile(msg.getText());
                return true;
            case ControlMessage.TYPE_SET_VOLUME:
                levelSync.setVolume(msg.getPermille());
                return true;
            case ControlMessage.TYPE_SET_BRIGHTNESS:
                levelSync.setBrightness(msg.getPermille());
                return true;
            case ControlMessage.TYPE_UHID_CREATE:
                if (!camera) {
                    try {
                        getUhidManager().open(msg.getId(), msg.getVendorId(), msg.getProductId(), msg.getText(), msg.getData());
                    } catch (IOException e) {
                        Ln.w("Could not create UHID device: " + e.getMessage());
                    }
                }
                return true;
            case ControlMessage.TYPE_UHID_INPUT:
                if (uhidManager != null) {
                    try {
                        uhidManager.writeInput(msg.getId(), msg.getData());
                    } catch (IOException e) {
                        Ln.w("Could not write UHID report: " + e.getMessage());
                    }
                }
                return true;
            case ControlMessage.TYPE_UHID_DESTROY:
                if (uhidManager != null) {
                    uhidManager.close(msg.getId());
                }
                return true;
            case ControlMessage.TYPE_START_APP:
                if (!camera) {
                    startAppAsync(msg.getText());
                }
                return true;
            case ControlMessage.TYPE_CAMERA_SET_TORCH:
                if (capture instanceof CameraCapture) {
                    ((CameraCapture) capture).setTorchEnabled(msg.getOn());
                }
                return true;
            case ControlMessage.TYPE_CAMERA_ZOOM_IN:
            case ControlMessage.TYPE_CAMERA_ZOOM_OUT:
                if (capture instanceof CameraCapture) {
                    CameraCapture source = (CameraCapture) capture;
                    if (type == ControlMessage.TYPE_CAMERA_ZOOM_IN) {
                        source.zoomIn();
                    } else {
                        source.zoomOut();
                    }
                }
                return true;
            case ControlMessage.TYPE_RESIZE_DISPLAY:
                if (capture instanceof NewDisplayCapture) {
                    ((NewDisplayCapture) capture).requestResize(msg.getWidth(), msg.getHeight());
                }
                return true;
            default:
                Ln.w("Ignored unexpected control message type: " + type);
                return true;
        }
    }

    private boolean injectKeycode(int action, int keycode, int repeat, int metaState) {
        if (keepDisplayPowerOff && action == KeyEvent.ACTION_UP
                && (keycode == KeyEvent.KEYCODE_POWER || keycode == KeyEvent.KEYCODE_WAKEUP)) {
            scheduleDisplayPowerOff(displayId == Device.DISPLAY_ID_NONE ? 0 : displayId);
        }
        int target = getActionDisplayId();
        return target != Device.DISPLAY_ID_NONE
                && Device.injectKeyEvent(action, keycode, repeat, metaState, target, Device.INJECT_MODE_ASYNC);
    }

    private boolean injectChar(char c) {
        String decomposed = KeyComposition.decompose(c);
        char[] chars = decomposed != null ? decomposed.toCharArray() : new char[]{c};
        KeyEvent[] events = charMap.getEvents(chars);
        if (events == null) {
            return false;
        }
        int target = getActionDisplayId();
        if (target == Device.DISPLAY_ID_NONE) {
            return false;
        }
        for (KeyEvent event : events) {
            if (!Device.injectEvent(event, target, Device.INJECT_MODE_ASYNC)) {
                return false;
            }
        }
        return true;
    }

    private void injectText(String text) {
        for (char c : text.toCharArray()) {
            if (!injectChar(c)) {
                Ln.w("Could not inject char u+" + String.format("%04x", (int) c));
            }
        }
    }

    private Pair<Point, Integer> getEventPointAndDisplayId(Position position) {
        DisplayData data = this.displayData.get();
        Point point;
        int targetDisplayId;
        if (data != null) {
            point = data.positionMapper.map(position);
            if (point == null) {
                Size eventSize = position.getScreenSize();
                Size currentSize = data.positionMapper.getVideoSize();
                Ln.d("Ignore stale coordinate event for " + eventSize + " (current " + currentSize + ")");
                return null;
            }
            targetDisplayId = data.virtualDisplayId;
        } else {
            if (displayId == Device.DISPLAY_ID_NONE) {
                return null;
            }
            point = position.getPoint();
            targetDisplayId = displayId;
        }
        return Pair.create(point, targetDisplayId);
    }

    private boolean injectTouch(int action, long pointerId, Position position, float pressure, int actionButton, int buttons) {
        long now = SystemClock.uptimeMillis();
        Pair<Point, Integer> pair = getEventPointAndDisplayId(position);
        if (pair == null) {
            return false;
        }

        Point point = pair.first;
        int targetDisplayId = pair.second;
        int pointerIndex = pointersState.getPointerIndex(pointerId);
        if (pointerIndex == -1) {
            Ln.w("Too many pointers for touch event");
            return false;
        }
        Pointer pointer = pointersState.get(pointerIndex);
        pointer.setPoint(point);
        pointer.setPressure(pressure);

        int source;
        boolean activeSecondaryButtons = ((actionButton | buttons) & ~MotionEvent.BUTTON_PRIMARY) != 0;
        if (pointerId == POINTER_ID_MOUSE && (action == MotionEvent.ACTION_HOVER_MOVE || activeSecondaryButtons)) {
            pointerProperties[pointerIndex].toolType = MotionEvent.TOOL_TYPE_MOUSE;
            source = InputDevice.SOURCE_MOUSE;
            pointer.setUp(buttons == 0);
        } else {
            pointerProperties[pointerIndex].toolType = MotionEvent.TOOL_TYPE_FINGER;
            source = InputDevice.SOURCE_TOUCHSCREEN;
            buttons = 0;
            pointer.setUp(action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL);
        }

        int pointerCount = pointersState.update(pointerProperties, pointerCoords);
        if (pointerCount == 1) {
            if (action == MotionEvent.ACTION_DOWN) {
                lastTouchDown = now;
            }
        } else {
            if (action == MotionEvent.ACTION_UP) {
                action = MotionEvent.ACTION_POINTER_UP | (pointerIndex << MotionEvent.ACTION_POINTER_INDEX_SHIFT);
            } else if (action == MotionEvent.ACTION_DOWN) {
                action = MotionEvent.ACTION_POINTER_DOWN | (pointerIndex << MotionEvent.ACTION_POINTER_INDEX_SHIFT);
            }
        }

        if (Build.VERSION.SDK_INT >= AndroidVersions.API_23_ANDROID_6_0 && source == InputDevice.SOURCE_MOUSE) {
            if (action == MotionEvent.ACTION_DOWN) {
                if (actionButton == buttons) {
                    MotionEvent downEvent = MotionEvent.obtain(lastTouchDown, now, MotionEvent.ACTION_DOWN, pointerCount, pointerProperties,
                            pointerCoords, 0, buttons, 1f, 1f, DEFAULT_DEVICE_ID, 0, source, 0);
                    if (!Device.injectEvent(downEvent, targetDisplayId, Device.INJECT_MODE_ASYNC)) {
                        return false;
                    }
                }
                MotionEvent pressEvent = MotionEvent.obtain(lastTouchDown, now, MotionEvent.ACTION_BUTTON_PRESS, pointerCount, pointerProperties,
                        pointerCoords, 0, buttons, 1f, 1f, DEFAULT_DEVICE_ID, 0, source, 0);
                if (!InputManager.setActionButton(pressEvent, actionButton)) {
                    return false;
                }
                return Device.injectEvent(pressEvent, targetDisplayId, Device.INJECT_MODE_ASYNC);
            }
            if (action == MotionEvent.ACTION_UP) {
                MotionEvent releaseEvent = MotionEvent.obtain(lastTouchDown, now, MotionEvent.ACTION_BUTTON_RELEASE, pointerCount, pointerProperties,
                        pointerCoords, 0, buttons, 1f, 1f, DEFAULT_DEVICE_ID, 0, source, 0);
                if (!InputManager.setActionButton(releaseEvent, actionButton)) {
                    return false;
                }
                if (!Device.injectEvent(releaseEvent, targetDisplayId, Device.INJECT_MODE_ASYNC)) {
                    return false;
                }
                if (buttons == 0) {
                    MotionEvent upEvent = MotionEvent.obtain(lastTouchDown, now, MotionEvent.ACTION_UP, pointerCount, pointerProperties,
                            pointerCoords, 0, buttons, 1f, 1f, DEFAULT_DEVICE_ID, 0, source, 0);
                    return Device.injectEvent(upEvent, targetDisplayId, Device.INJECT_MODE_ASYNC);
                }
                return true;
            }
        }

        MotionEvent event = MotionEvent.obtain(lastTouchDown, now, action, pointerCount, pointerProperties, pointerCoords, 0, buttons, 1f, 1f,
                DEFAULT_DEVICE_ID, 0, source, 0);
        return Device.injectEvent(event, targetDisplayId, Device.INJECT_MODE_ASYNC);
    }

    private boolean injectScroll(Position position, float hScroll, float vScroll, int buttons) {
        long now = SystemClock.uptimeMillis();
        Pair<Point, Integer> pair = getEventPointAndDisplayId(position);
        if (pair == null) {
            return false;
        }
        Point point = pair.first;
        int targetDisplayId = pair.second;
        MotionEvent.PointerProperties props = pointerProperties[0];
        props.id = 0;
        props.toolType = MotionEvent.TOOL_TYPE_MOUSE;
        MotionEvent.PointerCoords coords = pointerCoords[0];
        coords.x = point.getX();
        coords.y = point.getY();
        coords.setAxisValue(MotionEvent.AXIS_HSCROLL, hScroll);
        coords.setAxisValue(MotionEvent.AXIS_VSCROLL, vScroll);
        MotionEvent event = MotionEvent.obtain(lastTouchDown, now, MotionEvent.ACTION_SCROLL, 1, pointerProperties, pointerCoords, 0, buttons,
                1f, 1f, DEFAULT_DEVICE_ID, 0, InputDevice.SOURCE_MOUSE, 0);
        return Device.injectEvent(event, targetDisplayId, Device.INJECT_MODE_ASYNC);
    }

    private static void scheduleDisplayPowerOff(int displayId) {
        EXECUTOR.schedule(() -> {
            Ln.i("Forcing display off");
            Device.setDisplayPower(displayId, false);
        }, 200, TimeUnit.MILLISECONDS);
    }

    private boolean pressBackOrTurnScreenOn(int action) {
        int target = getActionDisplayId();
        if (target == Device.DISPLAY_ID_NONE) {
            return false;
        }
        boolean injectBack = displayId != 0 || Device.isScreenOn(displayId);
        if (injectBack) {
            return Device.injectKeyEvent(action, KeyEvent.KEYCODE_BACK, 0, 0, target, Device.INJECT_MODE_ASYNC);
        }
        if (action != KeyEvent.ACTION_DOWN) {
            return true;
        }
        if (keepDisplayPowerOff) {
            scheduleDisplayPowerOff(displayId == Device.DISPLAY_ID_NONE ? 0 : displayId);
        }
        return Device.pressReleaseKeycode(KeyEvent.KEYCODE_POWER, displayId, Device.INJECT_MODE_ASYNC);
    }

    private void getClipboard(int copyKey) {
        int target = getActionDisplayId();
        if (copyKey != ControlMessage.COPY_KEY_NONE && Build.VERSION.SDK_INT >= AndroidVersions.API_24_ANDROID_7_0
                && supportsInputEvents && target != Device.DISPLAY_ID_NONE) {
            int key = copyKey == ControlMessage.COPY_KEY_COPY ? KeyEvent.KEYCODE_COPY : KeyEvent.KEYCODE_CUT;
            Device.pressReleaseKeycode(key, target, Device.INJECT_MODE_WAIT_FOR_FINISH);
        }
        if (!clipboardAutosync) {
            String clipboardText = Device.getClipboardText();
            if (clipboardText != null) {
                sender.send(DeviceMessage.createClipboard(clipboardText));
            }
        }
    }

    private void setClipboard(String text, boolean paste, long sequence) {
        isSettingClipboard.set(true);
        boolean ok = Device.setClipboardText(text);
        isSettingClipboard.set(false);
        if (ok) {
            Ln.i("Device clipboard set");
        }
        int target = getActionDisplayId();
        if (paste && Build.VERSION.SDK_INT >= AndroidVersions.API_24_ANDROID_7_0 && supportsInputEvents && target != Device.DISPLAY_ID_NONE) {
            Device.pressReleaseKeycode(KeyEvent.KEYCODE_PASTE, target, Device.INJECT_MODE_ASYNC);
        }
        if (sequence != ControlMessage.SEQUENCE_INVALID) {
            sender.send(DeviceMessage.createAckClipboard(sequence));
        }
    }

    private void setDisplayPower(boolean on) {
        boolean ok = Device.setDisplayPower(displayId == Device.DISPLAY_ID_NONE ? 0 : displayId, on);
        if (ok) {
            keepDisplayPowerOff = !on;
            Ln.i("Device display turned " + (on ? "on" : "off"));
            if (cleanUp != null) {
                cleanUp.setRestoreDisplayPower(!on);
            }
        }
    }

    private void resetVideo() {
        if (captureControl != null) {
            Ln.i("Video capture reset");
            captureControl.reset(CaptureControl.RESET_REASON_CLIENT_RESET);
        }
    }

    private void scanFile(String path) {
        try {
            @SuppressWarnings("deprecation")
            Intent intent = new Intent(Intent.ACTION_MEDIA_SCANNER_SCAN_FILE, Uri.fromFile(new File(path)));
            Device.sendBroadcast(intent);
        } catch (Throwable t) {
            Ln.e("MediaStore scan failed for " + path, t);
        }
    }

    private UhidManager getUhidManager() {
        if (uhidManager == null) {
            int uhidDisplayId = displayId;
            if (Build.VERSION.SDK_INT >= AndroidVersions.API_35_ANDROID_15) {
                if (displayId == Device.DISPLAY_ID_NONE) {
                    // Mirroring a new virtual display id (using --new-display-id feature) on Android >= 15, where the UHID mouse pointer can be
                    // associated to the virtual display
                    try {
                        // Wait for at most 1 second until a virtual display id is known
                        DisplayData data = waitDisplayData(1000);
                        if (data != null) {
                            uhidDisplayId = data.virtualDisplayId;
                        }
                    } catch (InterruptedException e) {
                        // do nothing
                    }
                }
            }

            String displayUniqueId = null;
            if (uhidDisplayId > 0) {
                // Ignore Device.DISPLAY_ID_NONE and 0 (main display)
                DisplayInfo displayInfo = ServiceManager.getDisplayManager().getDisplayInfo(uhidDisplayId);
                if (displayInfo != null) {
                    displayUniqueId = displayInfo.getUniqueId();
                }
            }
            uhidManager = new UhidManager(sender, displayUniqueId);
        }

        return uhidManager;
    }

    private int getActionDisplayId() {
        if (displayId != Device.DISPLAY_ID_NONE) {
            // Real screen mirrored, use the source display id
            return displayId;
        }

        // Virtual display created by --new-display, use the virtualDisplayId
        DisplayData data = displayData.get();
        if (data == null) {
            return Device.DISPLAY_ID_NONE;
        }

        return data.virtualDisplayId;
    }

    private void startAppAsync(String name) {
        if (startAppExecutor == null) {
            startAppExecutor = Executors.newSingleThreadExecutor();
        }

        // Listing and selecting the app may take a lot of time
        startAppExecutor.submit(() -> startApp(name));
    }

    private void startApp(String name) {
        boolean forceStopBeforeStart = name.startsWith("+");
        if (forceStopBeforeStart) {
            name = name.substring(1);
        }

        DeviceApp app;
        boolean searchByName = name.startsWith("?");
        if (searchByName) {
            name = name.substring(1);

            Ln.i("Processing Android apps... (this may take some time)");
            List<DeviceApp> apps = Device.findByName(name);
            if (apps.isEmpty()) {
                Ln.w("No app found for name \"" + name + "\"");
                return;
            }

            if (apps.size() > 1) {
                String title = "No unique app found for name \"" + name + "\":";
                Ln.w(CapabilityEnumerator.buildAppListMessage(title, apps));
                return;
            }

            app = apps.get(0);
        } else {
            app = Device.findByPackageName(name);
            if (app == null) {
                Ln.w("No app found for package \"" + name + "\"");
                return;
            }
        }

        int startAppDisplayId = getStartAppDisplayId();
        if (startAppDisplayId == Device.DISPLAY_ID_NONE) {
            Ln.e("No known display id to start app \"" + name + "\"");
            return;
        }

        Ln.i("Starting app \"" + app.getName() + "\" [" + app.getPackageName() + "] on display " + startAppDisplayId + "...");
        Device.startApp(app.getPackageName(), startAppDisplayId, forceStopBeforeStart);
    }

    private int getStartAppDisplayId() {
        if (displayId != Device.DISPLAY_ID_NONE) {
            return displayId;
        }

        // Mirroring a new virtual display id (using --new-display-id feature)
        try {
            // Wait for at most 1 second until a virtual display id is known
            DisplayData data = waitDisplayData(1000);
            if (data != null) {
                return data.virtualDisplayId;
            }
        } catch (InterruptedException e) {
            // do nothing
        }

        // No display id available
        return Device.DISPLAY_ID_NONE;
    }

    private DisplayData waitDisplayData(long timeoutMillis) throws InterruptedException {
        long deadline = System.currentTimeMillis() + timeoutMillis;

        synchronized (displayDataAvailable) {
            DisplayData data = displayData.get();
            while (data == null) {
                long timeout = deadline - System.currentTimeMillis();
                if (timeout <= 0) {
                    return null;
                }
                if (timeout > 0) {
                    displayDataAvailable.wait(timeout);
                }
                data = displayData.get();
            }

            return data;
        }
    }

    public void setCapture(SurfaceCapture capture) {
        this.capture = capture;
    }
}
