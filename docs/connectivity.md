# Intelligent Connectivity development guide

This guide covers the **1.1.0** Launcher.

## Pair an Android device

1. In Miravryn, open **Devices → Wireless pairing → Scan QR code**.
2. On Android 11 or later, open **Developer options → Wireless debugging → Pair device with QR code** and scan the invitation. Keep both devices on the same local network.
3. Wait for **Ready** in Connected devices. Pairing and connection are separate. Start mirroring from the Launcher when you are ready.

Both pairing tabs have a **How to pair?** guide. If Android omits the QR option, open **Manual pairing** and select **Pair device with pairing code** on Android. Copy the whole address into **IP address & pairing port**, then enter the six digits into **Pairing code**. Documentation examples include `192.0.2.10:12345` and `[2001:db8::10]:12345`.

Miravryn looks up the connection port after pairing. If it cannot finish automatically, it displays **Finish connecting**. Use the address and connection port from the **main Wireless debugging screen**. The pairing-code dialog shows a separate pairing port. To use a pairing you already have, choose **Already paired?** on the Manual pairing tab.

## Connect again

The Launcher remembers a wireless device after it verifies both ADB authorization and the device identity. Select **Connect** from Remembered devices. A classic Wi-Fi entry can offer its saved address for an explicit connection. A remembered Wireless debugging device with no current advertisement offers manual address entry.

Enable **Automatically reconnect to the last wireless device** to use current discovery information for the last verified Wireless debugging device. The Launcher limits retries and does not start mirroring. **Disconnect** suppresses automatic reconnection until a successful intentional connection. **Forget** removes the local record. To revoke trust, forget the computer in Android's Wireless debugging settings.

## Discovery and development launch

Automatic discovery needs DNS-SD/mDNS on the local network, over IPv4 in this build. Guest networks, client isolation and multicast filtering can prevent discovery. Manual setup remains available. An advertisement on its own does not make a phone Ready.

From the development workspace, with the runtime already staged, use PowerShell:

```powershell
$env:MIRAVRYN_SERVER_PATH = (Resolve-Path 'dist/windows/stage/Miravryn/miravryn-server.jar').Path
.\scripts\run-miravryn-gui.cmd
```

The existing Windows launcher runs `target/release/miravryn-ui.exe`. It finds ADB in the staged runtime automatically. An explicit `ADB` override still takes precedence. Android's pairing secrets and ADB keys are separate from Miravryn preferences.
