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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import io.github.windusb.core.t

/**
 * "Bypass Windows 11 requirements", like Rufus: skip the TPM 2.0, Secure Boot
 * and RAM checks and create a local account, through autounattend.xml.
 * Off by default; only shown for Windows 11 ISOs.
 */
@Composable
fun BypassCard(
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    userName: String,
    userNameError: String?,
    onUserNameChange: (String) -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val container by animateColorAsState(
        if (checked) scheme.tertiaryContainer else scheme.surfaceContainerLow, label = "bypassContainer",
    )
    val border by animateColorAsState(if (checked) scheme.tertiary else scheme.outlineVariant, label = "bypassBorder")
    Card(
        onClick = { onCheckedChange(!checked) },
        shape = MaterialTheme.shapes.extraLarge,
        colors = CardDefaults.cardColors(containerColor = container),
        border = BorderStroke(if (checked) 2.dp else 1.dp, border),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier.size(48.dp).background(
                        if (checked) scheme.tertiary else scheme.secondaryContainer, RoundedCornerShape(14.dp),
                    ),
                ) {
                    Icon(
                        Icons.Outlined.Shield, null,
                        tint = if (checked) scheme.onTertiary else scheme.onSecondaryContainer,
                        modifier = Modifier.size(26.dp),
                    )
                }
                Column(Modifier.weight(1f)) {
                    Text(t("Bypass Windows 11 requirements"), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(
                        t("No TPM 2.0, Secure Boot or 4 GB RAM checks. Uses a local account instead of a Microsoft account."),
                        style = MaterialTheme.typography.bodySmall,
                        color = if (checked) scheme.onTertiaryContainer else scheme.onSurfaceVariant,
                    )
                }
                Switch(checked = checked, onCheckedChange = onCheckedChange)
            }
            AnimatedVisibility(
                visible = checked,
                enter = expandVertically() + fadeIn(),
                exit = shrinkVertically() + fadeOut(),
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(
                        value = userName,
                        onValueChange = onUserNameChange,
                        label = { Text(t("Local account name")) },
                        leadingIcon = { Icon(Icons.Outlined.Person, null) },
                        singleLine = true,
                        isError = userNameError != null,
                        supportingText = userNameError?.let { { Text(it) } },
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Icon(Icons.Outlined.Info, null, tint = scheme.onTertiaryContainer, modifier = Modifier.size(18.dp))
                        Text(
                            t("The password starts empty: Windows asks you to set one the first time you sign in."),
                            style = MaterialTheme.typography.bodySmall,
                            color = scheme.onTertiaryContainer,
                        )
                    }
                }
            }
        }
    }
}
