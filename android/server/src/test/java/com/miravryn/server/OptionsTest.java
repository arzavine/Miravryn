package com.miravryn.server;

import org.junit.Assert;
import org.junit.Test;

public class OptionsTest {

    @Test
    public void testValidListOptions() {
        Options opts = Options.parse("5.0.1", "5.0.1", "log_level=debug", "list_encoders=true", "list_displays=true", "cleanup=false");
        Assert.assertTrue(opts.getListEncoders());
        Assert.assertTrue(opts.getListDisplays());
        Assert.assertTrue(opts.isListMode());
        Assert.assertFalse(opts.getCleanup());
    }

    @Test
    public void testBootstrapProbeOptions() {
        Options opts = Options.parse("5.0.1", "5.0.1", "scid=1a2b3c4d", "tunnel_forward=true", "bootstrap_probe=true");
        Assert.assertEquals(0x1a2b3c4d, opts.getScid());
        Assert.assertTrue(opts.isTunnelForward());
        Assert.assertTrue(opts.isBootstrapProbe());
        Assert.assertEquals("scrcpy_1a2b3c4d", BootstrapTunnel.getSocketName(opts.getScid()));
    }

    @Test
    public void testPhase04ControlAndPowerOptions() {
        Options opts = Options.parse(
                "5.0.1",
                "5.0.1",
                "control=true",
                "clipboard_autosync=false",
                "power_on=false",
                "power_off_on_close=true",
                "stay_awake=true",
                "screen_off_timeout=60000",
                "show_touches=true",
                "keep_active=true");
        Assert.assertTrue(opts.getControl());
        Assert.assertFalse(opts.getClipboardAutosync());
        Assert.assertFalse(opts.getPowerOn());
        Assert.assertTrue(opts.getPowerOffScreenOnClose());
        Assert.assertTrue(opts.getStayAwake());
        Assert.assertEquals(60000, opts.getScreenOffTimeout());
        Assert.assertTrue(opts.getShowTouches());
        Assert.assertTrue(opts.getKeepActive());
    }

    @Test(expected = IllegalArgumentException.class)
    public void testProtocolMismatchRejected() {
        Options.parse("5.0.1", "4.9.0", "list_encoders=true");
    }

    @Test(expected = IllegalArgumentException.class)
    public void testNegativeScidRejected() {
        Options.parse("5.0.1", "5.0.1", "scid=-2");
    }

    @org.junit.Test
    public void parsesPhase05PlaybackOptions() {
        Options options = Options.parse("5.0.1", "5.0.1", "video=false", "audio=true", "audio_source=playback",
                "audio_codec=aac", "audio_dup=true", "audio_bit_rate=96000",
                "audio_encoder=c2.android.aac.encoder", "audio_codec_options=aac-profile=2");
        org.junit.Assert.assertFalse(options.getVideo());
        org.junit.Assert.assertTrue(options.getAudio());
        org.junit.Assert.assertTrue(options.getAudioDup());
        org.junit.Assert.assertEquals(AudioCodec.AAC, options.getAudioCodec());
        org.junit.Assert.assertEquals(96000, options.getAudioBitRate());
        org.junit.Assert.assertEquals("c2.android.aac.encoder", options.getAudioEncoder());
        org.junit.Assert.assertEquals(1, options.getAudioCodecOptions().size());
    }

    @org.junit.Test(expected = IllegalArgumentException.class)
    public void refusesDuplicationWithExclusiveSource() {
        Options.parse("5.0.1", "5.0.1", "audio=true", "audio_source=output", "audio_dup=true");
    }
}

