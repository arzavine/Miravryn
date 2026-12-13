package com.miravryn.server;

import org.junit.Assert;
import org.junit.Test;

public class TransferNotifierTest {

    @Test
    public void testCommandParsingAndIds() {
        TransferNotifier.ParsedCommand empty = TransferNotifier.parseCommandLine("   ");
        Assert.assertNull(empty);

        TransferNotifier.ParsedCommand prog = TransferNotifier.parseCommandLine(
                "PROGRESS\t7\t42\t0\tclip.mp4\t4.2 MB / 10.0 MB · 12.0 MB/s");
        Assert.assertNotNull(prog);
        Assert.assertEquals("PROGRESS", prog.verb);
        Assert.assertEquals(5, prog.fields.length);
        Assert.assertEquals("42", prog.fields[1]);

        Assert.assertEquals("miravryn_xfer_prog_7", TransferNotifier.progressTagForTransfer(7));
        Assert.assertEquals("miravryn_xfer_done_7", TransferNotifier.resultTagForTransfer(7));
        Assert.assertEquals(4107, TransferNotifier.progressIdForTransfer(7));
        Assert.assertEquals(9107, TransferNotifier.resultIdForTransfer(7));
        Assert.assertNotEquals(
                TransferNotifier.progressIdForTransfer(7),
                TransferNotifier.resultIdForTransfer(7));
    }

    @Test
    public void testDownloadLocationAndRelativeDirExtraction() {
        Assert.assertTrue(TransferNotifier.isDownloadsLocation("/sdcard/Download/photo.jpg"));
        Assert.assertTrue(TransferNotifier.isDownloadsLocation("/storage/emulated/0/Download/a.zip"));
        Assert.assertFalse(TransferNotifier.isDownloadsLocation("/sdcard/Pictures/photo.jpg"));

        Assert.assertEquals("Pictures", TransferNotifier.extractRelativeDir("/sdcard/Pictures/photo.jpg"));
        Assert.assertEquals("Documents/Work", TransferNotifier.extractRelativeDir("/storage/emulated/0/Documents/Work/spec.pdf"));
    }

    @Test
    public void testUnlinkJarArgumentParsing() {
        Assert.assertEquals(
                "/data/local/tmp/miravryn-notifier.jar",
                TransferNotifier.extractUnlinkJarArg(
                        new String[] {"--unlink-jar", "/data/local/tmp/miravryn-notifier.jar"}));
        Assert.assertEquals(
                "/data/local/tmp/a.jar",
                TransferNotifier.extractUnlinkJarArg(
                        new String[] {"--unlink-jar=/data/local/tmp/a.jar"}));
        Assert.assertNull(TransferNotifier.extractUnlinkJarArg(new String[] {"--unlink-jar"}));
    }

    @Test
    public void testCancelEventLogParsing() {
        Long actionTap = TransferNotifier.parseCancelEventLine(
                "I/notification_action_clicked( 1303): [0|com.android.shell|4117|miravryn_xfer_prog_17|2000,0,,0,100,100,100,0,1]");
        Assert.assertEquals(Long.valueOf(17L), actionTap);

        Long userSwipe = TransferNotifier.parseCancelEventLine(
                "I/notification_canceled( 1303): [0|com.android.shell|4117|miravryn_xfer_prog_17|2000,2,100,100,100,0]");
        Assert.assertEquals(Long.valueOf(17L), userSwipe);

        Long appCancel = TransferNotifier.parseCancelEventLine(
                "I/notification_canceled( 1303): [0|com.android.shell|4117|miravryn_xfer_prog_17|2000,8,100,100,100,0]");
        Assert.assertNull(appCancel);
    }
}
