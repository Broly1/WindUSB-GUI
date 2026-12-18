package io.github.windusb.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.filled.Usb
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material.icons.outlined.Timer
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedButton
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.outlined.Album
import androidx.compose.material.icons.outlined.CleaningServices
import androidx.compose.material.icons.outlined.Flag
import androidx.compose.material.icons.outlined.FolderCopy
import androidx.compose.material.icons.outlined.Inventory2
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.scale
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import io.github.windusb.FlashStatus
import io.github.windusb.core.t
import io.github.windusb.core.tf
import kotlinx.coroutines.delay

private data class Step(val label: String, val icon: ImageVector)

/** The steps of a Windows install, or of a DD-mode image (see FlashService for the indexes). */
@Composable
private fun steps(dd: Boolean) = if (dd) {
    listOf(
        Step(t("Write image"), Icons.Outlined.Inventory2),
        Step(t("Finish"), Icons.Outlined.Flag),
    )
} else {
    listOf(
        Step(t("Format"), Icons.Outlined.CleaningServices),
        Step(t("Boot files"), Icons.Outlined.FolderCopy),
        Step(t("Windows image"), Icons.Outlined.Inventory2),
        Step(t("Finish"), Icons.Outlined.Flag),
    )
}

/** The progress card: stage, big percentage, the bar, status line and elapsed time. */
@Composable
fun FlashProgressCard(status: FlashStatus.Running) {
    val determinate = status.fraction >= 0
    val shown by animateFloatAsState(
        targetValue = status.fraction.coerceIn(0f, 1f),
        animationSpec = spring(stiffness = 50f),
        label = "progress",
    )
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) { while (true) { now = System.currentTimeMillis(); delay(1000) } }

    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh),
        shape = MaterialTheme.shapes.extraLarge,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            Modifier.padding(horizontal = 24.dp, vertical = 28.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                steps(status.dd).getOrNull(status.stage)?.label ?: "",
                style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.primary,
            )
            Text(
                if (determinate) "${(shown * 100).toInt()}%" else "…",
                style = MaterialTheme.typography.displayLarge,
                fontWeight = FontWeight.Bold,
            )
            GradientProgressBar(if (determinate) shown else -1f)
            Text(
                status.text,
                style = MaterialTheme.typography.bodyLarge,
                textAlign = TextAlign.Center,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Text(
                tf("Elapsed: {}", formatElapsed(now - status.startedAt)),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.outline,
            )
        }
    }
}

private fun formatElapsed(ms: Long): String {
    val s = (ms / 1000).coerceAtLeast(0)
    return if (s >= 3600) "%d:%02d:%02d".format(s / 3600, s / 60 % 60, s % 60)
    else "%02d:%02d".format(s / 60, s % 60)
}

/**
 * Thick pill-shaped bar: primary-to-tertiary gradient fill with a light sweep
 * running across it. [fraction] < 0 draws a sliding segment (busy, no percentage).
 */
@Composable
fun GradientProgressBar(fraction: Float, modifier: Modifier = Modifier) {
    val start = MaterialTheme.colorScheme.primary
    val end = MaterialTheme.colorScheme.tertiary
    val track = MaterialTheme.colorScheme.surfaceContainerHighest
    val inf = rememberInfiniteTransition(label = "bar")
    val sweep by inf.animateFloat(
        0f, 1f, infiniteRepeatable(tween(1800, easing = LinearEasing)), label = "sweep",
    )

    Canvas(modifier.fillMaxWidth().height(18.dp)) {
        val h = size.height
        val radius = CornerRadius(h / 2, h / 2)
        drawRoundRect(track, cornerRadius = radius)

        val (left, right) = if (fraction < 0) {
            val seg = size.width * 0.35f
            val x = -seg + (size.width + seg) * sweep
            x.coerceAtLeast(0f) to (x + seg).coerceAtMost(size.width)
        } else {
            0f to (size.width * fraction).coerceAtLeast(if (fraction > 0) h else 0f)
        }
        if (right - left <= 0f) return@Canvas

        val fill = Path().apply {
            addRoundRect(RoundRect(left, 0f, right, h, radius))
        }
        clipPath(fill) {
            drawRect(Brush.horizontalGradient(listOf(start, end), startX = 0f, endX = size.width))
            if (fraction >= 0) {
                val band = h * 5
                val x = left - band + (right - left + band) * sweep
                drawRect(
                    Brush.horizontalGradient(
                        listOf(Color.Transparent, Color.White.copy(alpha = 0.35f), Color.Transparent),
                        startX = x, endX = x + band,
                    ),
                    topLeft = Offset(x, 0f), size = Size(band, h),
                )
            }
        }
    }
}

/** The steps joined by a line: done ones filled with a check, the current one pulsing. */
@Composable
fun StepIndicator(current: Int, finished: Boolean = false, dd: Boolean = false) {
    val primary = MaterialTheme.colorScheme.primary
    val outline = MaterialTheme.colorScheme.outlineVariant
    val pulse by rememberInfiniteTransition(label = "pulse").animateFloat(
        0.9f, 1.1f, infiniteRepeatable(tween(700), RepeatMode.Reverse), label = "pulse",
    )
    val list = steps(dd)

    Box(Modifier.fillMaxWidth()) {
        // The connecting line, behind the circles (centred on them).
        Canvas(Modifier.fillMaxWidth().height(40.dp)) {
            val cell = size.width / list.size
            val y = size.height / 2
            for (i in 0 until list.size - 1) {
                val done = finished || i < current
                drawLine(
                    if (done) primary else outline,
                    Offset(cell * i + cell / 2 + 22.dp.toPx(), y),
                    Offset(cell * (i + 1) + cell / 2 - 22.dp.toPx(), y),
                    strokeWidth = 3.dp.toPx(),
                )
            }
        }
        Row(Modifier.fillMaxWidth()) {
            list.forEachIndexed { i, step ->
                val done = finished || i < current
                val active = !finished && i == current
                Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
                    Box(
                        contentAlignment = Alignment.Center,
                        modifier = Modifier
                            .size(40.dp)
                            .scale(if (active) pulse else 1f)
                            .background(
                                when {
                                    done -> primary
                                    active -> MaterialTheme.colorScheme.primaryContainer
                                    else -> MaterialTheme.colorScheme.surface
                                },
                                CircleShape,
                            )
                            .border(2.dp, if (done || active) primary else outline, CircleShape),
                    ) {
                        Icon(
                            if (done) Icons.Filled.Check else step.icon, null,
                            tint = when {
                                done -> MaterialTheme.colorScheme.onPrimary
                                active -> MaterialTheme.colorScheme.onPrimaryContainer
                                else -> MaterialTheme.colorScheme.outline
                            },
                            modifier = Modifier.size(20.dp),
                        )
                    }
                    Text(
                        step.label,
                        style = MaterialTheme.typography.labelSmall,
                        textAlign = TextAlign.Center,
                        color = if (done || active) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.outline,
                        maxLines = 2,
                        modifier = Modifier.padding(top = 6.dp, start = 2.dp, end = 2.dp),
                    )
                }
            }
        }
    }
}

/** Big round badge for the finished / failed screens. */
@Composable
fun ResultBadge(icon: ImageVector, container: Color, content: Color) {
    val grow = remember { Animatable(0.4f) }
    LaunchedEffect(Unit) { grow.animateTo(1f, spring(dampingRatio = 0.45f, stiffness = 300f)) }
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier.size(112.dp).scale(grow.value).background(container, CircleShape),
    ) {
        Icon(icon, null, tint = content, modifier = Modifier.size(56.dp))
    }
}

/** The end of a successful flash: what was made, and what to do next. */
@Composable
fun FinishedPanel(status: FlashStatus.Done, onClose: () -> Unit, onAnother: () -> Unit) {
    Column(
        Modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        ResultBadge(Icons.Filled.Check, MaterialTheme.colorScheme.primary, MaterialTheme.colorScheme.onPrimary)
        Text(
            if (status.dd) t("Your bootable drive is ready") else t("Your Windows installer is ready"),
            style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold,
            textAlign = TextAlign.Center,
        )
        Text(
            t("Installation Finished! You can now safely unplug the drive."),
            style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Center,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Card(
            shape = MaterialTheme.shapes.extraLarge,
            colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                SummaryRow(Icons.Filled.Usb, t("Drive"), status.drive)
                if (status.iso.isNotEmpty()) SummaryRow(Icons.Outlined.Album, t("Image"), status.iso)
                SummaryRow(Icons.Outlined.Timer, t("Time"), formatElapsed(status.elapsedMs))
                status.bypassUser?.let {
                    SummaryRow(
                        Icons.Outlined.Shield, t("Windows 11 requirements"),
                        tf("Bypassed · local account {}", it),
                    )
                }
            }
        }
        Text(
            if (status.dd) t("Boot the PC from this drive to start the system.") else t("Boot the PC from this drive to install Windows."),
            style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center,
            color = MaterialTheme.colorScheme.outline,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            OutlinedButton(onClick = onClose, modifier = Modifier.height(56.dp)) {
                Text(t("Close"), style = MaterialTheme.typography.titleMedium)
            }
            Button(onClick = onAnother, modifier = Modifier.height(56.dp)) {
                Icon(Icons.Filled.Usb, null, modifier = Modifier.size(20.dp))
                Spacer(Modifier.width(8.dp))
                Text(t("Flash another drive"), style = MaterialTheme.typography.titleMedium)
            }
        }
    }
}

@Composable
private fun SummaryRow(icon: ImageVector, label: String, value: String) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier.size(40.dp).background(MaterialTheme.colorScheme.secondaryContainer, RoundedCornerShape(12.dp)),
        ) {
            Icon(icon, null, tint = MaterialTheme.colorScheme.onSecondaryContainer, modifier = Modifier.size(22.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(value, style = MaterialTheme.typography.bodyLarge, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
    }
}
