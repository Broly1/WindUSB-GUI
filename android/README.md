# WindUSB for Android

Create bootable Windows USB drives from an Android phone, over USB OTG, **without root**.
It does what the desktop WindUSB-GUI does (GPT, one FAT32 partition, the ISO's files,
`install.wim` split for FAT32), with a Material 3 (Material You) interface.

- **Windows ISOs**: GPT + FAT32, files copied, `install.wim` split into `.swm` parts.
  Optional, off by default, Windows 11 only: **Bypass Windows 11 requirements**, an
  `autounattend.xml` (like Rufus') that skips the TPM 2.0 / Secure Boot / RAM checks
  and drops the Microsoft account requirement, so setup lets you create a local
  account (`unattend.rs`). Tested in a VM with 2 GB RAM, no TPM and no Secure Boot:
  without it setup refuses, with it Windows installs and offers a local account
  offline.
- **Linux and other OSes**: hybrid ISOs are written as-is (DD mode, `dd.rs`). Only
  ISOs built for that are accepted: an El Torito boot record plus an MBR/GPT
  partition table that fits in the image. Plain ISOs that wouldn't boot from USB
  are refused.

## How it works without root

Android never lets an app open `/dev/block/sdX`, so the desktop's tools
(`sgdisk`, `mkfs.fat`, `wipefs`, `mount`, `7z`) cannot run on the stick. After the
user grants USB permission, Android gives the app the raw USB device instead, and
the Rust core does the rest itself:

| Desktop tool          | Android replacement (Rust, `core/src/`)                         |
|-----------------------|------------------------------------------------------------------|
| kernel `usb-storage`  | `usb.rs`: Bulk-Only Transport + SCSI over `usbdevfs` ioctls       |
| `wipefs`, `sgdisk`    | `gpt.rs`: protective MBR + GPT, 1 MiB aligned, type 0700        |
| `mkfs.fat`, `mount`   | `fat32.rs`: FAT32 formatter and sequential writer (LFN support)  |
| `7z`                  | `iso.rs`: UDF (Windows ISOs) and ISO 9660/Joliet reader          |
| `wimlib-imagex split` | `wimsplit.rs`: streaming WIM splitter                            |
| `i18n.rs` + `po/`     | the very same file and catalogs, shared with the desktop app     |

Kotlin (`app/`) is only the UI and the Android plumbing: Compose screens, the USB
permission prompt, the file picker and a foreground service.

The install image is copied straight from the ISO when it fits in FAT32's 4 GB limit.
A bigger `install.wim` is split by `wimsplit.rs` in a single pass, ISO → stick: it
reads the WIM's header and blob table, assigns resources to 3400 MB parts exactly
like `wimlib_split()`, and writes each `.swm` front to back with its final header,
copying the compressed resources as-is (no recompression, like DISM). No temporary
files and no phone storage are needed. WIMs with solid (LZMS) resources can't be
split this way and are reported as an error; Microsoft's ISOs don't use them in
`install.wim`.

There are no C dependencies: the whole core is Rust. To check the splitter with
wimlib on a PC:

```bash
cargo run --release --example wimsplit -- Win11.iso out/      # or an install.wim
wimlib-imagex verify out/install.swm --ref="out/install*.swm"
```

## Layout

```
android/
├── core/            Rust core -> libwindusb.so (JNI)
├── app/             Kotlin / Jetpack Compose app
└── native/
    └── build-rust.sh     cross-compiles the core; Gradle runs it before each build
```

## Building

Step-by-step instructions (installing the SDK/NDK, signing, installing on a
phone, common errors): [../MAINTAINING.md](../MAINTAINING.md#android-build-the-apk-step-by-step).
In short:

Requirements: JDK 17 (Gradle fails with Java 8), the Android SDK (platform 35), the NDK, and Rust.

```bash
# Rust targets (with rustup). Without rustup, build-rust.sh falls back to
# building std from source, which needs the rust-src component.
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android

export ANDROID_HOME=~/Android/Sdk ANDROID_NDK_HOME=/path/to/ndk
cd android
gradle assembleDebug                      # all ABIs
gradle assembleDebug -PrustAbis=arm64-v8a # one ABI, faster while developing
```

## Testing the core without a phone

The core runs on the PC against a disk image file, so you can check its output with
the usual tools:

```bash
cd android/core
cargo test
truncate -s 8G disk.img
cargo run --release --example flash_image -- Win11.iso disk.img /var/tmp
sgdisk -v disk.img
```


## Translations

The app follows the phone's language, with the same catalogs as the desktop app
(`../po/`, embedded by `core/build.rs`): English, Brazilian Portuguese, Spanish,
French and Esperanto. Screen text goes through `t()`/`tf()`, core messages
through `tr_msg`. See [../MAINTAINING.md](../MAINTAINING.md#translations).

## More

Building, testing (including VM boot tests), releasing and known pitfalls for
both apps: [../MAINTAINING.md](../MAINTAINING.md).

## Requirements on the phone

- Android 9 (API 28) or newer, with USB host (OTG) support.
- A USB drive of 8 GB or more, plugged in with an OTG adapter or a USB-C stick.
