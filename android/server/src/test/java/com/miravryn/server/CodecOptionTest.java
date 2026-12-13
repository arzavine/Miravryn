package com.miravryn.server;

import com.miravryn.server.model.CodecOption;

import org.junit.Assert;
import org.junit.Test;

import java.util.List;

public class CodecOptionTest {

    @Test
    public void testParseVideoCodecOptionsTypesAndEscapes() {
        List<CodecOption> opts = CodecOption.parse("profile:int=1,level=512,vendor.foo:string=a\\,b,bitrate-mode:long=2,gain:float=1.5");
        Assert.assertNotNull(opts);
        Assert.assertEquals(5, opts.size());
        Assert.assertEquals("profile", opts.get(0).getKey());
        Assert.assertEquals(1, opts.get(0).getValue());
        Assert.assertEquals(512, opts.get(1).getValue());
        Assert.assertEquals("a,b", opts.get(2).getValue());
        Assert.assertEquals(2L, opts.get(3).getValue());
        Assert.assertEquals(1.5f, (Float) opts.get(4).getValue(), 0.0001f);
    }

    @Test
    public void testParsePhase03VideoOptions() {
        Options opts = Options.parse(
                "5.0.1",
                "5.0.1",
                "video=true",
                "audio=false",
                "control=false",
                "display_id=0",
                "max_size=1080",
                "min_size_alignment=8",
                "video_codec=h265",
                "video_bit_rate=12000000",
                "max_fps=60",
                "downsize_on_error=false"
        );
        Assert.assertTrue(opts.getVideo());
        Assert.assertFalse(opts.getAudio());
        Assert.assertFalse(opts.getControl());
        Assert.assertEquals(1080, opts.getMaxSize());
        Assert.assertEquals(8, opts.getMinSizeAlignment());
        Assert.assertEquals(VideoCodec.H265, opts.getVideoCodec());
        Assert.assertEquals(12_000_000, opts.getVideoBitRate());
        Assert.assertEquals(60.0f, opts.getMaxFps(), 0.001f);
        Assert.assertFalse(opts.getDownsizeOnError());
    }
}
