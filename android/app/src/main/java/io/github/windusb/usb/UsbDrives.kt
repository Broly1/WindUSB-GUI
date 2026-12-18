package io.github.windusb.usb

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbEndpoint
import android.hardware.usb.UsbInterface
import android.hardware.usb.UsbManager
import io.github.windusb.core.Core
import java.io.IOException

const val ACTION_USB_PERMISSION = "io.github.windusb.USB_PERMISSION"

/** A USB mass storage (SCSI, bulk-only) interface we can drive from Rust. */
data class UsbDrive(
    val device: UsbDevice,
    val iface: UsbInterface,
    val epIn: UsbEndpoint,
    val epOut: UsbEndpoint,
) {
    val key: String get() = device.deviceName
    val label: String
        get() = listOfNotNull(device.manufacturerName, device.productName)
            .joinToString(" ").trim().ifEmpty { device.deviceName }
}

/** An open, claimed drive. Close it to release the interface. */
class OpenDrive(private val conn: UsbDeviceConnection, val drive: UsbDrive) : AutoCloseable {
    val fd: Int get() = conn.fileDescriptor
    override fun close() {
        conn.releaseInterface(drive.iface)
        conn.close()
    }
}

fun UsbManager.findDrives(): List<UsbDrive> = deviceList.values.mapNotNull { dev ->
    (0 until dev.interfaceCount).asSequence().map { dev.getInterface(it) }.firstNotNullOfOrNull { i ->
        if (i.interfaceClass != UsbConstants.USB_CLASS_MASS_STORAGE ||
            i.interfaceSubclass != 6 || i.interfaceProtocol != 0x50
        ) return@firstNotNullOfOrNull null
        val eps = (0 until i.endpointCount).map { i.getEndpoint(it) }
            .filter { it.type == UsbConstants.USB_ENDPOINT_XFER_BULK }
        val inEp = eps.firstOrNull { it.direction == UsbConstants.USB_DIR_IN }
        val outEp = eps.firstOrNull { it.direction == UsbConstants.USB_DIR_OUT }
        if (inEp != null && outEp != null) UsbDrive(dev, i, inEp, outEp) else null
    }
}

fun UsbManager.requestDrivePermission(context: Context, drive: UsbDrive) {
    val intent = Intent(ACTION_USB_PERMISSION).setPackage(context.packageName)
    val pi = PendingIntent.getBroadcast(
        context, 0, intent, PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
    requestPermission(drive.device, pi)
}

/**
 * Opens the device and claims its interface. `force = true` detaches the
 * kernel's own usb-storage driver if it had the stick (Android may have mounted it).
 */
fun UsbManager.openDrive(drive: UsbDrive): OpenDrive {
    val conn = openDevice(drive.device) ?: throw IOException("Cannot open USB device")
    if (!conn.claimInterface(drive.iface, true)) {
        conn.close()
        throw IOException("Cannot claim USB interface")
    }
    return OpenDrive(conn, drive)
}

data class DriveInfo(val name: String, val sizeBytes: Long)

/** Asks the drive itself (SCSI INQUIRY + READ CAPACITY, in Rust) what it is. */
fun UsbManager.probe(drive: UsbDrive): DriveInfo = openDrive(drive).use { d ->
    // (A drive still held after a flash is released first by MainViewModel.startOver.)
    val r = Core.probeDrive(d.fd, drive.iface.id, drive.epIn.address, drive.epOut.address)
    val (name, size) = r.split('|', limit = 2)
    DriveInfo(name.ifBlank { drive.label }, size.toLong())
}

fun formatSize(bytes: Long): String {
    val gb = bytes / 1e9
    return if (gb >= 1) "%.1f GB".format(gb) else "%.0f MB".format(bytes / 1e6)
}
