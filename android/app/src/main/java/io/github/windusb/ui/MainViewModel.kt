package io.github.windusb.ui

import android.app.Application
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbManager
import android.net.Uri
import android.provider.OpenableColumns
import androidx.core.content.ContextCompat
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import io.github.windusb.core.Core
import io.github.windusb.usb.ACTION_USB_PERMISSION
import io.github.windusb.usb.DriveInfo
import io.github.windusb.usb.UsbDrive
import io.github.windusb.usb.findDrives
import io.github.windusb.usb.probe
import io.github.windusb.usb.requestDrivePermission
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** One row of the drive list. */
data class DriveRow(
    val drive: UsbDrive,
    /** null until we have USB permission and the drive answered. */
    val info: DriveInfo? = null,
    val error: String? = null,
    val probing: Boolean = false,
)

sealed interface IsoState {
    data object None : IsoState
    data object Checking : IsoState
    data class Valid(val uri: Uri, val name: String) : IsoState
    data class Invalid(val name: String, val reason: String) : IsoState
}

enum class Page { Drive, Iso, Progress }

data class UiState(
    val page: Page = Page.Drive,
    val drives: List<DriveRow> = emptyList(),
    val selected: String? = null,
    val iso: IsoState = IsoState.None,
) {
    val selectedRow: DriveRow? get() = drives.firstOrNull { it.drive.key == selected }
}

class MainViewModel(app: Application) : AndroidViewModel(app) {
    private val usb = app.getSystemService(Context.USB_SERVICE) as UsbManager
    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            when (intent.action) {
                UsbManager.ACTION_USB_DEVICE_ATTACHED, UsbManager.ACTION_USB_DEVICE_DETACHED -> refresh()
                ACTION_USB_PERMISSION -> refresh()
            }
        }
    }

    init {
        val filter = IntentFilter().apply {
            addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
            addAction(ACTION_USB_PERMISSION)
        }
        ContextCompat.registerReceiver(app, receiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        refresh()
    }

    override fun onCleared() {
        getApplication<Application>().unregisterReceiver(receiver)
    }

    fun refresh() {
        val found = usb.findDrives()
        _state.update { s ->
            val rows = found.map { d -> s.drives.firstOrNull { it.drive.key == d.key && it.info != null } ?: DriveRow(d) }
            s.copy(drives = rows, selected = s.selected?.takeIf { k -> rows.any { it.drive.key == k } })
        }
        // Probe drives we may talk to and haven't identified yet.
        _state.value.drives.filter { it.info == null && !it.probing && usb.hasPermission(it.drive.device) }
            .forEach { probe(it.drive) }
    }

    private fun probe(drive: UsbDrive) {
        setRow(drive.key) { it.copy(probing = true, error = null) }
        viewModelScope.launch {
            val r = withContext(Dispatchers.IO) { runCatching { usb.probe(drive) } }
            setRow(drive.key) {
                it.copy(probing = false, info = r.getOrNull(), error = r.exceptionOrNull()?.message)
            }
        }
    }

    private fun setRow(key: String, f: (DriveRow) -> DriveRow) = _state.update { s ->
        s.copy(drives = s.drives.map { if (it.drive.key == key) f(it) else it })
    }

    fun select(row: DriveRow) {
        _state.update { it.copy(selected = row.drive.key) }
        if (!usb.hasPermission(row.drive.device)) {
            usb.requestDrivePermission(getApplication(), row.drive)
        } else if (row.info == null && !row.probing) {
            probe(row.drive)
        }
    }

    fun go(page: Page) = _state.update { it.copy(page = page) }

    /** After a flash: back to the drive list (the ISO stays chosen for the next drive). */
    fun startOver() {
        io.github.windusb.usb.DriveHold.release(getApplication())
        _state.update { it.copy(page = Page.Drive, selected = null) }
        refresh()
    }

    fun pickIso(uri: Uri) {
        val app = getApplication<Application>()
        runCatching {
            app.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        val name = app.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
            ?.use { c -> if (c.moveToFirst()) c.getString(0) else null } ?: uri.lastPathSegment ?: "ISO"
        _state.update { it.copy(iso = IsoState.Checking) }
        viewModelScope.launch {
            val reason = withContext(Dispatchers.IO) {
                try {
                    val fd = app.contentResolver.openFileDescriptor(uri, "r")?.detachFd()
                        ?: return@withContext "ISO not found: $name"
                    Core.checkIso(fd)
                } catch (e: Exception) {
                    e.message ?: e.toString()
                }
            }
            _state.update {
                it.copy(iso = if (reason == null) IsoState.Valid(uri, name) else IsoState.Invalid(name, reason))
            }
        }
    }
}
