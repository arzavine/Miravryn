/*
 * Copyright (C) 2018 Genymobile
 * Copyright (C) 2018-2026 Romain Vimont
 * Copyright (C) 2026 Miravryn Contributors
 *
 * Adapted from scrcpy 5.0.1 (`control/PointersState.java`) for Miravryn under Apache-2.0.
 */
package com.miravryn.server.control;

import com.miravryn.server.model.Point;

import android.view.MotionEvent;

import java.util.ArrayList;
import java.util.List;

public class PointersState {

    public static final int MAX_POINTERS = 10;

    private final List<Pointer> pointers = new ArrayList<>();

    private int indexOf(long id) {
        for (int i = 0; i < pointers.size(); ++i) {
            if (pointers.get(i).getId() == id) {
                return i;
            }
        }
        return -1;
    }

    private boolean isLocalIdAvailable(int localId) {
        for (int i = 0; i < pointers.size(); ++i) {
            if (pointers.get(i).getLocalId() == localId) {
                return false;
            }
        }
        return true;
    }

    private int nextUnusedLocalId() {
        for (int localId = 0; localId < MAX_POINTERS; ++localId) {
            if (isLocalIdAvailable(localId)) {
                return localId;
            }
        }
        return -1;
    }

    public Pointer get(int index) {
        return pointers.get(index);
    }

    public int size() {
        return pointers.size();
    }

    public int getPointerIndex(long id) {
        int index = indexOf(id);
        if (index != -1) {
            return index;
        }
        if (pointers.size() >= MAX_POINTERS) {
            return -1;
        }
        int localId = nextUnusedLocalId();
        if (localId == -1) {
            throw new AssertionError("No local pointer id available");
        }
        pointers.add(new Pointer(id, localId));
        return pointers.size() - 1;
    }

    public int update(MotionEvent.PointerProperties[] props, MotionEvent.PointerCoords[] coords) {
        int count = pointers.size();
        for (int i = 0; i < count; ++i) {
            Pointer pointer = pointers.get(i);
            props[i].id = pointer.getLocalId();
            Point point = pointer.getPoint();
            coords[i].x = point.getX();
            coords[i].y = point.getY();
            coords[i].pressure = pointer.getPressure();
        }
        cleanUp();
        return count;
    }

    private void cleanUp() {
        for (int i = pointers.size() - 1; i >= 0; --i) {
            if (pointers.get(i).isUp()) {
                pointers.remove(i);
            }
        }
    }
}
