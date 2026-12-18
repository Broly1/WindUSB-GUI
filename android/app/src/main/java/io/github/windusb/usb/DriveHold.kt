package io.github.windusb.usb

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbManager
import androidx.core.content.ContextCompat

/**
 * Keeps a freshly written drive claimed until it is unplugged.
 *
 * When an app releases a USB stick, Android's storage service mounts it. If the
 * user then pulls it out (as "safely unplug" invites them to), the FAT32 volume
 * is left with its dirty flag set and a LOST.DIR folder. Holding the interface
 * keeps Android's hands off the drive we just finished.
 */
object DriveHold {
    private var held: OpenDrive? = null
    private var receiver: BroadcastReceiver? = null

    @Synchronized
    fun keep(context: Context, drive: OpenDrive) {
        release(context)
        held = drive
        val r = object : BroadcastReceiver() {
            override fun onReceive(c: Context, intent: Intent) {
                @Suppress("DEPRECATION")
                val dev = intent.getParcelableExtra<android.hardware.usb.UsbDevice>(UsbManager.EXTRA_DEVICE)
                if (dev == null || dev.deviceName == drive.drive.device.deviceName) release(c)
            }
        }
        receiver = r
        ContextCompat.registerReceiver(
            context.applicationContext, r, IntentFilter(UsbManager.ACTION_USB_DEVICE_DETACHED),
            ContextCompat.RECEIVER_EXPORTED,
        )
    }

    /** Let go of the held drive, e.g. before flashing it again. */
    @Synchronized
    fun release(context: Context) {
        receiver?.let { runCatching { context.applicationContext.unregisterReceiver(it) } }
        receiver = null
        held?.let { runCatching { it.close() } }
        held = null
    }
}
