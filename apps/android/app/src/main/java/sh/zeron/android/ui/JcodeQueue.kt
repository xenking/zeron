package sh.zeron.android.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import uniffi.zeron_core.JcodeChat
import uniffi.zeron_core.JcodeQueued
import java.util.UUID

// The server takes a complete permutation. Only adjacent entries of the same
// delivery mode move, leaving every slot in the other mode untouched.
internal fun List<JcodeQueued>.moveEarlier(row: JcodeQueued): List<String>? {
    val at = indexOf(row)
    if (at < 1 || row.editing) return null
    val previous = (at - 1 downTo 0).firstOrNull { get(it).steering == row.steering } ?: return null
    if (get(previous).editing) return null
    return map { it.id }.toMutableList().also { java.util.Collections.swap(it, at, previous) }
}

// An editing flag is not proof that this connection still owns the hold.
// Reacquire through the server even when only the acknowledgement was lost.
internal fun JcodeQueued.editAction(saved: QueueEdit?): String? = when {
    saved != null && saved.original != text -> null
    editing || saved != null -> "Resume editing"
    else -> "Edit message"
}

@Composable
internal fun JcodeQueue(
    rows: List<JcodeQueued>, draft: JcodeDraft, working: Boolean, enabled: Boolean,
    perform: ((JcodeChat) -> Unit, () -> Unit) -> Unit,
) {
    var editor by remember { mutableStateOf<String?>(null) }
    val edits = draft.queuedEdits
    val lost = edits.filter { (id, edit) -> rows.none { it.id == id && it.text == edit.original } }
    val ordered = remember(rows) { rows.sortedByDescending { it.steering } }

    Surface(Modifier.fillMaxWidth().padding(horizontal = 14.dp), shape = RoundedCornerShape(18.dp),
        color = MaterialTheme.colorScheme.surfaceContainer) {
        LazyColumn(Modifier.heightIn(max = if (editor != null) 216.dp else 144.dp)) {
            items(lost.keys.toList(), key = { "unsaved-$it" }) { id ->
                val change = lost.getValue(id)
                Row(Modifier.padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("Queue changed · unsaved edit", style = MaterialTheme.typography.labelMedium)
                        SelectionContainer { Text(change.text) }
                    }
                    TextButton({ draft.composer.setText(change.text); edits.remove(id); editor = null },
                        enabled = enabled && !draft.composer.hasContent && draft.request == null) { Text("To draft") }
                    IconButton({ edits.remove(id); editor = null }) { ZIcon(ZIcons.Close, "Discard edit") }
                }
            }
            items(ordered, key = { it.id }) { row ->
                val id = row.id
                val action = row.editAction(edits[id])
                val current = edits[id]?.takeIf { action != null }
                val active = editor == id && current != null
                val allowed = enabled && (editor == null || editor in lost)
                val next = if (row.steering) Delivery.Queue else Delivery.Steer
                val earlier = rows.moveEarlier(row)
                fun request() = UUID.randomUUID().toString()
                fun clear() { editor = null; edits.remove(id) }
                Row(Modifier.fillMaxWidth().padding(start = 10.dp, end = 4.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    if (active && current != null) {
                        TextField(current.text, { edits[id] = current.copy(text = it) }, Modifier.weight(1f),
                            enabled = enabled, maxLines = 4, label = { Text("Edit queued message") })
                        IconButton({
                            perform({ it.editQueued(id, request(), current.original, current.text) }, ::clear)
                        }, enabled = enabled && (current.text.isNotBlank() || row.attachments > 0u)) {
                            ZIcon(ZIcons.Check, "Save changes")
                        }
                        IconButton({ perform({ it.holdQueued(id, request(), false) }, ::clear) }, enabled = enabled) {
                            ZIcon(ZIcons.Close, "Cancel edit")
                        }
                    } else {
                        val label = if (row.steering) Delivery.Steer else Delivery.Queue
                        ZIcon(if (row.steering) ZIcons.ArrowRight else ZIcons.Queue, label.label,
                            Modifier.size(17.dp), tint = if (row.steering) MaterialTheme.colorScheme.primary
                            else MaterialTheme.colorScheme.onSurfaceVariant)
                        Column(Modifier.weight(1f).padding(horizontal = 6.dp)) {
                            Text(current?.text ?: row.text.ifBlank { "Attachment" }, maxLines = 1,
                                overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
                            if (current != null || row.editing || row.attachments > 0u) {
                                Text(when {
                                    row.editing -> "Editing"
                                    current != null -> "Unsaved edit"
                                    else -> if (row.attachments == 1u) "1 attachment" else "${row.attachments} attachments"
                                }, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.primary)
                            }
                        }
                        if (earlier != null) IconButton({
                            perform({ it.reorderQueued(earlier, request()) }, {})
                        }, enabled = allowed) { ZIcon(ZIcons.ArrowUp, "Move earlier in " + label.label) }
                        if (action != null) IconButton({ perform({ it.holdQueued(id, request(), true) }, {
                            edits.putIfAbsent(id, QueueEdit(row.text, row.text))
                            editor = id
                        }) }, enabled = allowed) { ZIcon(ZIcons.Rename, action) }
                        if (!row.editing) {
                            IconButton({ perform({ it.removeQueued(id, request()) }, {}) }, enabled = allowed) {
                                ZIcon(ZIcons.Delete, "Remove from queue")
                            }
                            if (working) {
                                IconButton({ perform({ it.deliverQueued(id, next.wire) }, {}) }, enabled = allowed) {
                                    ZIcon(if (row.steering) ZIcons.Queue else ZIcons.ArrowRight, next.label)
                                }
                                IconButton({ perform({ it.deliverQueued(id, "interrupt") }, {}) }, enabled = allowed) {
                                    ZIcon(ZIcons.Send, "Interrupt and send", tint = MaterialTheme.colorScheme.primary)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
