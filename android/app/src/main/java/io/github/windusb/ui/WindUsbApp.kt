package io.github.windusb.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.filled.Bolt
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material.icons.outlined.Album
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Error
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Usb
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import io.github.windusb.FlashService
import io.github.windusb.FlashState
import io.github.windusb.FlashStatus
import io.github.windusb.core.t
import io.github.windusb.core.tf
import io.github.windusb.usb.formatSize

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun WindUsbApp(onExit: () -> Unit, vm: MainViewModel = viewModel()) {
    val state by vm.state.collectAsStateWithLifecycle()
    val flash by FlashState.status.collectAsStateWithLifecycle()
    var dialog by remember { mutableStateOf<String?>(null) }
    var menu by remember { mutableStateOf(false) }

    // A running (or just finished) flash always owns the screen.
    val page = if (flash != FlashStatus.Idle) Page.Progress else state.page

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        "WindUSB",
                        style = MaterialTheme.typography.headlineMedium,
                        fontWeight = androidx.compose.ui.text.font.FontWeight.Bold,
                    )
                },
                actions = {
                    Box {
                        IconButton(onClick = { menu = true }) {
                            Icon(Icons.Filled.MoreVert, contentDescription = t("Main Menu"))
                        }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(text = { Text(t("About WindUSB")) }, onClick = { menu = false; dialog = "about" })
                            DropdownMenuItem(text = { Text(t("License")) }, onClick = { menu = false; dialog = "license" })
                        }
                    }
                },
            )
        },
        bottomBar = { DonateFooter { dialog = "donate" } },
    ) { pad ->
        AnimatedContent(
            targetState = page,
            transitionSpec = {
                val dir = if (targetState.ordinal > initialState.ordinal) 1 else -1
                slideInHorizontally { it * dir } togetherWith slideOutHorizontally { -it * dir }
            },
            label = "page",
            modifier = Modifier.padding(pad).fillMaxSize(),
        ) { p ->
            // Centred vertically on the screen, but still scrollable when it doesn't fit
            // (small screens, landscape, large fonts).
            BoxWithConstraints(Modifier.fillMaxSize()) {
              Column(
                Modifier.fillMaxWidth().heightIn(min = maxHeight).verticalScroll(rememberScrollState())
                    .padding(horizontal = 24.dp, vertical = 16.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
              ) {
                when (p) {
                    Page.Drive -> DrivePage(state, vm)
                    Page.Iso -> IsoPage(state, vm)
                    Page.Progress -> ProgressPage(
                        flash,
                        onExit = { FlashState.reset(); onExit() },
                        onAnother = { FlashState.reset(); vm.startOver() },
                    )
                }
            }
            }
        }
    }

    when (dialog) {
        "about" -> AboutDialog(onDonate = { dialog = "donate" }) { dialog = null }
        "license" -> LicenseDialog { dialog = null }
        "donate" -> DonateDialog { dialog = null }
    }
}

@Composable
private fun androidx.compose.foundation.layout.ColumnScope.DrivePage(state: UiState, vm: MainViewModel) {
    PageHeader(Icons.Filled.Usb, t("Select USB Drive"), t("Everything on it will be erased")) {
        if (state.drives.isNotEmpty()) RefreshButton { vm.refresh() }
    }
    if (state.drives.isEmpty()) {
        EmptyDrives(Icons.Filled.Usb) { vm.refresh() }
    }
    state.drives.forEach { row ->
        val needsAccess = row.info == null && !row.probing && row.error == null
        SelectionCard(
            icon = Icons.Filled.Usb,
            title = row.info?.name?.takeIf { it.isNotBlank() } ?: row.drive.label,
            subtitle = when {
                row.probing -> t("Waiting...")
                row.error != null -> row.error
                needsAccess -> t("Tap to allow access")
                else -> row.drive.label
            },
            badge = row.info?.let { formatSize(it.sizeBytes) },
            selected = state.selected == row.drive.key && row.info != null,
            error = row.error != null,
            busy = row.probing,
            trailingIcon = if (needsAccess) Icons.Filled.Lock else null,
            onClick = { vm.select(row) },
        )
    }
    Spacer(Modifier.height(4.dp))
    Button(
        onClick = { vm.go(Page.Iso) },
        enabled = state.selectedRow?.info != null,
        contentPadding = ButtonDefaults.ButtonWithIconContentPadding,
        modifier = Modifier.align(Alignment.CenterHorizontally).height(56.dp).width(200.dp),
    ) {
        Text(t("Next"), style = MaterialTheme.typography.titleMedium)
        Spacer(Modifier.width(8.dp))
        Icon(Icons.AutoMirrored.Filled.ArrowForward, null, modifier = Modifier.size(20.dp))
    }
}

@Composable
private fun androidx.compose.foundation.layout.ColumnScope.IsoPage(state: UiState, vm: MainViewModel) {
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) vm.pickIso(uri)
    }
    var confirm by remember { mutableStateOf(false) }
    val row = state.selectedRow
    val driveName = row?.info?.let { "${it.name} (${formatSize(it.sizeBytes)})" } ?: row?.drive?.label ?: ""
    val browse = {
        picker.launch(arrayOf("application/x-iso9660-image", "application/x-cd-image", "application/octet-stream"))
    }

    PageHeader(Icons.Outlined.Album, t("Select ISO"), t("Windows, Linux or another bootable ISO"))

    // The drive chosen on the previous page, as a reminder of what will be erased.
    if (row?.info != null) {
        SelectionCard(
            icon = Icons.Filled.Usb, title = row.info.name, subtitle = t("Everything on it will be erased"),
            badge = formatSize(row.info.sizeBytes), selected = false, onClick = { vm.go(Page.Drive) },
        )
    }
    when (val iso = state.iso) {
        IsoState.None -> SelectionCard(
            icon = Icons.Outlined.FolderOpen, title = t("Select ISO File"), subtitle = t("Tap to browse"),
            selected = false, onClick = browse,
        )
        IsoState.Checking -> SelectionCard(
            icon = Icons.Outlined.FolderOpen, title = t("Select ISO File"), subtitle = t("Waiting..."),
            selected = false, busy = true, onClick = {},
        )
        is IsoState.Valid -> SelectionCard(
            icon = Icons.Outlined.Album, title = iso.name,
            subtitle = if (iso.dd) {
                tf("{} · DD mode: written as-is", iso.label.ifBlank { t("Bootable image") })
            } else {
                t("Windows installer")
            },
            badge = if (iso.dd) "DD" else "Windows",
            selected = true, onClick = browse,
        )
        is IsoState.Invalid -> SelectionCard(
            icon = Icons.Filled.Error, title = t("Invalid ISO"), subtitle = "${iso.name}\n${iso.reason}",
            selected = false, error = true, onClick = browse,
        )
    }
    if ((state.iso as? IsoState.Valid)?.windows11 == true) {
        BypassCard(
            checked = state.bypass,
            onCheckedChange = vm::setBypass,
            userName = state.userName,
            userNameError = state.userNameError,
            onUserNameChange = vm::setUserName,
        )
    }
    Spacer(Modifier.height(4.dp))
    Row(
        Modifier.align(Alignment.CenterHorizontally),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        OutlinedButton(onClick = { vm.go(Page.Drive) }, modifier = Modifier.height(56.dp)) {
            Icon(Icons.AutoMirrored.Filled.ArrowBack, null, modifier = Modifier.size(20.dp))
            Spacer(Modifier.width(8.dp))
            Text(t("Back"), style = MaterialTheme.typography.titleMedium)
        }
        Button(
            onClick = { confirm = true },
            enabled = state.iso is IsoState.Valid && row != null && !(state.bypassUser != null && state.userNameError != null),
            colors = ButtonDefaults.buttonColors(
                containerColor = MaterialTheme.colorScheme.error,
                contentColor = MaterialTheme.colorScheme.onError,
            ),
            modifier = Modifier.height(56.dp),
        ) {
            Icon(Icons.Filled.Bolt, null, modifier = Modifier.size(20.dp))
            Spacer(Modifier.width(8.dp))
            Text(t("Flash USB"), style = MaterialTheme.typography.titleMedium)
        }
    }

    if (confirm) {
        val ctx = LocalContext.current
        AlertDialog(
            onDismissRequest = { confirm = false },
            icon = { Icon(Icons.Filled.Warning, null, tint = MaterialTheme.colorScheme.error) },
            text = { Text(tf("WARNING: ALL DATA on {} will be DELETED. Proceed?", driveName)) },
            dismissButton = { TextButton(onClick = { confirm = false }) { Text(t("_No")) } },
            confirmButton = {
                TextButton(onClick = {
                    confirm = false
                    val iso = state.iso as? IsoState.Valid ?: return@TextButton
                    if (row != null) FlashService.start(ctx, row.drive.key, driveName, iso.uri, iso.name, state.bypassUser, iso.dd)
                }) { Text(t("_Yes"), color = MaterialTheme.colorScheme.error) }
            },
        )
    }
}

@Composable
private fun androidx.compose.foundation.layout.ColumnScope.ProgressPage(
    status: FlashStatus,
    onExit: () -> Unit,
    onAnother: () -> Unit,
) {
    // Keep the screen on while writing, like a desktop progress window.
    val view = LocalView.current
    LaunchedEffect(status is FlashStatus.Running) { view.keepScreenOn = status is FlashStatus.Running }

    Spacer(Modifier.height(8.dp))
    when (status) {
        is FlashStatus.Running -> {
            FlashProgressCard(status)
            StepIndicator(current = status.stage, dd = status.dd)
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.align(Alignment.CenterHorizontally),
            ) {
                Icon(Icons.Filled.Usb, null, tint = MaterialTheme.colorScheme.outline, modifier = Modifier.size(18.dp))
                Text(
                    t("Keep the drive connected until it finishes."),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.outline,
                )
            }
            OutlinedButton(
                onClick = { FlashService.cancel() },
                colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
                border = androidx.compose.foundation.BorderStroke(1.dp, MaterialTheme.colorScheme.error),
                modifier = Modifier.align(Alignment.CenterHorizontally).width(180.dp),
            ) { Text(t("Cancel")) }
        }
        is FlashStatus.Done -> FinishedPanel(status, onExit, onAnother)
        is FlashStatus.Failed -> {
            Spacer(Modifier.height(24.dp))
            Box(Modifier.align(Alignment.CenterHorizontally)) {
                ResultBadge(Icons.Filled.Error, MaterialTheme.colorScheme.errorContainer, MaterialTheme.colorScheme.onErrorContainer)
            }
            Card(
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer),
                shape = MaterialTheme.shapes.extraLarge,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    tf("Error: {}", status.message),
                    color = MaterialTheme.colorScheme.onErrorContainer,
                    style = MaterialTheme.typography.bodyLarge,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth().padding(20.dp),
                )
            }
            Row(Modifier.align(Alignment.CenterHorizontally), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedButton(onClick = onExit, modifier = Modifier.height(56.dp)) { Text(t("Close")) }
                Button(onClick = onAnother, modifier = Modifier.height(56.dp)) {
                    Icon(Icons.Filled.Refresh, null, modifier = Modifier.size(20.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(t("Try again"))
                }
            }
        }
        FlashStatus.Idle -> {}
    }
}
