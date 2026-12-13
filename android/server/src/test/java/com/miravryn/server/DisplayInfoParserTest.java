package com.miravryn.server;

import com.miravryn.server.model.DisplayInfo;
import com.miravryn.server.wrappers.DisplayManager;

import org.junit.Assert;
import org.junit.Test;

public class DisplayInfoParserTest {

    @Test
    public void testParseDumpsysDisplayInfo() {
        String sample =
                "  DisplayDeviceInfo...\n"
                        + "    mOverrideDisplayInfo=DisplayInfo{\"Built-in Screen\", displayId 0, displayGroupId 0, FLAG_SECURE, FLAG_SUPPORTS_PROTECTED_BUFFERS, real 1080 x 2400, largest app 2400 x 2400, smallest app 1080 x 1080, appVsyncOff 1000000, presDeadline 16666666, mode 1, defaultMode 1, modes [], hdrCapabilities null, minimalPostProcessingSupported false, rotation 0, state ON, type INTERNAL, uniqueId \"local:4630947134992368259\", app 1080 x 2400, density 480, layerStack 0}";

        DisplayInfo info = DisplayManager.parseDisplayInfo(sample, 0);
        Assert.assertNotNull(info);
        Assert.assertEquals(0, info.getDisplayId());
        Assert.assertEquals(1080, info.getSize().getWidth());
        Assert.assertEquals(2400, info.getSize().getHeight());
        Assert.assertEquals(0, info.getRotation());
        Assert.assertEquals(480, info.getDpi());
        Assert.assertEquals(0, info.getLayerStack());
    }

    @Test
    public void testCodecLookup() {
        Assert.assertEquals(VideoCodec.H264, VideoCodec.findByName("h264"));
        Assert.assertEquals(0x68323634, VideoCodec.H264.getId());
        Assert.assertNull(VideoCodec.findByName("unknown"));
        Assert.assertEquals(AudioCodec.OPUS, AudioCodec.findByName("opus"));
        Assert.assertEquals(0x6f707573, AudioCodec.OPUS.getId());
    }
}
