# WindUSB for Android

The Android app writes bootable USB drives from a phone, over USB OTG, **without
root**. It produces the same drive as the Linux app:

- **Windows ISOs:** a GPT partition table with one FAT32 partition holding the
  ISO's files. An `install.wim` over FAT32's 4 GB file limit is split into
  `.swm` parts.
- **Linux and other hybrid ISOs (DD mode):** the ISO is written to the drive
  byte for byte. Only hybrid ISOs are accepted (an El Torito boot record plus an
  MBR or GPT partition table in the image), because only those boot from USB.
  Any other ISO is refused with the reason.
- **Bypass Windows 11 requirements** (optional, off by default, Windows 11 ISOs
  only): adds an `autounattend.xml` that skips the TPM 2.0, Secure Boot and RAM
  checks and the Microsoft account requirement. See
  [Changing autounattend.xml](../MAINTAINING.md#changing-autounattendxml-the-bypass).

Requires Android 9 (API 28) or newer with USB host (OTG) support, and a drive
big enough for the ISO (the app checks this before writing).

## How it works without root

Android doesn't let apps open block devices such as `/dev/block/sdX`, so none of
the tools the Linux app uses can run on the phone. What Android does allow,
once the user grants USB permission, is raw access to the USB device. The app
uses it to do all the work in its own Rust code (`core/`), with no external
tools and no C libraries:

| The Linux app uses                     | The Android app uses instead (`core/src/`)                              |
|----------------------------------------|-------------------------------------------------------------------------|
| the kernel's `usb-storage` driver      | `usb.rs`: USB mass storage (Bulk-Only Transport + SCSI) over `usbdevfs` ioctls |
| `wipefs`, `sgdisk`                     | `gpt.rs`: wipes old signatures, writes a protective MBR + GPT with one 1 MiB-aligned partition (type 0700) |
| `mkfs.fat`, `mount`                    | `fat32.rs`: formats FAT32 and writes the files in one sequential pass (long file names supported) |
| `7z`                                   | `iso.rs`: reads UDF (Windows ISOs) and ISO 9660/Joliet                   |
| `wimlib-imagex split`                  | `wimsplit.rs`: splits `install.wim` straight from the ISO onto the drive |

The rest of the core:

- `flash.rs`: the Windows write, step by step (the same steps as the Linux app).
- `dd.rs`: DD mode, checks that the ISO is hybrid and writes it raw.
- `unattend.rs`: generates the bypass `autounattend.xml`.
- `block.rs`: the block device interface, implemented by the USB driver and,
  for tests, by a disk image file.
- `jni_api.rs`: the functions the Kotlin app calls (`core/Core.kt` declares them).
- `donate.rs`, `util.rs`: donation links and QR code, small shared helpers.
- Translations: the core includes the Linux app's `src/i18n.rs` and embeds the
  same `po/` catalogs (`core/build.rs`), so both apps share one set of
  translations.

The Linux app depends on this crate too (`windusb-core` in the top-level
`Cargo.toml`) and uses `dd.rs`, `unattend.rs` and part of `flash.rs`, so a
change there affects **both apps**. See
[What is shared](../MAINTAINING.md#what-is-shared).

### Splitting install.wim

When `install.wim` fits in FAT32 it is copied as-is. Otherwise `wimsplit.rs`
splits it in a single pass from the ISO to the drive: it reads the WIM's header
and blob table, assigns resources to 3400 MB parts the way `wimlib_split()`
does, and writes each `.swm` front to back with its final header. Compressed
resources are copied unchanged (no recompression, like DISM), so no temporary
files or phone storage are needed. WIMs with solid (LZMS) resources can't be
split this way and are refused with an error; Microsoft's ISOs don't use them in
`install.wim`.

### The Kotlin app

`app/` is the user interface and the Android integration only:

| File | Role |
|------|------|
| `MainActivity.kt`, `ui/` | Jetpack Compose screens (Material 3 / Material You) and `MainViewModel` |
| `usb/UsbDrives.kt` | Finds USB mass storage devices, asks for permission, opens and claims them |
| `usb/DriveHold.kt` | Keeps a finished drive claimed until it is unplugged, so Android doesn't mount it and leave it dirty |
| `FlashService.kt` | Foreground service that runs the write with a wake lock and a progress notification |
| `core/Core.kt` | The JNI declarations for `libwindusb.so` |

The core logs to logcat with tags `windusb-<module>`:

```bash
adb logcat -v time | grep windusb-
```

## Layout

```
android/
├── core/                 Rust core, built as libwindusb.so (JNI)
│   ├── src/
│   └── examples/         command line tools to test the core on a PC
├── app/                  Kotlin / Jetpack Compose app
└── native/
    └── build-rust.sh     cross-compiles the core for each ABI (Gradle runs it)
```

## Building

Full instructions (SDK, NDK, signing, installing on a phone, common errors):
[Build the Android APK, step by step](../MAINTAINING.md#android-build-the-apk-step-by-step).

Quick version, with JDK 17, the Android SDK (platform 35), the NDK and Rust
installed:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android
export ANDROID_HOME=~/Android/Sdk ANDROID_NDK_HOME=/path/to/ndk
cd android
./gradlew assembleDebug                        # all ABIs
./gradlew assembleDebug -PrustAbis=arm64-v8a   # one ABI, faster while developing
```

Without rustup, `native/build-rust.sh` builds the standard library from source
(`-Zbuild-std`), which needs the `rust-src` component.

## Testing the core without a phone

The core runs on a PC against a disk image file, so its output can be checked
with the usual tools:

```bash
cd android/core
cargo test

# What would the app do with these ISOs? (Windows, DD mode, or refused and why)
cargo run --release --example iso_kind -- a.iso b.iso

# A full Windows write to a disk image (add --bypass for the autounattend.xml)
truncate -s 16G disk.img
cargo run --release --example flash_image -- Win11.iso disk.img
sgdisk -v disk.img

# Split an install.wim (or the one inside an ISO) and check it with wimlib
cargo run --release --example wimsplit -- Win11.iso out/
wimlib-imagex verify out/install.swm --ref="out/install*.swm"

# Print the bypass autounattend.xml
cargo run --release --example unattend_xml -- amd64
```

End-to-end tests on a real drive and boot tests in a VM:
[Testing](../MAINTAINING.md#testing).

## Translations

The app follows the phone's language. Screen text goes through `t()` / `tf()`
(`core/Core.kt`); messages from the core go through `tr_msg` in `jni_api.rs`.
To add or update a translation, see [po/README.md](../po/README.md) and
[Translations](../MAINTAINING.md#translations).
