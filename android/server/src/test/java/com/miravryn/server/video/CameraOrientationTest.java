package com.miravryn.server.video;

import org.junit.Test;

import static org.junit.Assert.assertArrayEquals;

public class CameraOrientationTest {
    @Test
    public void rotatesUnmirroredFrontAndRearBuffersInEveryDisplayOrientation() {
        assertArrayEquals("front sensor at 270 degrees", new int[]{1, 0, 3, 2}, turnsForAllOrientations(270));
        assertArrayEquals("rear sensor at 90 degrees", new int[]{3, 2, 1, 0}, turnsForAllOrientations(90));
    }

    private static int[] turnsForAllOrientations(int sensorDegrees) {
        return new int[]{
                CameraCapture.cameraQuarterTurns(sensorDegrees, 0),
                CameraCapture.cameraQuarterTurns(sensorDegrees, 1),
                CameraCapture.cameraQuarterTurns(sensorDegrees, 2),
                CameraCapture.cameraQuarterTurns(sensorDegrees, 3),
        };
    }
}
