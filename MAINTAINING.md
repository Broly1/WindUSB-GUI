# Maintaining WindUSB

How the two apps are put together, how to build, test and release them, and the
traps that already cost time once. For users, see [README.md](README.md) (desktop)
and [android/README.md](android/README.md) (phone). For translators, see
[po/README.md](po/README.md).

## Repository map

```
src/                  Desktop app (GTK4 + libadwaita), one binary:
  main.rs               GUI, and the root helper (same binary, --flash)
  i18n.rs               .po loader + tr/trf/tr_msg (also compiled into android/core)
  about.rs donate.rs links.rs
build.rs              Embeds po/*.po into the desktop binary
build.sh              Builds the AppImage (tools, libs, Rust, appimagetool)
WindUSB.AppDir/       AppImage skeleton: AppRun, .desktop, icons (bin-local/lib-local are build output)
po/                   Translations, shared by BOTH apps (windusb.pot + <lang>.po)
android/
  core/               Rust core (libwindusb.so on Android, an rlib for the desktop)
  app/                Kotlin / Jetpack Compose UI
  native/build-rust.sh  Cross-compiles core/ for each ABI (Gradle runs it)
art/icon/             Icon source (make_svg.py) and render.sh
tools/po_coverage.py  Finds user-facing strings missing from po/
```

### What is shared

| Shared piece | Used by desktop | Used by Android |
|---|---|---|
| `po/*.po` | `build.rs` embeds them | `android/core/build.rs` embeds the same files |
| `src/i18n.rs` | `mod i18n` | `#[path = "../../../src/i18n.rs"]` in `android/core/src/lib.rs` |
| `android/core` `dd.rs` | `dd::probe`, `dd::write` (DD mode) | same |
| `android/core` `unattend.rs` | `bypass_xml`, `arch_name` | same |
| `android/core` `flash.rs` | `check_iso` (Windows build/arch for the bypass), `Reporter` trait | the whole flasher |

The desktop depends on the core through `windusb-core = { path = "android/core" }`
in `Cargo.toml` (crate name `windusb`). A change in `dd.rs` or `unattend.rs`
changes **both** apps: test both.

## Desktop app

### Two processes

The GUI runs as the user. Flashing needs root, so the GUI starts the same binary
through `pkexec <appimage> --flash <device> <iso> [--bypass]` (`spawn_helper`).
The helper (`helper_main`):

- Talks to the GUI on **stdout**, one line per message:
  `PROGRESS <fraction> <text>`, `PULSE <text>`, `DONE`, `ERROR <text>`.
  Text is always **English**; the GUI translates it with `tr_msg`
  (see [Translations](#translations)).
- Treats **EOF on stdin** as "cancel" (the GUI closing, crashing or being
  killed closes the pipe). SIGINT/TERM/HUP/QUIT also cancel (self-pipe in
  `install_signal_handlers`). `begin_cancel` kills the running tool and has a
  5 s failsafe that cleans up and exits.
- Logs everything to **stderr** as `[seconds] [tag] message`. Run the AppImage
  from a terminal to see it; the helper's log appears there too.
- Always ends in `cleanup_dirs()`: unmounts and removes its temp dirs and the
  automount block, even after a panic (`catch_unwind`). Leftovers of a
  hard-killed helper (SIGKILL, power loss) are removed at the next start by
  `sweep_stale_dirs` / `sweep_stale_automount_rules` (only for dead PIDs).

The helper re-checks everything itself and never trusts the GUI:
`validate_drive` refuses anything that isn't a whole USB disk under `/dev`.

### How an ISO is written

`flash()` decides, in this order, the same way the GUI's `classify_iso` does:

1. **Windows** (`7z l` lists `sources/install.wim` or `install.esd`):
   wipe, GPT with one FAT32 partition (`sgdisk`, `mkfs.fat -F32`, label
   `WINDUSB`), mount it, extract `install.wim/esd` to a temp dir on disk
   (`pick_work_dir`: `/var/tmp`, `/tmp` unless RAM-backed, then the ISO's
   folder), copy everything else from the ISO to the stick, then
   `wimlib-imagex split ... 3400` into `install.swm`, `install2.swm`, ...
   (an `install.esd` over 4 GB can't be stored and is refused). Then `sync`
   and unmount, with progress from `/proc/meminfo` Dirty+Writeback.
2. **DD mode** (not Windows, but `dd::probe` accepts it): the ISO is written to
   the drive as-is, like `dd`, by `flash_dd`. Only *hybrid* ISOs are accepted:
   ISO 9660 + El Torito, plus an MBR/GPT partition table that fits in the image
   (that's what makes a USB stick boot). The device is opened with `O_EXCL`
   (fails if anything still has it mounted); `LinuxDisk` syncs every 32 MiB so
   progress follows the stick and the final sync is short; the drive's last MiB
   is zeroed so an old backup GPT can't confuse firmware; then `partprobe`.
3. **Anything else** is refused with `dd::probe`'s reason ("This ISO is not
   bootable", ...), shown on the ISO page.

A DD-written stick looks odd in file managers, and that is correct: the ISO 9660
filesystem starts at byte 0 (so the whole disk reads as `iso9660`), and the only
real partition is a small EFI one (Pop!_OS: entry 1 is a type-0 placeholder, so
there is no `sdb1`, only `sdb2`, 4 MB, type `ef`). `dd`, Etcher and Rufus (DD)
give the same result.

### Bypass Windows 11 requirements

Optional and off by default. The GUI shows the switch only for a Windows 11 ISO
(`check_iso(..).is_windows_11()`: build 22000+, or build unknown) and turns it
off whenever an ISO is picked. With `--bypass`, after the ISO's files are on the
stick the helper writes `autounattend.xml` to its root (`bypass_xml` from
`android/core/src/unattend.rs`, architecture from the ISO's WIM). Windows Setup
reads it from removable drives by itself:

- `windowsPE`: `LabConfig` `BypassTPMCheck`, `BypassSecureBootCheck`,
  `BypassRAMCheck`; accept the EULA; empty product key (the user still picks
  the edition).
- `specialize`: `OOBE\BypassNRO` (no network requirement).
- `oobeSystem`: `HideOnlineAccountScreens` (no Microsoft account; the user
  creates a local account in setup; no account is created by the file).

FAT32 names are case-insensitive, so it replaces any `autounattend.xml` the ISO
brought. Both apps write the identical file. To change it, see
[Changing autounattend.xml](#changing-autounattendxml-the-bypass).

### Automount block

Without it, the desktop (KDE, GNOME) mounts the stick read-write as soon as the
kernel re-reads its partitions: after `mkfs` (in the middle of a Windows flash,
while the helper writes to it) and after the flash. A read-write mount changes
the stick: the kernel sets the FAT "dirty" flag (byte 37 of a FAT12/16 boot
sector, byte 65 on FAT32), and reading files updates their access dates.

So for the whole flash, `block_automount` writes
`/run/udev/rules.d/99-windusb-<pid>.rules` matching the target disk and its
partitions, with `UDISKS_IGNORE=1` and `UDISKS_AUTO=0`, reloads udev and applies
it with `udevadm trigger --action=change`. KDE's Solid honours only
`HintIgnore` (`UDISKS_IGNORE`), GNOME honours both. At the end `settle_udev`
waits for the last uevents (the partition re-read, closing the device) while
the rule still applies, then `unblock_automount` removes it without
re-triggering: the stick stays hidden until it is unplugged, then shows up
normally. `/run` is a tmpfs, so a rule can't survive a reboot.

Check it during a flash:

```bash
ls /run/udev/rules.d/                                    # 99-windusb-<pid>.rules
udevadm info -q property /dev/sdX | grep UDISKS_         # IGNORE=1, AUTO=0
findmnt -rn -o SOURCE,TARGET | grep sdX                  # only the helper's /tmp/windusb_usb_<pid>
```

## Android app

See [android/README.md](android/README.md) for how it works without root (the
Rust core is its own USB mass-storage driver, GPT writer, FAT32 formatter, ISO
reader and WIM splitter). Kotlin is only UI and plumbing: `FlashService` (a
foreground service that runs the flash), `MainViewModel`, Compose screens.

- Strings shown on screen go through `t("...")` / `tf("... {} ...", value)`
  (`core/Core.kt`), which call the core's `tr`. Messages from the core
  (progress, errors) are translated in `jni_api.rs` with `tr_msg`.
- The core logs to logcat with tags `windusb-<tag>` (`flash`, `iso`, `dd`,
  `usb`): `adb logcat -v time | grep windusb-`.

## Building

### Desktop

```bash
cargo build            # debug; the GUI runs, flashing needs the AppImage (pkexec)
cargo test             # also validates every po/*.po
./build.sh             # AppImage: answer y the first time, n afterwards
```

`build.sh`:

- **y (clean start)** downloads appimagetool and 7-Zip, compiles wimlib,
  util-linux (lsblk, wipefs), gptfdisk (sgdisk), parted (partprobe) and
  dosfstools (mkfs.fat) statically into `WindUSB.AppDir/bin-local`, and
  gathers the GTK/libadwaita libraries into `lib-local`. Needs the network.
  The README's host is Ubuntu 24.04: libraries are copied from the build host,
  so build on the oldest distribution you want to support.
- For a release, use `tools/build-appimage-ubuntu.sh` instead: the same
  clean build, inside an Ubuntu 24.04 container (see [Releasing](#releasing)).
- **n (fast)** only rebuilds the Rust binary and repacks. It reuses
  `bin-local`/`lib-local` from the last clean build.
- It replaces the tracked `WindUSB.AppDir/.DirIcon` with a symlink. Restore it
  before committing: `git checkout -- WindUSB.AppDir/.DirIcon`.
- `Cargo.lock` is gitignored in this repository.

### Android: build the APK, step by step

You need four things: **JDK 17**, the **Android SDK** (platform 35), the
**Android NDK**, and **Rust**. Android Studio is not required.

**1. JDK 17.** Gradle fails with Java 8 ("Dependency requires at least JVM
runtime version 11"). Any JDK 17 works (your distribution's `jdk17-openjdk` /
`openjdk-17-jdk` package, or the one inside Android Studio). You only have to
point `JAVA_HOME` at it; the system default can stay as it is.

**2. Android SDK and NDK.** With Android Studio: *SDK Manager*, install
*Android SDK Platform 35*, *Android SDK Build-Tools* and *NDK (Side by side)*.
Without it, with Google's command-line tools:

```bash
sdkmanager --sdk_root=$HOME/Android/Sdk "platforms;android-35" "build-tools;35.0.0" "ndk;27.2.12479018"
```

`build-rust.sh` finds the NDK under `$ANDROID_HOME/ndk/`, in
`$ANDROID_NDK_HOME`, or in `/opt/android-ndk`.

**3. Rust targets** (once):

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android
```

Without rustup (a distribution's Rust), install its `rust-src` component
instead: the standard library is then built from source automatically.

**4. Tell Gradle where the SDK is**, once, in `android/local.properties`
(gitignored, Android Studio writes it for you):

```properties
sdk.dir=/home/you/Android/Sdk
```

**5. Build.** From the `android/` folder:

```bash
cd android
export JAVA_HOME=/path/to/jdk-17

./gradlew assembleDebug -PrustAbis=arm64-v8a   # quick: only 64-bit ARM (almost every phone)
./gradlew assembleDebug                        # all four ABIs
./gradlew assembleRelease                      # minified release build
```

The first run downloads Gradle 8.11 and the libraries (a few minutes). Gradle
runs `native/build-rust.sh` first, which compiles the Rust core
(`android/core`) into `libwindusb.so` for each ABI; the core is rebuilt when
`core/` or `po/` changes (its `build.rs` embeds the translations).

**6. Find the APK.**

| Command | APK |
|---|---|
| `assembleDebug` | `app/build/outputs/apk/debug/app-debug.apk` |
| `assembleRelease` | `app/build/outputs/apk/release/app-release.apk` |

The release build is still signed with the **debug key**
(`signingConfig = signingConfigs.getByName("debug")` in
`app/build.gradle.kts`). Before publishing on a store, create a release key
(`keytool -genkeypair -v -keystore windusb.jks -keyalg RSA -keysize 4096
-validity 10000 -alias windusb`), keep it out of git, and add a
`signingConfigs { create("release") { ... } }` that reads its passwords from
`~/.gradle/gradle.properties`. Phones refuse to update an app signed with a
different key, so pick the key once.

**7. Install on a phone.** Enable *Developer options → USB debugging* (or
*Wireless debugging*), then:

```bash
adb devices                                             # the phone must be listed as "device"
adb install -r app/build/outputs/apk/debug/app-debug.apk
adb logcat -v time | grep windusb-                      # the core's log while you test
```

**Never reinstall while a flash runs on the phone**: the update kills the app
mid-write (and wipes the result screen). Check first:

```bash
adb shell dumpsys activity services io.github.windusb/.FlashService | grep -q ServiceRecord && echo RUNNING
```

To try a language without changing the phone's: `adb shell cmd locale
set-app-locales io.github.windusb --locales pt-BR` (Android 13+;
`--locales ""` goes back to the phone's language).

**If the build fails**

| Message | Fix |
|---|---|
| `Dependency requires at least JVM runtime version 11` | `JAVA_HOME` points at Java 8: use a JDK 17 |
| `SDK location not found` | create `android/local.properties` (step 4) |
| `NDK not found: set ANDROID_NDK_HOME` | install the NDK (step 2) or export `ANDROID_NDK_HOME` |
| `can't find crate for 'std'` / `target may not be installed` | `rustup target add ...` (step 3) |
| `INSTALL_FAILED_UPDATE_INCOMPATIBLE` on install | the installed app has another signature: uninstall it first (this deletes its data) |

**Never reinstall while a flash runs on the phone**: the update kills the app
mid-write (and wipes the result screen). Check first:

```bash
adb shell dumpsys activity services io.github.windusb/.FlashService | grep -q ServiceRecord && echo RUNNING
```

## Testing

### Automated

```bash
cargo test                              # desktop + po validation
(cd android/core && cargo test)         # core
python3 tools/po_coverage.py            # no untranslated strings
(cd android/core && cargo run --release --example iso_kind -- a.iso b.iso)
#   -> "Windows (build .., arch .., offer bypass: ..)", "DD mode (..)" or "refused: <reason>"
```

### A flash, end to end

Test both apps with at least: a Windows 11 ISO with the bypass on, a Linux
hybrid ISO (DD), and a plain data ISO (must be refused with a reason).

Verify the stick **without changing it**: any read-write mount changes it
(dirty flag, access dates), so mount read-only only:

```bash
udisksctl mount -b /dev/sdX1 -o ro
wimlib-imagex verify /run/media/$USER/WINDUSB/sources/install.swm \
    --ref='/run/media/$USER/WINDUSB/sources/install*.swm'      # reads all parts
xmllint --noout /run/media/$USER/WINDUSB/autounattend.xml
udisksctl unmount -b /dev/sdX1

# DD mode: the stick must equal the ISO byte for byte
sudo cmp -l -n "$(stat -c %s distro.iso)" distro.iso /dev/sdX | wc -l   # 0
```

If `cmp` reports a byte, find out where before blaming the writer: byte 37 of a
FAT boot sector is the dirty flag, offset 18 of a 32-byte directory entry is a
last-access date. Both mean something mounted it read-write afterwards.

`/sys/block/sdX/stat` (field 7) counts the sectors written to the device since
it was plugged in: a quick way to confirm a write really reached the stick.

### Boot test in a VM

Pass the real stick through as a USB device (by `vendor:product` from `lsusb`)
and boot it first. For the bypass, give the VM exactly what Windows 11 refuses:
no TPM, Secure Boot off, 3 GB of RAM, and a network (so the Microsoft account
would be forced without the bypass):

```bash
virt-install --connect qemu:///system --name windusb-test --osinfo win11 \
  --memory 3072 --vcpus 4 --cpu host-passthrough \
  --boot loader=/usr/share/edk2/x64/OVMF_CODE.4m.fd,loader.readonly=yes,loader.type=pflash,loader.secure=no,nvram.template=/usr/share/edk2/x64/OVMF_VARS.4m.fd \
  --tpm none \
  --disk pool=default,size=64,format=qcow2,bus=sata,boot.order=2 \
  --hostdev 0781:55a9,boot.order=1 --controller usb,model=qemu-xhci \
  --network network=default,model=e1000e --graphics spice --video qxl --noautoconsole
```

- Expected: no "This PC can't run Windows 11"; after the first reboot, a local
  account instead of the Microsoft sign-in.
- SATA disk and e1000e NIC: Windows Setup has drivers for them (virtio needs
  extra drivers).
- For a Linux stick: `--osinfo linux2024 --memory 4096 --disk none`; it should
  reach the live desktop.
- Unmount the stick on the host first (`udisksctl unmount`); while the VM runs
  the stick disappears from the host.

## Changing autounattend.xml (the bypass)

There is **one** place to edit, for both apps:
`android/core/src/unattend.rs`, function `bypass_xml(arch)`. The desktop
helper and the Android flasher both call it, so after a change you rebuild
both apps and they write the new file.

**1. See what it writes now:**

```bash
cd android/core
cargo run --example unattend_xml            # prints the file (amd64)
cargo run --example unattend_xml -- arm64   # x86 / amd64 / arm64
```

**2. Know the structure.** An unattend file has *passes*, which Windows Setup
runs at different moments. Each pass holds *components* (settings groups),
and every component must carry the image's `processorArchitecture`;
`component("Name")` in `bypass_xml` writes that header for you.

| Pass | When it runs | What WindUSB puts there |
|---|---|---|
| `windowsPE` | Setup's first screens, booted from the stick | `Microsoft-Windows-Setup`: EULA, empty product key, the three `LabConfig` keys (TPM, Secure Boot, RAM) |
| `specialize` | First boot from the disk, before the welcome screens | `Microsoft-Windows-Deployment`: `BypassNRO` (no network required) |
| `oobeSystem` | The welcome screens (region, account, ...) | `Microsoft-Windows-Shell-Setup`: `HideOnlineAccountScreens` (local account) |

**3. Make the change.** Typical edits:

- *Another registry key in the same pass*: add one more
  `RunSynchronousCommand` with the next `<Order>` number. Commands run in
  order; numbers must be unique within a `RunSynchronous` block. In
  `windowsPE` add the key name to the list in the `for` loop; the loop
  numbers them.
- *A new setting of an existing component* (e.g. another `<OOBE>` option):
  add its element inside that component. Element names and their order come
  from Microsoft's
  [Unattended Windows Setup Reference](https://learn.microsoft.com/windows-hardware/customize/desktop/unattend/);
  each setting's page says which passes accept it.
- *A new pass or component*: copy one of the three blocks: `<settings
  pass="...">`, then `component("Microsoft-Windows-...")`, then your elements,
  then `</component></settings>`.

Things to keep:

- **No account is created by the file.** It only removes the Microsoft
  account requirement; the user names their local account in setup. Don't
  add `UserAccounts`/`LocalAccounts` or passwords: a file on a USB stick is
  readable by anyone.
- **No product key** beyond the empty `<Key />`: it makes setup show the
  edition list instead of asking for a key.
- **Escape XML special characters** (`&` → `&amp;`, `<` → `&lt;`) inside
  values, and double the backslashes in Rust strings (`HKLM\\SYSTEM`).

**4. Update the test** at the bottom of `unattend.rs` (`fn xml()`): assert
that your new setting is present, and keep the checks that matter (three
`processorArchitecture`, no `LocalAccount`).

**5. Check it:**

```bash
cd android/core
cargo test
cargo run --example unattend_xml > /tmp/autounattend.xml
xmllint --noout /tmp/autounattend.xml      # well-formed
```

**6. Test it for real**: rebuild an app, flash a Windows 11 ISO with the
bypass on, and boot it in the VM described in
[Boot test in a VM](#boot-test-in-a-vm) (no TPM, Secure Boot off, 3 GB of
RAM, network on). Then go through all of setup up to the desktop: a mistake in
`specialize` or `oobeSystem` only shows up after the first reboot.
Setup's own log, if it stops with "Windows could not parse or process the
unattend answer file": press **Shift+F10** in setup and read
`X:\Windows\Panther\setupact.log` (windowsPE pass) or
`C:\Windows\Panther\UnattendGC\setupact.log` (later passes).

**7. Update the comment at the top of `unattend.rs`** and the bypass
description in this file, README.md and android/README.md if what the
bypass does changed. If the switch's text on screen changes, its translations
too ([Translations](#translations)).

## Translations

One catalog for both apps: `po/windusb.pot` (template) and `po/<lang>.po`
(currently `es`, `pt_BR`, `fr`, `eo`). msgids are the exact English strings;
`{}` stands for a runtime value, and `tr_msg` matches any value there, so
`"Writing image: 120 / 2944 MB"` finds `"Writing image: {} / {} MB"`.

Adding or changing a user-facing string, in any of:

| Where | Wrap it with |
|---|---|
| Desktop GUI (`src/`) | `tr("...")`, `trf("... {} ...", &[value])` |
| Desktop helper messages | nothing: keep them English; the GUI matches them with `tr_msg` |
| Android screens (Kotlin) | `t("...")`, `tf("... {} ...", value)` |
| Android core messages (Rust) | nothing: `jni_api.rs` matches them with `tr_msg` |

then add the msgid to `po/windusb.pot` and to every `.po` (translated, or with
an empty `msgstr ""`, which shows English), and run:

```bash
python3 tools/po_coverage.py     # lists what is missing or untranslated
cargo test                       # placeholder counts must match
```

Changing the English text of a helper/core message silently breaks its
translation (it no longer matches its msgid): update the msgid too.

## Icon

Source: `art/icon/make_svg.py` (a rainy window with a glowing USB symbol, drawn
as SVG). `art/icon/render.sh` renders all of it:

- Android adaptive icon foregrounds, `mipmap-*/ic_launcher_foreground.png`. The
  art fills 82/108 of the canvas so the frame fits the 72dp that launchers
  show. The fill colour `#111820` must equal `ic_launcher_background` in
  `res/values/colors.xml`.
- The Linux 256px PNG in its three places in `WindUSB.AppDir`.

Android's themed (monochrome) icon is the separate vector
`drawable/ic_launcher_monochrome.xml`. After changing the icon: run the
script, check `git diff --stat`, rebuild both apps.

## Releasing

1. Bump the version in `Cargo.toml`, `android/core/Cargo.toml` and
   `android/app/build.gradle.kts` (`versionName`, and `versionCode`,
   e.g. 1.1.4 -> 10104).
2. `cargo test`, `(cd android/core && cargo test)`, `python3 tools/po_coverage.py`.
3. Build the AppImage **on Ubuntu 24.04**: `tools/build-appimage-ubuntu.sh`
   runs `build.sh` (clean start) in a throwaway `ubuntu:24.04` Docker
   container on the committed code and copies back only
   `WindUSB-x86_64.AppImage` and its `.zsync` (10-20 minutes). Building on
   a newer distribution makes an AppImage that needs that distribution's
   glibc. Check the result:
   `./WindUSB-x86_64.AppImage --appimage-extract` and look for `7z` in
   `squashfs-root/bin-local`.
4. Build the APK: `cd android && ./gradlew assembleRelease`
   (`app/build/outputs/apk/release/app-release.apk`, a universal APK with
   all four ABIs; mind the signing key, see
   [step 6 of the APK build](#android-build-the-apk-step-by-step)).
   Rename it to `WindUSB-android.apk`: the README links to
   `releases/latest/download/WindUSB-android.apk`.
5. Run the end-to-end tests above with the AppImage and the APK.
6. Publish `WindUSB-x86_64.AppImage`, `WindUSB-x86_64.AppImage.zsync` and
   `WindUSB-android.apk` on the GitHub release. Keep these exact names: the
   README's download links use them, and the AppImage's update information
   points at `gh-releases-zsync|Broly1|WindUSB-GUI|latest|*.AppImage.zsync`.

## Pitfalls already met

- **7-Zip download URL.** 7-zip.org links its newest Linux build on GitHub
  (`github.com/ip7z/7zip/releases/...`), older ones under `7-zip.org/a/`.
  `build.sh` takes the link from the download page; building the URL by hand
  gave a 404 page and an AppImage without 7z.
- **"Faster than USB 2.0" writes.** Check `lsblk -d -o NAME,MODEL,TRAN` and
  `lsusb -t`: a different stick (a USB 3 one) may have been plugged in.
  `/sys/block/sdX/stat` shows whether the data really went out.
- **Medium errors.** `critical medium error, dev sdX` in the kernel log while
  reading a stick means the stick itself is failing (seen on an old Cruzer
  Glide): use another stick before suspecting the app.
- **Mounting to check a stick changes it** (see [Testing](#testing)): mount
  read-only, or eject the desktop's automount before comparing.
- **Gradle and Java 8.** A system default JDK 8 makes Gradle fail at
  configuration time: point `JAVA_HOME` at a JDK 17.
