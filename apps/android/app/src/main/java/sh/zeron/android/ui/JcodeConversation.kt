package sh.zeron.android.ui

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.foundation.horizontalScroll
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.*
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import sh.zeron.android.transcript.Transcript
import sh.zeron.android.transcript.TranscriptActions
import sh.zeron.android.transcript.TranscriptState
import uniffi.zeron_core.*
import java.util.UUID

private data class Preview(val title: String, val content: String, val mono: Boolean)
private enum class Picker(val heading: String) { Models("Models"), Effort("Reasoning effort"), Speed("Speed"), Skills("Skills"), Files("Project files") }

@Composable
internal fun ColumnScope.JcodeConversation(
    host: JcodeHost, session: JcodeSession, state: JcodeDraft,
    delivery: Delivery, chooseDelivery: (Delivery) -> Unit, back: () -> Unit, disconnect: () -> Unit,
) {
    val draft = state.composer
    val context = LocalContext.current
    val uri = LocalUriHandler.current
    val scope = rememberCoroutineScope()
    var chat by remember { mutableStateOf<JcodeChat?>(null) }
    var live by remember { mutableStateOf<JcodeState?>(null) }
    var failed by remember { mutableStateOf(false) }
    var issue by remember { mutableStateOf<String?>(null) }
    var pending by remember { mutableStateOf(false) }
    var attempt by remember { mutableIntStateOf(0) }
    var models by remember { mutableStateOf<JcodeModels?>(null) }
    var picker by remember { mutableStateOf<Picker?>(null) }
    var preview by remember { mutableStateOf<Preview?>(null) }
    val locked = pending || state.request != null || state.sending
    val transcript = remember { TranscriptState() }
    var viewing by remember { mutableStateOf<ImageBitmap?>(null) }
    suspend fun load(ref: String, maxSide: Int): ImageBitmap? {
        val connection = chat ?: return null
        return withContext(Dispatchers.IO) {
            runCatching {
                val data = connection.image(ref) ?: return@runCatching null
                val bytes = Base64.decode(data, Base64.DEFAULT)
                val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
                if (bounds.outWidth < 1 || bounds.outHeight < 1) return@runCatching null
                val options = BitmapFactory.Options().apply { inSampleSize = 1 }
                while (maxOf(bounds.outWidth, bounds.outHeight) / options.inSampleSize > maxSide) options.inSampleSize *= 2
                BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)?.asImageBitmap()
            }.getOrNull()
        }
    }
    viewing?.let { ImageViewer(it) { viewing = null } }
    DisposableEffect(transcript) { onDispose { transcript.close() } }
    LaunchedEffect(attempt) {
        var opened: JcodeChat? = null
        failed = false
        issue = null
        live = null
        try {
            val connection = withContext(Dispatchers.IO) { host.open(session.id).also { opened = it } }
            chat = connection
            while (isActive) {
                val pendingId = state.request?.id
                val update = withContext(Dispatchers.IO) { connection.poll(transcript.engine, pendingId) }
                update.confirmed?.let(state::acknowledge)
                live = update
                update.error?.let { issue = it }
                delay(16)
            }
        } catch (e: CancellationException) { throw e }
        catch (e: Exception) { failed = true; issue = e.message ?: "Could not open chat" }
        finally {
            chat = null
            withContext(NonCancellable + Dispatchers.IO) { opened?.close() }
        }
    }
    LaunchedEffect(chat) {
        val connection = chat ?: return@LaunchedEffect
        try { models = withContext(Dispatchers.IO) { connection.models() } }
        catch (e: CancellationException) { throw e }
        catch (_: Exception) { models = null } // Catalog is optional on older hosts.
    }
    fun <T> perform(action: (JcodeChat) -> T, done: (T) -> Unit = {}) {
        val connection = chat ?: return
        if (pending) return
        pending = true
        issue = null
        scope.launch {
            try {
                val result = withContext(Dispatchers.IO) { action(connection) }
                if (chat === connection) done(result)
            } catch (e: CancellationException) { throw e }
            catch (e: Exception) { issue = e.message ?: "Action failed" }
            finally { pending = false }
        }
    }
    fun send(mode: String) {
        val connection = chat ?: return
        if (pending) return
        val submission = state.begin(mode) ?: return
        issue = null
        scope.launch(start = CoroutineStart.UNDISPATCHED) {
            var accepted = false
            try {
                withContext(Dispatchers.IO) {
                    val encoded = submission.images.map { Base64.encodeToString(it.bytes, Base64.NO_WRAP) }
                    connection.send(submission.text, encoded, submission.skill, submission.mode, submission.id)
                }
                accepted = true
            } catch (e: CancellationException) { throw e }
            catch (e: Exception) { issue = e.message ?: "Could not confirm delivery" }
            finally { state.finish(submission.id, accepted) }
        }
    }
    val photo = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { result ->
        if (result != null) scope.launch {
            val image = Staging.stage(context, result)
            if (image == null) issue = "Could not read this image" else {
                if (draft.images.size >= Staging.MAX_IMAGES || draft.images.sumOf { it.bytes.size } + image.bytes.size > 24 * 1024 * 1024) {
                    issue = "Attach up to 8 images, 24 MB total"
                } else draft.images.add(image)
            }
        }
    }
    Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        IconButton(back) { ZIcon(ZIcons.Back, "Sessions") }
        Column(Modifier.weight(1f)) {
            Text(session.title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(session.directory.substringAfterLast('/').ifBlank { "Jcode" }, style = MaterialTheme.typography.bodySmall, maxLines = 1)
        }
        var details by remember { mutableStateOf(false) }
        Box {
            IconButton({ details = true }, enabled = chat != null) { ZIcon(ZIcons.Context, "Session details") }
            DropdownMenu(details, { details = false }) {
                models?.account?.let { Text("In use · $it", Modifier.padding(12.dp), style = MaterialTheme.typography.labelMedium) }
                for (section in listOf("Tasks", "Usage", "Context", "Agents")) {
                    DropdownMenuItem({ Text(section) }, {
                        details = false
                        perform({ it.details(section) }) { preview = Preview(section, it.ifBlank { "No data from this host" }, false) }
                    })
                }
            }
        }
        IconButton({ picker = Picker.Files }, enabled = chat != null) { ZIcon(ZIcons.Folder, "Project files") }
    }
    if (failed || issue != null) issue?.let { ConnectionIssue(it) { issue = null } }
    if (failed) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.Center) {
            TextButton({ attempt++ }) { Text("Retry chat") }
            TextButton(disconnect) { Text("Reconnect host") }
        }
    }
    val working = live?.working == true
    val enabled = !pending && !state.sending && chat != null && live != null
    Box(Modifier.weight(1f).fillMaxWidth()) {
        Transcript(transcript, TranscriptActions(
            openUrl = { url ->
                if (url.startsWith("https://") || url.startsWith("http://")) {
                    runCatching { uri.openUri(url) }.onFailure { issue = "No browser available" }
                } else issue = "Use Project files to browse the host."
            },
            loadImage = { ref -> load(ref, 512) },
            openImage = { ref -> scope.launch { viewing = load(ref, 2048) } },
            showText = { title, text, mono -> preview = Preview(title, text, mono) }
        ), Modifier.fillMaxSize())
        if (live == null && !failed) CircularProgressIndicator(Modifier.align(Alignment.Center))
        if (live?.empty == true && !working) {
            Text("What should we work on?", Modifier.align(Alignment.Center), style = MaterialTheme.typography.titleLarge)
        }
        if (!transcript.following) SmallFloatingActionButton(
            onClick = { transcript.following = true }, modifier = Modifier.align(Alignment.BottomCenter).padding(8.dp)
        ) { ZIcon(ZIcons.ArrowDown, "Jump to latest") }
    }
    if (pending || working || state.sending) LinearProgressIndicator(Modifier.fillMaxWidth())
    live?.prompt?.let { prompt ->
        key(prompt.id, prompt.revision) {
            QuestionCard(prompt, enabled) { allow, answers ->
                perform({ it.answer(prompt.id, prompt.revision, allow, answers) })
            }
        }
    }
    if (!live?.queued.isNullOrEmpty()) {
        LazyColumn(Modifier.heightIn(max = 116.dp).padding(horizontal = 12.dp)) {
            items(live?.queued.orEmpty(), key = { it.id }) { row ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ZIcon(if (row.steering) ZIcons.ArrowRight else ZIcons.Queue, if (row.steering) "Steering" else "Queued")
                    Text(row.text.ifBlank { "Image" }, Modifier.weight(1f).padding(horizontal = 8.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (row.editing) {
                        Text("Editing", style = MaterialTheme.typography.labelSmall)
                    } else if (working) {
                        val next = if (row.steering) Delivery.Queue else Delivery.Steer
                        TextButton({ perform({ it.deliverQueued(row.id, next.wire) }) }, enabled = enabled) {
                            ZIcon(if (row.steering) ZIcons.Queue else ZIcons.ArrowRight, null, Modifier.size(16.dp))
                            Text(next.label)
                        }
                        TextButton({ perform({ it.deliverQueued(row.id, "interrupt") }) }, enabled = enabled) { Text("Interrupt") }
                    }
                    IconButton({ perform({ it.removeQueued(row.id, UUID.randomUUID().toString()) }) }, enabled = enabled) { ZIcon(ZIcons.Delete, "Remove from queue") }
                }
            }
        }
    }
    Surface(Modifier.fillMaxWidth().padding(10.dp), shape = RoundedCornerShape(26.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh) {
        Column(Modifier.padding(horizontal = 6.dp, vertical = 4.dp)) {
            state.request?.takeUnless { state.sending }?.let { request ->
                Row(Modifier.fillMaxWidth().padding(start = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("Delivery unconfirmed", Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
                    TextButton({ send(request.mode) }, enabled = enabled) { Text("Retry") }
                    TextButton({ state.editAsNew(); issue = null }, enabled = !pending) { Text("Edit as new") }
                }
            }
            if (state.skill != null || draft.images.isNotEmpty()) Row(Modifier.horizontalScroll(rememberScrollState()), verticalAlignment = Alignment.CenterVertically) {
                draft.images.forEach { attachment ->
                    Image(attachment.thumb, "Attached image", Modifier.padding(4.dp).size(52.dp))
                    IconButton({ draft.images.remove(attachment) }, enabled = !locked) { ZIcon(ZIcons.Close, "Remove image") }
                }
                state.skill?.let { name ->
                    InputChip(true, { state.skill = null }, label = { Text("/$name", maxLines = 1, overflow = TextOverflow.Ellipsis) }, enabled = !locked,
                        trailingIcon = { ZIcon(ZIcons.Close, "Remove skill", Modifier.size(16.dp)) })
                }
            }
            val transparent = androidx.compose.ui.graphics.Color.Transparent
            TextField(draft.value, { draft.value = it }, modifier = Modifier.fillMaxWidth(), maxLines = 5,
                enabled = !locked, placeholder = { Text(if (working) "Add a message" else "Ask anything") },
                colors = TextFieldDefaults.colors(focusedContainerColor = transparent, unfocusedContainerColor = transparent,
                    focusedIndicatorColor = transparent, unfocusedIndicatorColor = transparent))
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                var actions by remember { mutableStateOf(false) }
                Box {
                    IconButton({ actions = true }, enabled = enabled && !locked) { ZIcon(ZIcons.Plus, "Add") }
                    DropdownMenu(actions, { actions = false }) {
                        DropdownMenuItem({ Text("Attach image") }, { actions = false; photo.launch("image/*") }, leadingIcon = { ZIcon(ZIcons.Image, null) })
                        DropdownMenuItem({ Text("Skills") }, { actions = false; picker = Picker.Skills }, leadingIcon = { ZIcon(ZIcons.Magic, null) })
                        if (models?.speeds.orEmpty().size > 1) DropdownMenuItem({ Text("Speed") }, { actions = false; picker = Picker.Speed }, leadingIcon = { ZIcon(ZIcons.Effort, null) })
                        if (models?.efforts.orEmpty().isNotEmpty()) DropdownMenuItem({ Text("Reasoning effort") }, { actions = false; picker = Picker.Effort }, leadingIcon = { ZIcon(ZIcons.Effort, null) })
                    }
                }
                TextButton({ picker = Picker.Models }, Modifier.weight(1f), enabled = enabled) {
                    Text(listOfNotNull(models?.current ?: "Model", models?.effort, models?.speed?.takeIf { it.isNotBlank() && it != "Standard" }).joinToString(" · "), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    ZIcon(ZIcons.ChevronDown, null, Modifier.size(16.dp))
                }
                if (working) {
                    DeliveryChip(delivery, true, chooseDelivery)
                    FilledTonalIconButton({ perform({ it.stop() }) }, enabled = enabled) { ZIcon(ZIcons.Stop, "Stop") }
                }
                if (!working || draft.hasContent) {
                    val mode = if (working) delivery.wire else "send"
                    FilledIconButton({ send(mode) }, enabled = enabled && !locked && draft.hasContent) {
                        ZIcon(ZIcons.Send, if (working) delivery.label else "Send")
                    }
                }
            }
        }
    }
    val connection = chat
    if (connection != null) picker?.let { kind ->
        SelectionDialog(kind, connection, models, { picker = null }) { name ->
            picker = null
            when (kind) {
                Picker.Models -> perform({ it.model(name); it.models() }) { models = it }
                Picker.Effort -> perform({ it.effort(name); it.models() }) { models = it }
                Picker.Speed -> perform({ it.speed(name); it.models() }) { models = it }
                Picker.Skills -> state.skill = name
                Picker.Files -> perform({ it.read(name) }) { preview = Preview(name, it, true) }
            }
        }
    }
    preview?.let { value ->
        AlertDialog(onDismissRequest = { preview = null }, title = { Text(value.title, maxLines = 2, overflow = TextOverflow.Ellipsis) },
            text = { SelectionContainer { Text(value.content, Modifier.verticalScroll(rememberScrollState()), style = MaterialTheme.typography.bodySmall,
                fontFamily = if (value.mono) FontFamily.Monospace else FontFamily.Default) } },
            confirmButton = { TextButton({ preview = null }) { Text("Close") } })
    }
}

@Composable
private fun SelectionDialog(kind: Picker, chat: JcodeChat, models: JcodeModels?, dismiss: () -> Unit, choose: (String) -> Unit) {
    var query by remember { mutableStateOf("") }
    var rows by remember { mutableStateOf<List<String>?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    val remote = if (kind == Picker.Files) query else ""
    LaunchedEffect(remote) {
        rows = null
        problem = null
        if (remote.isNotEmpty()) delay(250)
        try {
            rows = withContext(Dispatchers.IO) {
                when (kind) {
                    Picker.Models -> chat.models().names
                    Picker.Files -> chat.files(remote)
                    Picker.Skills -> chat.skills()
                    Picker.Effort -> models?.efforts.orEmpty()
                    Picker.Speed -> models?.speeds.orEmpty()
                }
            }
        } catch (e: CancellationException) { throw e }
        catch (e: Exception) { problem = e.message }
    }
    AlertDialog(onDismissRequest = dismiss, title = { Text(kind.heading) }, text = {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (kind != Picker.Effort && kind != Picker.Speed) OutlinedTextField(query, { query = it }, singleLine = true, placeholder = { Text("Search") })
            val visible = rows?.filter { kind == Picker.Files || it.contains(query, true) }
            when {
                problem != null -> Text(problem.orEmpty())
                visible == null -> LinearProgressIndicator()
                visible.isEmpty() -> Text("No matches on this host")
                else -> LazyColumn(Modifier.heightIn(max = 360.dp)) {
                    items(visible) { item ->
                        ListItem(headlineContent = { Text(item) }, modifier = Modifier.clickable { choose(item) },
                            trailingContent = { if ((kind == Picker.Models && item == models?.current) || (kind == Picker.Effort && item == models?.effort) || (kind == Picker.Speed && item == models?.speed)) ZIcon(ZIcons.Check, "Current") })
                    }
                }
            }
        }
    }, confirmButton = { TextButton(dismiss) { Text("Close") } })
}

@Composable
private fun QuestionCard(prompt: JcodePrompt, enabled: Boolean, submit: (Boolean?, List<JcodeReply>) -> Unit) {
    val replies = remember { mutableStateListOf<JcodeReply>().apply { repeat(prompt.questions.size) { add(JcodeReply(emptyList(), null)) } } }
    Surface(Modifier.fillMaxWidth().padding(10.dp), shape = RoundedCornerShape(18.dp), color = MaterialTheme.colorScheme.secondaryContainer) {
        Column(Modifier.heightIn(max = 260.dp).verticalScroll(rememberScrollState()).padding(14.dp)) {
            when {
                prompt.unsupported -> Text("This form needs to be answered on Desktop.")
                prompt.permission != null -> {
                    Text(prompt.permission.orEmpty())
                    Row {
                        TextButton({ submit(false, emptyList()) }, enabled = enabled) { Text("Deny") }
                        Button({ submit(true, emptyList()) }, enabled = enabled) { Text("Allow once") }
                    }
                }
                else -> {
                    prompt.questions.forEachIndexed { index, question ->
                        val reply = replies[index]
                        Text(question.text, style = MaterialTheme.typography.titleSmall)
                        question.choices.forEach { choice ->
                            val selected = choice.label in reply.selected
                            Row(Modifier.fillMaxWidth().clickable(enabled = enabled) {
                                val next = if (selected) reply.selected - choice.label else if (question.multiple) reply.selected + choice.label else listOf(choice.label)
                                replies[index] = JcodeReply(next, if (question.multiple) reply.other else null)
                            }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                                if (question.multiple) Checkbox(selected, null) else RadioButton(selected, null)
                                Column(Modifier.padding(start = 8.dp)) {
                                    Text(choice.label)
                                    if (choice.description.isNotEmpty()) Text(choice.description, style = MaterialTheme.typography.bodySmall)
                                }
                            }
                        }
                        if (question.other || question.choices.isEmpty()) {
                            OutlinedTextField(reply.other.orEmpty(), { text ->
                                replies[index] = JcodeReply(if (question.multiple) reply.selected else emptyList(), text.ifEmpty { null })
                            }, enabled = enabled, placeholder = { Text("Your answer") })
                        }
                    }
                    Button({ submit(null, replies.toList()) }, enabled = enabled && replies.all { it.selected.isNotEmpty() || !it.other.isNullOrBlank() }) { Text("Submit") }
                }
            }
        }
    }
}
