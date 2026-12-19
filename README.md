# WindUSB 🚀

**WindUSB** is a **Linux** and **Android** app that creates bootable USB installers for Windows, and for Linux and other bootable ISOs.

### 🐧 Linux

A GTK4/libadwaita app written in Rust, shipped as an AppImage. It grew out of the original [WindUSB CLI bash script](https://github.com/Broly1/Windusb/blob/main/windusb.sh).

<img src="docs/screenshots/linux-select-iso-bypass.png" width="100%" alt="Linux: Select ISO, a Windows 11 ISO selected, with the Bypass Windows 11 requirements switch on">

### 📱 Android

A Material You app that writes the USB drive over USB OTG, **without root**.

| Select ISO, requirements bypass | Your Windows installer is ready |
|:---:|:---:|
| <img src="docs/screenshots/android-select-iso-bypass.png" width="300" alt="Android: Windows 11 ISO selected on a SanDisk drive, Bypass Windows 11 requirements on"> | <img src="docs/screenshots/android-windows-ready.png" width="300" alt="Android: Your Windows installer is ready, 3:56, Windows 11 requirements bypassed, local account allowed"> |

## ✨ What it does

Both apps do the same thing, with the same code at their core (`android/core`):

* **Windows installers:** the drive gets a GPT partition table and one FAT32 partition with the ISO's files. A large `install.wim` is split automatically, so the drive boots on any UEFI PC.
* **Linux and other ISOs (DD mode):** an ISO that isn't a Windows installer is written to the drive as-is, like `dd`, if it's a *hybrid* ISO, one built to boot from a USB stick (most Linux distributions are). Any other ISO is refused with the reason instead of being written.
* **Bypass Windows 11 requirements (optional, off by default):** for a Windows 11 ISO, a switch adds an `autounattend.xml` to the drive, as Rufus does. Setup then skips the TPM 2.0, Secure Boot and 4 GB RAM checks and doesn't require a Microsoft account: you create a local account during setup, and none is created for you. Tested in a VM with no TPM, Secure Boot off and 3 GB of RAM.
* **Linux only:** while it writes, the app stops your desktop from mounting the drive, so nothing touches it until the flash is done.

## 📥 Get it

Download the latest version from the [releases](https://github.com/Broly1/WindUSB-GUI/releases/latest):

* **Linux:** [`WindUSB-x86_64.AppImage`](https://github.com/Broly1/WindUSB-GUI/releases/latest/download/WindUSB-x86_64.AppImage). Make it executable and run it. It asks for your password only when it writes the drive.
* **Android:** [`WindUSB-android.apk`](https://github.com/Broly1/WindUSB-GUI/releases/latest/download/WindUSB-android.apk). Open it on the phone to install it (allow installing from your browser or file manager when asked). Android 9 or newer, and a USB OTG adapter or a USB-C stick.

To build either app yourself, see [Building](docs/BUILDING.md).

## 🌍 Translations

Both apps follow your system language. Available: **English**, **Brazilian Portuguese**, **Spanish**, **French** and **Esperanto**.

To force a language on Linux, start it with e.g. `LANGUAGE=es ./WindUSB-x86_64.AppImage`.

Want to add or improve a translation? It only takes one text file in [`po/`](po/), no coding needed. See [po/README.md](po/README.md).

## 📚 Documentation

* **[Building](docs/BUILDING.md):** the Linux AppImage (in an Ubuntu 24.04 container, or on Ubuntu 24.04) and the Android APK.
* **[Android app](android/README.md):** how it writes the drive without root.
* **[Maintaining](MAINTAINING.md):** how both apps work, testing, translations, releasing. The most common tasks:
  * [Build the Android APK, step by step](MAINTAINING.md#android-build-the-apk-step-by-step)
  * [Change the `autounattend.xml`](MAINTAINING.md#changing-autounattendxml-the-bypass) written by the bypass (one file for both apps)
  * [Test a flash and boot it in a VM](MAINTAINING.md#testing)
  * [Publish a release](MAINTAINING.md#releasing)

## 🤝 Credits & Appreciation

WindUSB-GUI is only possible thanks to the incredible work of the open-source community. We rely on and extend our gratitude to the following projects:

| Project | Purpose | Link |
| --- | --- | --- |
| **wimlib** | Handling Windows Imaging files (.wim) | [wimlib.net](https://wimlib.net/) |
| **GNU Parted** | Partition manipulation and partprobe | [gnu.org/s/parted](https://www.gnu.org/software/parted/) |
| **GPT Fdisk** | GPT partitioning (sgdisk) | [rodsbooks.com/gdisk](https://www.rodsbooks.com/gdisk/) |
| **util-linux** | wipefs and block device management | [kernel.org](https://github.com/util-linux/util-linux) |
| **dosfstools** | FAT32 filesystem creation | [github.com/dosfstools/dosfstools](https://github.com/dosfstools/dosfstools) |
| **7-Zip** | ISO verification and extraction | [7-zip.org](https://www.7-zip.org/) |
| **AppImageTool** | Packaging and portability | [appimage.org](https://appimage.org/) |

## ⚠️ Current Status

* **Build host:** Ubuntu 24.04 (see [Building](docs/BUILDING.md)).
* **Linux compatibility:** Tested and working on Ubuntu 24.04, 26.04, Debian 13, Linux Mint 22.3, Fedora 44, and Arch. The AppImage uses a **Recursive Dependency Trace** to bundle its own graphics and GUI stack, ensuring compatibility across distributions.

## ⚖️ License

[GNU General Public License v3.0](https://www.gnu.org/licenses/gpl-3.0.html).
