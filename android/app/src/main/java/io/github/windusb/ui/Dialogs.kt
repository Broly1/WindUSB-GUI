package io.github.windusb.ui

import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Usb
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import io.github.windusb.core.Core
import io.github.windusb.core.t
import kotlinx.coroutines.delay

private const val WEBSITE = "https://github.com/Broly1/WindUSB-GUI"

fun openUrl(ctx: Context, url: String) {
    try {
        ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    } catch (_: ActivityNotFoundException) {
        copy(ctx, url)
        Toast.makeText(ctx, t("Could not open your web browser. You can copy the link below:") + "\n" + url, Toast.LENGTH_LONG).show()
    }
}

private fun copy(ctx: Context, text: String) {
    ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("WindUSB", text))
}

@Composable
fun DonateFooter(onClick: () -> Unit) {
    TextButton(onClick = onClick, modifier = Modifier.padding(start = 8.dp, bottom = 8.dp)) {
        Text("♥ ", color = Color(0xFFE01B24))
        Text(t("Donate"), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
fun AboutDialog(onDonate: () -> Unit, onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Filled.Usb, null, modifier = Modifier.size(48.dp)) },
        title = { Text("WindUSB ${Core.version()}") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(t("Create bootable Windows USB drives on Android"), textAlign = TextAlign.Center)
                Text("© 2026 Broly · GPL-3.0-or-later", style = MaterialTheme.typography.bodySmall)
                HorizontalDivider()
                Text(
                    t("USB access, partitioning, FAT32, ISO reading and WIM splitting are built into WindUSB (Rust)."),
                    style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center,
                )
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    TextButton(onClick = { openUrl(ctx, WEBSITE) }) { Text("GitHub") }
                    TextButton(onClick = { openUrl(ctx, "$WEBSITE/issues") }) { Text(t("Report an issue")) }
                    TextButton(onClick = onDonate) { Text(t("Donate")) }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(t("Close")) } },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LicenseDialog(onDismiss: () -> Unit) {
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(t("License")) },
                    navigationIcon = { IconButton(onClick = onDismiss) { Icon(Icons.Filled.Close, t("Close")) } },
                )
            },
        ) { pad ->
            Text(
                Core.licenseText(),
                fontFamily = FontFamily.Monospace, fontSize = 11.sp,
                modifier = Modifier.padding(pad).fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
            )
        }
    }
}

@Composable
fun DonateDialog(onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    val pix = remember { Core.pixCode() }
    val modules = remember { Core.qrModules(pix) }
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) { if (copied) { delay(2000); copied = false } }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(t("Support WindUSB")) },
        text = {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(t("WindUSB is free and open source. If it helped you, consider supporting its development:"), textAlign = TextAlign.Center)
                Button(onClick = { openUrl(ctx, Core.paypalUrl()) }) { Text(t("Donate with PayPal")) }
                HorizontalDivider()
                Text(t("Pix (Brazil)"), style = MaterialTheme.typography.titleSmall)
                Text(t("Scan with your bank app, or copy the Pix code:"), textAlign = TextAlign.Center,
                    style = MaterialTheme.typography.bodySmall)
                QrCode(modules)
                OutlinedButton(onClick = { copy(ctx, pix); copied = true }) {
                    Text(if (copied) t("Copied!") else t("Copy Pix Code"))
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(t("Close")) } },
    )
}

/** Dark modules on white with a quiet zone, whatever the theme: bank apps need the contrast. */
@Composable
private fun QrCode(modules: ByteArray) {
    val n = kotlin.math.sqrt(modules.size.toDouble()).toInt()
    if (n == 0) return
    Canvas(Modifier.size(200.dp).background(Color.White)) {
        val quiet = 3
        val cell = size.minDimension / (n + 2 * quiet)
        for (i in modules.indices) {
            if (modules[i].toInt() == 1) {
                val x = (i % n + quiet) * cell
                val y = (i / n + quiet) * cell
                drawRect(Color.Black, Offset(x, y), Size(cell + 0.5f, cell + 0.5f))
            }
        }
    }
}
