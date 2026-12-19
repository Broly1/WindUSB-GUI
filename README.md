# WindUSB-GUI 🚀

**WindUSB-GUI** is a modern, Rust-based graphical tool for creating bootable Windows USB installers on Linux. It is a GTK4/Libadwaita wrapper based on the original [WindUSB CLI bash script](https://github.com/Broly1/Windusb/blob/main/windusb.sh).

This tool handles partitioning, formatting (FAT32), and automatically splitting large `install.wim` files to ensure UEFI FAT32 compatibility.

**Linux and other ISOs (DD mode):** an ISO that isn't a Windows installer is written to the drive as-is, like `dd`, if it's a *hybrid* ISO, one built to boot from a USB stick (most Linux distributions are). Any other ISO is refused with the reason instead of being written. The detection and the writer are shared with the Android app (`android/core`).

**Bypass Windows 11 requirements (optional, off by default):** for a Windows 11 ISO, a switch on the ISO page adds an `autounattend.xml` to the drive, as Rufus does. Setup then skips the TPM 2.0, Secure Boot and 4 GB RAM checks and doesn't require a Microsoft account: you create a local account during setup, and none is created for you. It is the same file the Android app writes, which was tested in a VM with no TPM, Secure Boot off and 3 GB of RAM.

### 📸 Screenshots

| 1: Device Selection | 2: Wrong ISO Error |
|:---:|:---:|
| <img src="https://raw.githubusercontent.com/Broly1/images/main/windusb-gui/Screenshot_20260211_114628.png" width="400"> | <img src="https://raw.githubusercontent.com/Broly1/images/main/windusb-gui/Screenshot_20260211_114638.png" width="400"> |
| **3: Valid Windows ISO** | **4: Flashing Process** |
| <img src="https://raw.githubusercontent.com/Broly1/images/main/windusb-gui/Screenshot_20260211_114653.png" width="400"> | <img src="https://raw.githubusercontent.com/Broly1/images/main/windusb-gui/Screenshot_20260211_114714.png" width="400"> |

### 1. Host Build Dependencies

On **Ubuntu 24.04**, ensure you have the base development tools and required libraries (note: this will not work on older Ubuntu versions below 24.04):

```bash
sudo apt update
sudo apt install -y build-essential curl wget file libssl-dev pkg-config libpopt-dev uuid-dev libblkid-dev libglib2.0-dev libpango1.0-dev libgtk-4-dev libadwaita-1-dev
curl --proto '=https' --tlsv1.2 -sSf [https://sh.rustup.rs](https://sh.rustup.rs) | sh -s -- -y

```

### 2. Automated Build Engine

The `build.sh` script is a "Portable Build Engine" that automatically downloads, compiles, and bundles:

* **Static System Tools:** `wimlib`, `parted`, `sgdisk`, `util-linux`, and `dosfstools`.
* **Packaging Tools:** `appimagetool` and a standalone `7-Zip` binary.
* **Recursive Libraries:** A deep-scan trace of the GTK4/Libadwaita stack to ensure the AppImage runs on any distribution.

## 🚀 How to Build & Bundle

1. **Clone the repo:**

```bash
git clone [https://github.com/YourUsername/WindUSB-GUI.git](https://github.com/YourUsername/WindUSB-GUI.git)
cd WindUSB-GUI

```

2. **Run the build script:**

```bash
chmod +x build.sh
./build.sh

```

### Build Options

* **Clean Start (`y`):** Re-compiles all C tools from source and performs a **Recursive Library Scan**. Use this for your first build or when moving to a different OS.
* **Rust Only (`n`):** Skips tool compilation and library gathering, only updating the Rust binary. Use this for fast iteration during development.
* **Git Preservation:** The script automatically preserves `.gitkeep` files in `bin-local` and `lib-local` to maintain repository structure.

## 🌍 Translations

WindUSB-GUI follows your system language. Available: **English**, **Brazilian Portuguese**, **Spanish**, **French** and **Esperanto**. The Android app uses the same translations.

To force a language, start it with e.g. `LANGUAGE=es ./WindUSB-x86_64.AppImage`.

Want to add or improve a translation? It only takes one text file in [`po/`](po/), no coding needed. See [po/README.md](po/README.md).

## 📱 Android

WindUSB also runs on Android phones, over USB OTG and without root: see [android/README.md](android/README.md).

## 🛠️ For maintainers

Everything about building, changing and releasing both apps is in [MAINTAINING.md](MAINTAINING.md). The most common tasks:

* **Build the Android APK**, step by step from a clean machine: [Android: build the APK](MAINTAINING.md#android-build-the-apk-step-by-step)
* **Change the `autounattend.xml`** written by "Bypass Windows 11 requirements" (one file for both apps): [Changing autounattend.xml](MAINTAINING.md#changing-autounattendxml-the-bypass)
* **Build the AppImage**: [Desktop](MAINTAINING.md#desktop) and the build options above
* **Add or fix a translation**: [Translations](MAINTAINING.md#translations) and [po/README.md](po/README.md)
* **Test a flash and boot it in a VM**: [Testing](MAINTAINING.md#testing)
* **Publish a release**: [Releasing](MAINTAINING.md#releasing)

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

* **Host OS:** Built and tested on Ubuntu 24.04 (does not work on Ubuntu versions below 24.04).
* **Portability & Compatibility:** Tested and working on Ubuntu 24.04, 26.04, Debian 13, Linux Mint 22.3, Fedora 44, and Arch. The AppImage uses a **Recursive Dependency Trace** to bundle its own graphics and GUI stack, ensuring compatibility across distributions.

## ⚖️ License

[GNU General Public License v3.0](https://www.gnu.org/licenses/gpl-3.0.html).
