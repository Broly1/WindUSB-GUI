package io.github.windusb.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import io.github.windusb.core.t

/**
 * "Bypass Windows 11 requirements", like Rufus: skip the TPM 2.0, Secure Boot
 * and RAM checks and drop the Microsoft account requirement (the user creates
 * a local account in Windows setup), through autounattend.xml.
 * Off by default; only shown for Windows 11 ISOs.
 */
@Composable
fun BypassCard(checked: Boolean, onCheckedChange: (Boolean) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    // Same colours as a selected SelectionCard, and everything inside takes its
    // text colour from the card, so it reads in light and dark themes alike.
    val container by animateColorAsState(
        if (checked) scheme.secondaryContainer else scheme.surfaceContainerLow, label = "bypassContainer",
    )
    val onContainer = if (checked) scheme.onSecondaryContainer else scheme.onSurface
    val muted = if (checked) scheme.onSecondaryContainer.copy(alpha = 0.8f) else scheme.onSurfaceVariant
    val border by animateColorAsState(if (checked) scheme.primary else scheme.outlineVariant, label = "bypassBorder")
    Card(
        onClick = { onCheckedChange(!checked) },
        shape = MaterialTheme.shapes.extraLarge,
        colors = CardDefaults.cardColors(containerColor = container, contentColor = onContainer),
        border = BorderStroke(if (checked) 2.dp else 1.dp, border),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier.size(48.dp).background(
                        if (checked) scheme.primary else scheme.secondaryContainer, RoundedCornerShape(14.dp),
                    ),
                ) {
                    Icon(
                        Icons.Outlined.Shield, null,
                        tint = if (checked) scheme.onPrimary else scheme.onSecondaryContainer,
                        modifier = Modifier.size(26.dp),
                    )
                }
                Column(Modifier.weight(1f)) {
                    Text(t("Bypass Windows 11 requirements"), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(
                        t("No TPM 2.0, Secure Boot or 4 GB RAM checks, and no Microsoft account required."),
                        style = MaterialTheme.typography.bodySmall,
                        color = muted,
                    )
                }
                Switch(checked = checked, onCheckedChange = onCheckedChange)
            }
            AnimatedVisibility(
                visible = checked,
                enter = expandVertically() + fadeIn(),
                exit = shrinkVertically() + fadeOut(),
            ) {
                Column {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Icon(Icons.Outlined.Info, null, tint = muted, modifier = Modifier.size(18.dp))
                        Text(
                            t("Windows setup will let you create a local account instead of signing in with a Microsoft account."),
                            style = MaterialTheme.typography.bodySmall,
                            color = muted,
                        )
                    }
                }
            }
        }
    }
}
