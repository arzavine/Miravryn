# Miravryn interface localization

Choose **Settings → Language**. Explicit selections change the Launcher and the active session worker immediately. The preference is saved with the existing settings. Upgrading from a profile without a language uses **System default**. Windows reads the current user's display language through `GetUserDefaultUILanguage`. Unsupported languages, including Traditional Chinese, resolve to English. Native system dialogs and Android applications can still use their own languages. [Windows UI language API](https://learn.microsoft.com/windows/win32/api/winnls/nf-winnls-getuserdefaultuilanguage)

## Terminology

| English | Bahasa Indonesia | 简体中文 | Español |
| --- | --- | --- | --- |
| Start mirroring | Mulai pencerminan | 开始镜像 | Iniciar duplicación |
| Wireless debugging | Debugging nirkabel | 无线调试 | Depuración inalámbrica |
| Wireless pairing | Penyambungan nirkabel | 无线配对 | Emparejamiento inalámbrico |
| Pair device | Pasangkan perangkat | 配对设备 | Emparejar dispositivo |
| Pairing code | Kode pairing | 配对码 | Código de emparejamiento |
| Connect | Hubungkan | 连接 | Conectar |
| Pairing port | Port pairing | 配对端口 | Puerto de emparejamiento |
| Connection port | Port koneksi | 连接端口 | Puerto de conexión |
| Authorized | Diotorisasi | 已授权 | Autorizado |
| Ready | Siap | 就绪 | Listo |
| Remembered devices | Perangkat tersimpan | 已保存的设备 | Dispositivos guardados |
| Virtual display | Layar virtual | 虚拟显示屏 | Pantalla virtual |
| Recording | Perekaman | 录制 | Grabación |

## Editing and extending the catalogs

The [catalogs](../crates/miravryn-i18n/locales/) are UTF-8 TSV files with no header. Each row contains a stable identifier, a tab, and a complete message. Keep keys stable when improving English. Keep named parameters such as `{path}` and `{count}` in each translation, moving them as needed for the language. Never embed hardware, network or pairing credentials in examples. Use reserved addresses such as `192.0.2.10` and `[2001:db8::10]`.

Use `tr` for static text, `message` for named parameters and `count` for singular and plural forms. Parameters are substituted once, so braces in filenames and device names stay literal. Use `decimal` for display values. Settings enums, codec and protocol values, paths and externally supplied names retain their original data. Extend the central locale list, system-language mapping and plural and number rules together when adding a catalog. No view-specific language checks are needed for translated messages. The GUI uses the installed Windows Microsoft YaHei UI family for Simplified Chinese and Segoe UI for Latin labels.

Run `cargo test -p miravryn-i18n` for duplicate keys, missing or empty messages, placeholder integrity, system mapping and formatting. Inspect the new language in the native GUI at the normal and minimum sizes before accepting it. English is the defensive fallback. A supported catalog should pass the complete parity check.
