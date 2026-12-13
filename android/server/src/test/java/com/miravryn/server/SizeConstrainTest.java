package com.miravryn.server;

import com.miravryn.server.model.Size;
import com.miravryn.server.video.VideoConstraints;

import org.junit.Assert;
import org.junit.Test;

public class SizeConstrainTest {

    @Test
    public void testConstrainNoMaxSizeWithAlignment() {
        Size src = new Size(1080, 2400);
        Size dst = src.constrain(new VideoConstraints(0, 8, null));
        Assert.assertEquals(1080, dst.getWidth());
        Assert.assertEquals(2400, dst.getHeight());
    }

    @Test
    public void testConstrainPortraitMaxSizeAndAlignment() {
        Size src = new Size(1080, 2400);
        Size dst = src.constrain(new VideoConstraints(720, 8, null));
        Assert.assertEquals(328, dst.getWidth());
        Assert.assertEquals(720, dst.getHeight());
        Assert.assertEquals(0, dst.getWidth() % 8);
        Assert.assertEquals(0, dst.getHeight() % 8);
    }

    @Test
    public void testConstrainLandscapeMaxSize() {
        Size src = new Size(2400, 1080);
        Size dst = src.constrain(new VideoConstraints(1080, 16, null));
        Assert.assertEquals(1088, dst.getWidth()); // aligned to 16 around 1080
        Assert.assertEquals(480, dst.getHeight());
        Assert.assertEquals(0, dst.getWidth() % 16);
        Assert.assertEquals(0, dst.getHeight() % 16);
    }
}
