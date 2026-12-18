package io.github.windusb

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.ServiceInfo
import android.hardware.usb.UsbManager
import android.net.Uri
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import io.github.windusb.core.Core
import io.github.windusb.core.t
import io.github.windusb.usb.DriveHold
import io.github.windusb.usb.findDrives
import io.github.windusb.usb.openDrive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlin.concurrent.thread

sealed interface FlashStatus {
    data object Idle : FlashStatus
    /** [fraction] < 0: busy without a percentage. [stage]: see FlashListener. */
    data class Running(
        val text: String,
        val fraction: Float,
        val stage: Int = 0,
        val startedAt: Long = System.currentTimeMillis(),
        /** DD mode (hybrid ISO written as-is) instead of a Windows install. */
        val dd: Boolean = false,
    ) : FlashStatus
    data class Done(
        val drive: String,
        val iso: String,
        val elapsedMs: Long,
        /** Local account created by the Windows 11 bypass, if it was on. */
        val bypassUser: String? = null,
        val dd: Boolean = false,
    ) : FlashStatus
    data class Failed(val message: String) : FlashStatus
}

/**
 * The flash state shown by the UI. Finished results are saved, so they are still
 * shown if the app was killed (update, low memory, swiped away) before the user
 * saw them; a run that was killed midway comes back as an "interrupted" error.
 */
object FlashState {
    private val _status = MutableStateFlow<FlashStatus>(FlashStatus.Idle)
    val status: StateFlow<FlashStatus> = _status
    private var prefs: SharedPreferences? = null

    fun init(context: Context) {
        if (prefs != null) return
        val p = context.applicationContext.getSharedPreferences("flash_result", Context.MODE_PRIVATE)
        prefs = p
        if (_status.value != FlashStatus.Idle) return
        _status.value = when (p.getString("result", null)) {
            "done" -> FlashStatus.Done(
                p.getString("drive", "")!!, p.getString("iso", "")!!, p.getLong("ms", 0), p.getString("bypass", null),
                p.getBoolean("dd", false),
            )
            "failed" -> FlashStatus.Failed(p.getString("message", "")!!)
            "running" -> FlashStatus.Failed(t("The app was closed while writing. Please flash the drive again."))
            else -> FlashStatus.Idle
        }
    }

    internal fun set(s: FlashStatus) {
        val wasRunning = _status.value is FlashStatus.Running
        _status.value = s
        val p = prefs ?: return
        when (s) {
            is FlashStatus.Running -> if (!wasRunning) p.edit().clear().putString("result", "running").apply()
            is FlashStatus.Done -> p.edit().clear().putString("result", "done").putString("drive", s.drive)
                .putString("iso", s.iso).putLong("ms", s.elapsedMs).putString("bypass", s.bypassUser).putBoolean("dd", s.dd).apply()
            is FlashStatus.Failed -> p.edit().clear().putString("result", "failed").putString("message", s.message).apply()
            FlashStatus.Idle -> p.edit().clear().apply()
        }
    }

    /** The user has seen the result: back to idle. */
    fun reset() { if (_status.value !is FlashStatus.Running) set(FlashStatus.Idle) }
}

/**
 * Runs Core.flash() in the foreground (a Windows install takes many minutes
 * over USB), holding a wake lock and showing progress in a notification.
 */
class FlashService : Service() {
    private var worker: Thread? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_CANCEL) {
            Core.cancel()
            return START_NOT_STICKY
        }
        if (worker != null || intent == null) return START_NOT_STICKY
        val driveKey = intent.getStringExtra(EXTRA_DRIVE) ?: return START_NOT_STICKY
        val driveName = intent.getStringExtra(EXTRA_DRIVE_NAME) ?: driveKey
        val iso = intent.data ?: return START_NOT_STICKY
        val isoName = intent.getStringExtra(EXTRA_ISO_NAME) ?: ""
        val bypassUser = intent.getStringExtra(EXTRA_BYPASS_USER)
        val dd = intent.getBooleanExtra(EXTRA_DD, false)
        FlashState.init(this)

        createChannel()
        ServiceCompat.startForeground(
            this, NOTIFICATION_ID, notification(t("Waiting..."), -1f),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE,
        )
        val startedAt = System.currentTimeMillis()
        FlashState.set(FlashStatus.Running(t("Waiting..."), -1f, 0, startedAt, dd))
        worker = thread(name = "windusb-flash") { run(driveKey, driveName, iso, isoName, bypassUser, dd, startedAt) }
        return START_NOT_STICKY
    }

    private fun run(driveKey: String, driveName: String, iso: Uri, isoName: String, bypassUser: String?, dd: Boolean, startedAt: Long) {
        val wake = (getSystemService(Context.POWER_SERVICE) as PowerManager)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "windusb:flash")
        wake.acquire(4 * 60 * 60 * 1000L)
        val nm = getSystemService(NotificationManager::class.java)
        var lastNotify = 0L
        val error: String? = try {
            // Temp folders left by older versions (they extracted install.wim here).
            noBackupFilesDir.listFiles()?.filter { it.name.startsWith("windusb_") }?.forEach { it.deleteRecursively() }

            DriveHold.release(this)
            val um = getSystemService(Context.USB_SERVICE) as UsbManager
            val drive = um.findDrives().firstOrNull { it.key == driveKey }
                ?: throw IllegalStateException("Drive disconnected before formatting")
            val isoFd = contentResolver.openFileDescriptor(iso, "r")?.detachFd()
                ?: throw IllegalStateException("ISO not found: $iso")
            val d = um.openDrive(drive)
            var result: String? = "Internal error"
            try {
                result = Core.flash(
                    d.fd, drive.iface.id, drive.epIn.address, drive.epOut.address,
                    driveName, isoFd, bypassUser,
                ) { text, fraction, stage ->
                    val prev = (FlashState.status.value as? FlashStatus.Running)?.stage ?: 0
                    // Core's stage codes -> index in the UI's step list (Windows: as is; DD: write, finish).
                    val index = if (dd) when (stage) { 4 -> 0; 3 -> 1; else -> -1 } else stage
                    FlashState.set(FlashStatus.Running(text, fraction.toFloat(), if (index < 0) prev else index, startedAt, dd))
                    val now = System.currentTimeMillis()
                    if (now - lastNotify > 1000) {
                        lastNotify = now
                        nm.notify(NOTIFICATION_ID, notification(text, fraction.toFloat()))
                    }
                }
            } finally {
                // On success keep the drive claimed until it is unplugged, so Android
                // doesn't mount it (that sets the FAT dirty flag and adds LOST.DIR).
                if (result == null) DriveHold.keep(applicationContext, d) else d.close()
            }
            result
        } catch (e: Exception) {
            Core.trMsg(e.message ?: e.toString())
        } finally {
            if (wake.isHeld) wake.release()
        }

        FlashState.set(
            if (error == null) FlashStatus.Done(driveName, isoName, System.currentTimeMillis() - startedAt, bypassUser, dd)
            else FlashStatus.Failed(error),
        )
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        nm.notify(
            DONE_NOTIFICATION_ID,
            baseNotification()
                .setContentTitle(
                    when {
                        error != null -> "WindUSB"
                        dd -> t("Your bootable drive is ready")
                        else -> t("Your Windows installer is ready")
                    },
                )
                .setContentText(error ?: t("Installation Finished! You can now safely unplug the drive."))
                .setAutoCancel(true)
                .build(),
        )
        worker = null
        stopSelf()
    }


    private fun createChannel() {
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL, "WindUSB", NotificationManager.IMPORTANCE_LOW),
        )
    }

    private fun baseNotification(): NotificationCompat.Builder {
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_usb)
            .setContentTitle("WindUSB")
            .setContentIntent(open)
    }

    private fun notification(text: String, fraction: Float): Notification {
        val cancel = PendingIntent.getService(
            this, 1, Intent(this, FlashService::class.java).setAction(ACTION_CANCEL),
            PendingIntent.FLAG_IMMUTABLE,
        )
        return baseNotification()
            .setContentText(text)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setProgress(1000, (fraction.coerceAtLeast(0f) * 1000).toInt(), fraction < 0)
            .addAction(0, t("Cancel"), cancel)
            .build()
    }

    companion object {
        private const val CHANNEL = "flash"
        private const val NOTIFICATION_ID = 1
        private const val DONE_NOTIFICATION_ID = 2
        private const val ACTION_CANCEL = "io.github.windusb.CANCEL"
        private const val EXTRA_DRIVE = "drive"
        private const val EXTRA_DRIVE_NAME = "drive_name"
        private const val EXTRA_ISO_NAME = "iso_name"
        private const val EXTRA_BYPASS_USER = "bypass_user"
        private const val EXTRA_DD = "dd"

        /** [bypassUser]: local account name for the Windows 11 bypass, or null. */
        fun start(context: Context, driveKey: String, driveName: String, iso: Uri, isoName: String, bypassUser: String?, dd: Boolean) {
            val i = Intent(context, FlashService::class.java)
                .setData(iso)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                .putExtra(EXTRA_DRIVE, driveKey)
                .putExtra(EXTRA_DRIVE_NAME, driveName)
                .putExtra(EXTRA_ISO_NAME, isoName)
                .putExtra(EXTRA_BYPASS_USER, bypassUser)
                .putExtra(EXTRA_DD, dd)
            context.startForegroundService(i)
        }

        fun cancel() = Core.cancel()
    }
}
