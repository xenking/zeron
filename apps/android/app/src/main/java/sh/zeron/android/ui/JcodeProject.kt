package sh.zeron.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import sh.zeron.android.core.CloudStore
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import uniffi.zeron_core.*

internal data class FileEdit(val digest: String, val text: String)

@Composable
internal fun HostDialog(
    title: String, dismiss: () -> Unit, canClose: Boolean = true,
    actions: @Composable RowScope.() -> Unit = {},
    body: @Composable ColumnScope.() -> Unit,
) {
    Dialog({ if (canClose) dismiss() }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.widthIn(max = 660.dp).fillMaxWidth(.96f).heightIn(max = 700.dp),
            shape = MaterialTheme.shapes.extraLarge, tonalElevation = 4.dp) {
            Column(Modifier.padding(12.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(title, Modifier.weight(1f).padding(start = 8.dp), maxLines = 2,
                        overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleMedium)
                    actions()
                    IconButton(dismiss, enabled = canClose) { ZIcon(ZIcons.Close, "Close") }
                }
                body()
            }
        }
    }
}

@Composable
internal fun ProjectDocument(chat: JcodeChat, file: JcodeFile, state: JcodeDraft, dismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    val path = file.path
    val edit = state.documents[path]
    val stale = edit != null && edit.digest != file.editDigest
    var problem by remember { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }
    var confirmDiscard by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf(edit != null) }
    var compare by remember { mutableStateOf(false) }
    HostDialog(path, dismiss, canClose = !saving, actions = {
        if (!editing && file.editDigest != null) TextButton({ editing = true }) { Text("Edit") }
    }) {
        if (file.truncated) Text("Preview only · part of this file is shown", style = MaterialTheme.typography.bodySmall)
        if (stale) {
            Text("File changed. Your draft is still here.", color = MaterialTheme.colorScheme.error)
            Row {
                TextButton({ compare = !compare }) { Text(if (compare) "Your draft" else "Compare versions") }
                val digest = file.editDigest
                if (compare && digest != null && edit != null) TextButton({
                    state.documents[path] = FileEdit(digest, edit.text)
                    compare = false
                }) { Text("Keep editing draft") }
            }
            if (compare) {
                Text("Current file", style = MaterialTheme.typography.labelMedium)
                CodePreview(file.text, false)
                Text("Your draft", style = MaterialTheme.typography.labelMedium)
            }
        }
        if (editing) {
            OutlinedTextField(edit?.text ?: file.text, { text ->
                val digest = edit?.digest ?: file.editDigest ?: return@OutlinedTextField
                if (text == file.text) state.documents.remove(path)
                else state.documents[path] = FileEdit(digest, text)
            }, Modifier.fillMaxWidth().weight(1f, fill = false), minLines = 4, maxLines = 22, enabled = !saving, readOnly = stale,
                textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace))
            problem?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            Row(verticalAlignment = Alignment.CenterVertically) {
                TextButton({ if (edit == null) editing = false else confirmDiscard = true }, enabled = !saving) {
                    Text(if (edit == null) "Cancel" else "Discard draft")
                }
                Spacer(Modifier.weight(1f))
                if (edit != null) Button({
                    saving = true
                    scope.launch {
                        try {
                            withContext(Dispatchers.IO) { chat.saveFile(path, edit.digest, edit.text) }
                            if (state.documents[path] == edit) state.documents.remove(path)
                            dismiss()
                        } catch (e: CancellationException) { throw e }
                        catch (e: Exception) {
                            problem = CloudStore.message(e)
                        } finally { saving = false }
                    }
                }, enabled = !saving && !stale && problem == null) { Text(if (saving) "Saving…" else "Save") }
            }
        } else {
            CodePreview(file.text, false)
        }
    }
    if (confirmDiscard) AlertDialog(onDismissRequest = { confirmDiscard = false }, title = { Text("Discard your edits?") },
        confirmButton = { TextButton({ state.documents.remove(path); editing = false; confirmDiscard = false; problem = null }) { Text("Discard") } },
        dismissButton = { TextButton({ confirmDiscard = false }) { Text("Keep editing") } })
}

@Composable
private fun ColumnScope.CodePreview(text: String, patch: Boolean) {
    val lines = remember(text) { text.lines() }
    val scroll = rememberScrollState()
    SelectionContainer(Modifier.weight(1f, fill = false)) {
        LazyColumn(Modifier.fillMaxWidth().horizontalScroll(scroll).padding(8.dp)) {
            items(lines) { line ->
                val color = when {
                    !patch -> LocalContentColor.current
                    line.startsWith("+") -> MaterialTheme.colorScheme.tertiary
                    line.startsWith("-") -> MaterialTheme.colorScheme.error
                    line.startsWith("@@") -> MaterialTheme.colorScheme.primary
                    else -> LocalContentColor.current
                }
                Text(line, color = color, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

internal data class ChangeSide(val file: JcodeChange, val staged: Boolean)
internal fun List<JcodeChange>.sides(): List<ChangeSide> {
    val working = filter { it.status.getOrNull(1)?.isWhitespace() == false }.map { ChangeSide(it, false) }
    val staged = filter { it.status.isNotEmpty() && it.status[0] in "MADTRC" }.map { ChangeSide(it, true) }
    return working + staged
}

@Composable
internal fun ProjectChanges(chat: JcodeChat, dismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var status by remember { mutableStateOf<JcodeChanges?>(null) }
    var selected by remember { mutableStateOf<ChangeSide?>(null) }
    var patch by remember { mutableStateOf("") }
    var issue by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    fun <T> request(action: () -> T, apply: (T) -> Unit) {
        if (busy) return
        busy = true
        issue = null
        scope.launch {
            try { apply(withContext(Dispatchers.IO) { action() }) }
            catch (e: CancellationException) { throw e }
            catch (e: Exception) { issue = CloudStore.message(e) }
            finally { busy = false }
        }
    }
    fun refresh() = request({ chat.changes() }) { status = it; selected = null }
    LaunchedEffect(chat) { refresh() }
    val repo = status
    val side = selected
    HostDialog(side?.file?.path ?: "Changes", dismiss, canClose = !busy, actions = {
        if (side != null) IconButton({ selected = null; issue = null }, enabled = !busy) { ZIcon(ZIcons.ArrowLeft, "All changes") }
        IconButton({ refresh() }, enabled = !busy) { ZIcon(ZIcons.Refresh, "Refresh changes") }
    }) {
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        issue?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        if (repo == null) return@HostDialog
        Text(repo.branch ?: "Detached HEAD", style = MaterialTheme.typography.labelMedium, modifier = Modifier.padding(8.dp))
        if (side != null) {
            if (patch.isEmpty()) Text("No text changes to display") else CodePreview(patch, true)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(if (side.staged) "Staged" else "Working tree", Modifier.weight(1f))
                if (repo.canStage) Button({
                    request({ chat.updateIndex(repo.head, side.file.path, side.file.status, !side.staged) }) {
                        status = it
                        selected = null
                    }
                }, enabled = !busy && issue == null) { Text(if (side.staged) "Unstage file" else "Stage file") }
            }
        } else {
            if (repo.omitted > 0uL) Text("Some changes need to be reviewed on the computer.")
            if (repo.files.isEmpty() && repo.omitted == 0uL) Text("No changes in this project", Modifier.padding(12.dp))
            val rows = remember(repo) { repo.files.sides() }
            LazyColumn(Modifier.weight(1f, fill = false)) {
                items(rows) { change ->
                    ListItem(headlineContent = { Text(change.file.path) }, supportingContent = {
                        Text(when {
                            change.staged -> "Staged"
                            change.file.status == "??" -> "New file"
                            else -> "Working tree"
                        })
                    }, modifier = Modifier.clickable(enabled = !busy) {
                        request({ chat.diff(repo.head, change.file.path, change.staged) }) { patch = it; selected = change }
                    })
                }
            }
        }
    }
}
