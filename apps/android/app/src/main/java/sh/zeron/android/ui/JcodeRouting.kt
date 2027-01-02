package sh.zeron.android.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import sh.zeron.android.core.CloudStore
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import uniffi.zeron_core.*

internal fun JcodeLimit.remaining(): Float? =
    cap?.takeIf { it.isFinite() && it > 0 && used.isFinite() }
        ?.let { (1 - used / it).coerceIn(0.0, 1.0).toFloat() }

@Composable
private fun LimitMeter(limit: JcodeLimit) {
    val left = limit.remaining()
    val reset = remember(limit.reset) {
        limit.reset?.let { seconds ->
            runCatching { DateTimeFormatter.ofLocalizedDateTime(FormatStyle.SHORT)
                .withZone(ZoneId.systemDefault()).format(Instant.ofEpochSecond(seconds)) }.getOrNull()
        }
    }
    val low = left != null && left < .1f
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(when (limit.label) { "1w" -> "Weekly"; "month" -> "Monthly"; else -> limit.label },
            Modifier.weight(1f), style = MaterialTheme.typography.labelMedium)
        Text(if (left == null) "${limit.used} ${limit.unit} used" else "${(left * 100).roundToInt()}% left",
            style = MaterialTheme.typography.labelLarge,
            color = if (low) MaterialTheme.colorScheme.error else LocalContentColor.current)
    }
    if (left != null) LinearProgressIndicator(progress = { left }, modifier = Modifier.fillMaxWidth(),
        color = if (low) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary)
    if (reset != null) Text("Resets $reset", style = MaterialTheme.typography.bodySmall)
}

@Composable
internal fun RoutingDialog(chat: JcodeChat, idle: Boolean, dismiss: () -> Unit, updated: (JcodeModels) -> Unit) {
    var data by remember { mutableStateOf<JcodeRouting?>(null) }
    var issue by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var choice by remember { mutableStateOf<JcodeAccount?>(null) }
    val scope = rememberCoroutineScope()
    fun refresh(change: (() -> Unit)? = null) {
        if (busy) return
        busy = true
        issue = null
        scope.launch {
            try {
                if (change != null) {
                    withContext(Dispatchers.IO) { change() }
                    updated(withContext(Dispatchers.IO) { chat.models() })
                }
                data = withContext(Dispatchers.IO) { chat.accounts() }
            } catch (e: CancellationException) { throw e }
            catch (e: Exception) { issue = CloudStore.message(e) }
            finally { busy = false }
        }
    }
    LaunchedEffect(chat) { refresh() }
    val routing = data
    HostDialog("Routing & limits", dismiss, canClose = !busy, actions = {
        IconButton({ refresh() }, enabled = !busy) { ZIcon(ZIcons.Refresh, "Refresh accounts") }
    }) {
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        issue?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        if (routing == null) return@HostDialog
        val selectable = idle && !busy && issue == null && !routing.serverPin
        val label = when {
            routing.serverPin -> "Set by host"
            routing.pinnedAccount != null -> "Pinned for this chat"
            else -> "Host chooses the account"
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(8.dp)) {
                Text(routing.model, fontWeight = FontWeight.Medium)
                Text(label, style = MaterialTheme.typography.bodySmall)
            }
            if (routing.pinnedAccount != null && !routing.serverPin) {
                TextButton({ refresh { chat.selectAccount(routing.model, null) } }, enabled = selectable) { Text("Use auto") }
            }
        }
        if (routing.rows.isEmpty()) Text("No accounts reported by this host", Modifier.padding(8.dp))
        LazyColumn(Modifier.weight(1f, fill = false), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            items(routing.rows) { account ->
                val active = account.inUse || account.pinned
                Surface(shape = MaterialTheme.shapes.large, color = if (active)
                    MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh) {
                    Column(Modifier.fillMaxWidth().padding(14.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(account.id.replaceFirst(":", " · "), fontWeight = FontWeight.SemiBold)
                                Text(listOfNotNull(account.kind, "In use".takeIf { account.inUse },
                                    "Pinned".takeIf { account.pinned }).joinToString(" · "),
                                    style = MaterialTheme.typography.labelMedium)
                            }
                            if (account.selectable && !account.pinned)
                                TextButton({ choice = account }, enabled = selectable) { Text("Pin") }
                        }
                        if (!account.selectable && !active && !routing.serverPin)
                            Text("Unavailable for this model", style = MaterialTheme.typography.bodySmall)
                        if (account.windows.isEmpty()) Text("No limits reported", style = MaterialTheme.typography.bodySmall)
                        account.windows.forEach { LimitMeter(it) }
                    }
                }
            }
        }
    }
    val account = choice
    if (account != null && routing != null) {
        AlertDialog(onDismissRequest = { choice = null },
            title = { Text("Use ${account.id}?") },
            text = { Text("Pin ${routing.model} to this ${account.kind} account for this chat. New requests use its quota and billing.") },
            dismissButton = { TextButton({ choice = null }) { Text("Cancel") } },
            confirmButton = { Button({
                choice = null
                refresh { chat.selectAccount(routing.model, account.id) }
            }, enabled = idle && !busy) { Text("Pin account") } })
    }
}
