# Building WindUSB

WindUSB has two apps in this repository: the Linux desktop app (an AppImage)
and the Android app (an APK). They share the Rust core in `android/core` and
the translations in `po/`.

- [Linux: the AppImage](#linux-the-appimage)
- [Android: the APK](#android-the-apk)

How everything works, how to test a flash and how to publish a release:
[MAINTAINING.md](../MAINTAINING.md).

## Linux: the AppImage

### The easy way: in an Ubuntu 24.04 container

With Docker (or Podman: `DOCKER=podman`), from any distribution:

```bash
git clone https://github.com/Broly1/WindUSB-GUI.git
cd WindUSB-GUI
tools/build-appimage-ubuntu.sh
```

It builds the committed code in a throwaway `ubuntu:24.04` container and
leaves `WindUSB-x86_64.AppImage` and `WindUSB-x86_64.AppImage.zsync` in the
repository folder (10 to 20 minutes). Use this for releases.

### On an Ubuntu 24.04 machine

The AppImage carries the GTK 4 / libadwaita libraries of the system it is
built on, so it runs on that system and newer ones. Build on **Ubuntu
24.04**: older Ubuntu versions don't have the libraries it needs, and a newer
build host makes an AppImage that older distributions can't run.

**1. Dependencies:**

```bash
sudo apt update
sudo apt install -y build-essential curl wget file libssl-dev pkg-config libpopt-dev uuid-dev libblkid-dev libglib2.0-dev libpango1.0-dev libgtk-4-dev libadwaita-1-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
```

**2. Build:**

```bash
git clone https://github.com/Broly1/WindUSB-GUI.git
cd WindUSB-GUI
./build.sh
```

`build.sh` is a portable build engine. It downloads, compiles and bundles:

* **Static system tools:** `wimlib`, `parted`, `sgdisk`, `util-linux` and `dosfstools`.
* **Packaging tools:** `appimagetool` and a standalone `7-Zip` binary.
* **Libraries:** a recursive scan of the GTK 4 / libadwaita stack, so the
  AppImage runs on other distributions.

It asks one question:

* **Clean start (`y`):** recompiles all the tools from source and gathers the
  libraries again. Use it for the first build, or after moving to another
  system.
* **Rust only (`n`):** only rebuilds the WindUSB binary and repacks. Use it
  while developing.

The script keeps the `.gitkeep` files in `bin-local` and `lib-local`. It
replaces the tracked `WindUSB.AppDir/.DirIcon` with a symlink: restore it
before committing with `git checkout -- WindUSB.AppDir/.DirIcon`.

**While developing**, `cargo build` and `cargo run` start the window directly;
flashing needs the AppImage (it starts its root helper through `pkexec`).
`cargo test` also checks every translation file.

## Android: the APK

You need JDK 17, the Android SDK (platform 35), the Android NDK and Rust.
Then, from the `android/` folder:

```bash
cd android
export JAVA_HOME=/path/to/jdk-17
./gradlew assembleDebug -PrustAbis=arm64-v8a   # quick: 64-bit ARM only
./gradlew assembleDebug                        # all four ABIs
```

The APK is `android/app/build/outputs/apk/debug/app-debug.apk`.

Step by step from a clean machine (installing the SDK and NDK, Rust targets,
release builds and signing, installing on a phone, common errors):
[MAINTAINING.md: Android, build the APK](../MAINTAINING.md#android-build-the-apk-step-by-step).
