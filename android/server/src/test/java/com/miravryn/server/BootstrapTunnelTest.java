package com.miravryn.server;

import org.junit.Assert;
import org.junit.Test;

import java.nio.charset.StandardCharsets;

public class BootstrapTunnelTest {

    @Test
    public void testEncodeShortDeviceMeta() {
        byte[] buf = BootstrapTunnel.encodeDeviceMeta("itel S688LN");
        Assert.assertEquals(64, buf.length);
        Assert.assertEquals("itel S688LN", new String(buf, 0, 11, StandardCharsets.UTF_8));
        Assert.assertEquals(0, buf[11]);
        Assert.assertEquals(0, buf[63]);
    }

    @Test
    public void testEncodeEmptyAndNullDeviceMeta() {
        byte[] empty = BootstrapTunnel.encodeDeviceMeta("");
        byte[] nullMeta = BootstrapTunnel.encodeDeviceMeta(null);
        Assert.assertEquals(64, empty.length);
        Assert.assertEquals(64, nullMeta.length);
        Assert.assertEquals(0, empty[0]);
        Assert.assertEquals(0, nullMeta[0]);
    }

    @Test
    public void testEncodeTruncatesMultibyteUtf8Safely() {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < 61; i++) {
            sb.append('a');
        }
        sb.append('\u20AC'); // 3-byte UTF-8 char (bytes 61, 62, 63 -> must drop before byte 63)
        byte[] buf = BootstrapTunnel.encodeDeviceMeta(sb.toString());
        Assert.assertEquals(64, buf.length);
        Assert.assertEquals(0, buf[61]);
        Assert.assertEquals(0, buf[63]);
        Assert.assertEquals(61, new String(buf, 0, 61, StandardCharsets.UTF_8).length());
    }
}
