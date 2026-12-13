package com.miravryn.server.control;

import com.miravryn.server.model.Point;
import com.miravryn.server.model.Position;
import com.miravryn.server.model.Size;
import com.miravryn.server.util.Binary;

import org.junit.Assert;
import org.junit.Test;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;

public class ControlAndInputTest {

    @Test
    public void testReadTouchKeyClipboardAndScanFileMessages() throws Exception {
        ByteArrayOutputStream bos = new ByteArrayOutputStream();
        DataOutputStream dos = new DataOutputStream(bos);

        // 1. INJECT_TOUCH_EVENT (type 2): ACTION_DOWN(0), pointerId(-1), pos(100,200,486,1080), pressure=1.0, btn=1, btns=1
        dos.writeByte(ControlMessage.TYPE_INJECT_TOUCH_EVENT);
        dos.writeByte(0);
        dos.writeLong(-1L);
        dos.writeInt(100);
        dos.writeInt(200);
        dos.writeShort(486);
        dos.writeShort(1080);
        dos.writeShort(0xFFFF);
        dos.writeInt(1);
        dos.writeInt(1);

        // 2. SET_CLIPBOARD (type 9): seq=42, paste=true, text="halo"
        dos.writeByte(ControlMessage.TYPE_SET_CLIPBOARD);
        dos.writeLong(42L);
        dos.writeByte(1);
        byte[] clipBytes = "halo".getBytes("UTF-8");
        dos.writeInt(clipBytes.length);
        dos.write(clipBytes);

        // 3. SCAN_FILE (type 22): path="/sdcard/Download/a.txt"
        dos.writeByte(ControlMessage.TYPE_SCAN_FILE);
        byte[] pathBytes = "/sdcard/Download/a.txt".getBytes("UTF-8");
        dos.writeInt(pathBytes.length);
        dos.write(pathBytes);
        dos.flush();

        ControlMessageReader reader = new ControlMessageReader(new ByteArrayInputStream(bos.toByteArray()));
        ControlMessage touch = reader.read();
        Assert.assertEquals(ControlMessage.TYPE_INJECT_TOUCH_EVENT, touch.getType());
        Assert.assertEquals(-1L, touch.getPointerId());
        Assert.assertEquals(100, touch.getPosition().getPoint().getX());
        Assert.assertEquals(1.0f, touch.getPressure(), 0.001f);

        ControlMessage clip = reader.read();
        Assert.assertEquals(ControlMessage.TYPE_SET_CLIPBOARD, clip.getType());
        Assert.assertEquals(42L, clip.getSequence());
        Assert.assertTrue(clip.getPaste());
        Assert.assertEquals("halo", clip.getText());

        ControlMessage scan = reader.read();
        Assert.assertEquals(ControlMessage.TYPE_SCAN_FILE, scan.getType());
        Assert.assertEquals("/sdcard/Download/a.txt", scan.getText());
    }

    @Test(expected = ControlProtocolException.class)
    public void testRejectsOversizedTextMessage() throws Exception {
        ByteArrayOutputStream bos = new ByteArrayOutputStream();
        DataOutputStream dos = new DataOutputStream(bos);
        dos.writeByte(ControlMessage.TYPE_INJECT_TEXT);
        dos.writeInt(ControlMessageReader.INJECT_TEXT_MAX_LENGTH + 1);
        dos.flush();
        ControlMessageReader reader = new ControlMessageReader(new ByteArrayInputStream(bos.toByteArray()));
        reader.read();
    }

    @Test
    public void testDeviceMessageWriterClipboardAndAck() throws Exception {
        ByteArrayOutputStream bos = new ByteArrayOutputStream();
        DeviceMessageWriter writer = new DeviceMessageWriter(bos);
        writer.write(DeviceMessage.createClipboard("utf8-\u2713"));
        writer.write(DeviceMessage.createAckClipboard(99L));
        byte[] raw = bos.toByteArray();
        Assert.assertEquals(0, raw[0]);
        Assert.assertEquals(1, raw[raw.length - 9]);
    }

    @Test
    public void testPositionMapperScalesVideoToPhysicalDisplayAndRejectsStaleSize() {
        PositionMapper mapper = PositionMapper.create(new Size(540, 1200), null, new Size(1080, 2400));
        Point mapped = mapper.map(new Position(270, 600, 540, 1200));
        Assert.assertEquals(new Point(540, 1200), mapped);
        Assert.assertNull(mapper.map(new Position(270, 600, 1200, 540)));
        Assert.assertEquals(1f, Binary.u16FixedPointToFloat((short) 0xFFFF), 0.0001f);
        Assert.assertEquals(-1f, Binary.i16FixedPointToFloat((short) 0x8000), 0.0001f);
    }

    @Test
    public void testKeyCompositionDecomposesAccents() {
        Assert.assertEquals("\u0301e", KeyComposition.decompose('é'));
        Assert.assertNull(KeyComposition.decompose('a'));
    }

    @Test
    public void testPersistentRotationToggleAndCleanUpEncoding() {
        Assert.assertEquals(1, com.miravryn.server.device.Device.computeToggledRotation(0));
        Assert.assertEquals(0, com.miravryn.server.device.Device.computeToggledRotation(1));
        Assert.assertEquals(1, com.miravryn.server.device.Device.computeToggledRotation(2));
        Assert.assertEquals(0, com.miravryn.server.device.Device.computeToggledRotation(3));
    }

    @Test
    public void testLevelMessagesRoundTrip() throws Exception {
        ByteArrayOutputStream bos = new ByteArrayOutputStream();
        DataOutputStream dos = new DataOutputStream(bos);
        dos.writeByte(ControlMessage.TYPE_SET_VOLUME);
        dos.writeShort(500);
        dos.writeByte(ControlMessage.TYPE_SET_BRIGHTNESS);
        dos.writeShort(65535);
        ControlMessageReader reader = new ControlMessageReader(new ByteArrayInputStream(bos.toByteArray()));
        ControlMessage volume = reader.read();
        Assert.assertEquals(ControlMessage.TYPE_SET_VOLUME, volume.getType());
        Assert.assertEquals(500, volume.getPermille());
        ControlMessage brightness = reader.read();
        Assert.assertEquals(ControlMessage.TYPE_SET_BRIGHTNESS, brightness.getType());
        Assert.assertEquals(1000, brightness.getPermille());

        ByteArrayOutputStream out = new ByteArrayOutputStream();
        DeviceMessageWriter writer = new DeviceMessageWriter(out);
        writer.write(DeviceMessage.createVolume(733));
        writer.write(DeviceMessage.createBrightness(12));
        Assert.assertArrayEquals(new byte[]{3, 0x02, (byte) 0xDD, 4, 0x00, 0x0C}, out.toByteArray());
    }

}
