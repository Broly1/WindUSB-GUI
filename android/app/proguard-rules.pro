# JNI: Rust looks these up by name.
-keep class io.github.windusb.core.Core { *; }
-keep interface io.github.windusb.core.FlashListener { *; }
-keep class * implements io.github.windusb.core.FlashListener { *; }
