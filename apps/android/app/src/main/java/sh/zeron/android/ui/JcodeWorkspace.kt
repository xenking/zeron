package sh.zeron.android.ui

import android.app.Application
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.unit.dp
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlinx.coroutines.*
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import uniffi.zeron_core.*

/** One connection per foreground workspace. Rotation keeps the authenticated
 * stream and drafts, leaving a host clears its in-memory data. */
class DirectWorkspace(app: Application) : AndroidViewModel(app) {
    private val directory = app.noBackupFilesDir.absolutePath
    private val prefs = app.getSharedPreferences("jcode", Context.MODE_PRIVATE)
    var target by mutableStateOf(prefs.getString("target", "").orEmpty())
    var relay by mutableStateOf(prefs.getString("relay", "").orEmpty())
    var relayOnly by mutableStateOf(prefs.getBoolean("relayOnly", true))
    var ssh by mutableStateOf(prefs.getBoolean("ssh", false))
    var sshHost by mutableStateOf(prefs.getString("address", "").orEmpty())
    var sshUser by mutableStateOf(prefs.getString("user", "").orEmpty())
    var sshPort by mutableStateOf(prefs.getString("port", "22").orEmpty())
    var sshPin by mutableStateOf(prefs.getString("pin", "").orEmpty())
    var sshKey by mutableStateOf("")
    var publicId by mutableStateOf("")
    var host by mutableStateOf<JcodeHost?>(null)
        private set
    var sessions by mutableStateOf(emptyList<JcodeSession>())
    var current by mutableStateOf<JcodeSession?>(null)
    var busy by mutableStateOf(false)
    var problem by mutableStateOf<String?>(null)
    internal val drafts = mutableMapOf<String, JcodeDraft>()
    internal var delivery by mutableStateOf(Delivery.from(prefs.getString("delivery", null)))
        private set

    internal fun chooseDelivery(mode: Delivery) {
        delivery = mode
        prefs.edit().putString("delivery", mode.wire).apply()
    }
    private var generation = 0

    init {
        viewModelScope.launch {
            try { publicId = withContext(Dispatchers.IO) { jcodeDeviceId(directory) } }
            catch (e: Exception) { problem = jcodeMessage(e) }
            try { sshKey = withContext(Dispatchers.IO) { jcodeSshPublicKey(directory) } }
            catch (e: Exception) { problem = jcodeMessage(e) }
        }
    }

    private fun request(block: suspend () -> Unit) {
        if (busy) return
        val token = generation
        busy = true
        problem = null
        viewModelScope.launch {
            try { block() }
            catch (e: CancellationException) { throw e }
            catch (e: Exception) { if (token == generation) {
                val message = jcodeMessage(e)
                problem = when {
                    !ssh && (message.contains("connection lost", true) || message.contains("timed out", true)) ->
                        "Could not reach Jcode. Check the relay URL and make sure the relay and the computer both allow this phone."
                    else -> message
                }
            } }
            finally { if (token == generation) busy = false }
        }
    }

    fun connect() = request {
        // A retry re-dials the same authenticated target. Keep the current
        // conversation and its immutable submissions until the new host is ready.
        val previous = host
        val address = target.trim()
        val relayUrl = relay.trim()
        val only = relayOnly
        val token = generation
        var pending: JcodeHost? = null
        try {
            val list = withContext(Dispatchers.IO) {
                val opened = if (ssh) JcodeHost.ssh(directory, sshHost, sshPort.toUShort(), sshUser, sshPin)
                    else JcodeHost(directory, address, relayUrl, only)
                pending = opened
                opened.sessions()
            }
            if (token == generation) {
                sessions = list
                host = pending
                pending = null
                if (previous != null) viewModelScope.launch(Dispatchers.IO) { previous.close() }
                prefs.edit().apply {
                    putBoolean("ssh", ssh)
                    if (ssh) {
                        putString("address", sshHost)
                        putString("user", sshUser)
                        putString("port", sshPort)
                        putString("pin", sshPin)
                    } else {
                        putString("target", address)
                        putString("relay", relayUrl)
                        putBoolean("relayOnly", only)
                    }
                }.apply()
            }
        } finally {
            withContext(NonCancellable + Dispatchers.IO) { pending?.close() }
        }
    }

    fun update(change: (JcodeHost) -> JcodeSession? = { null }) {
        val connection = host ?: return
        request {
            val created = withContext(Dispatchers.IO) { change(connection) }
            if (host !== connection) return@request
            if (created != null) {
                sessions = listOf(created) + sessions.filterNot { it.id == created.id }
                current = created
            } else {
                val list = withContext(Dispatchers.IO) { connection.sessions() }
                if (host === connection) sessions = list
            }
        }
    }

    fun disconnect() {
        generation++
        val old = host
        current = null
        host = null
        busy = false
        sessions = emptyList()
        drafts.clear()
        problem = null
        viewModelScope.launch(Dispatchers.IO) { old?.close() }
    }
    override fun onCleared() { host?.close() }
}

@Composable
internal fun JcodeWorkspace() {
    val state = viewModel<DirectWorkspace>()
    val session = state.current
    val host = state.host
    var confirmDisconnect by remember { mutableStateOf(false) }
    if (confirmDisconnect) AlertDialog(
        onDismissRequest = { confirmDisconnect = false },
        title = { Text("Disconnect and discard drafts?") },
        text = { Text("This clears unsent messages and unsaved file edits on this phone. Your sessions stay on the computer.") },
        dismissButton = { TextButton({ confirmDisconnect = false }) { Text("Keep connected") } },
        confirmButton = { TextButton({ confirmDisconnect = false; state.disconnect() }) { Text("Disconnect") } })
    fun back() {
        when {
            session != null -> { state.current = null; state.update() }
            host != null && state.drafts.values.any { it.hasUnsentWork } -> confirmDisconnect = true
            host != null || state.busy -> state.disconnect()
        }
    }
    BackHandler(enabled = host != null || state.busy) { back() }
    Box(Modifier.fillMaxSize().safeDrawingPadding().imePadding(), contentAlignment = Alignment.TopCenter) {
        Column(Modifier.widthIn(max = 840.dp).fillMaxSize()) {
            if (host != null && session != null) {
                if (state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
                state.problem?.let { ConnectionIssue(it) { state.problem = null } }
                key(host, session.id) {
                    JcodeConversation(host, session, state.drafts.getOrPut(session.id) { JcodeDraft() },
                        state.delivery, state::chooseDelivery, ::back, state::connect, state.busy)
                }
            } else {
                Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (host != null) IconButton(onClick = ::back) { ZIcon(ZIcons.Settings, "Connection settings") }
                    else Spacer(Modifier.width(12.dp))
                    Text(if (host == null) "Connect to Jcode" else "Sessions", Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
                    if (host != null) {
                        if (state.problem != null) TextButton(state::connect, enabled = !state.busy) { Text("Reconnect") }
                        IconButton(onClick = { state.update() }, enabled = !state.busy) { ZIcon(ZIcons.Refresh, "Refresh sessions") }
                    }
                }
                if (state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
                state.problem?.let { ConnectionIssue(it) { state.problem = null } }
                if (host == null && state.problem != null && localNetworkBlocked(LocalContext.current)) {
                    Text("For a local address, allow Local network in Android app permissions.",
                        Modifier.padding(horizontal = 20.dp), style = MaterialTheme.typography.bodySmall)
                }
                if (host == null) PairHost(state) else SessionCatalog(state)
            }
        }
    }
}

@Composable
internal fun ConnectionIssue(text: String, dismiss: () -> Unit) {
    Surface(Modifier.fillMaxWidth().padding(horizontal = 12.dp), shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.errorContainer) {
        Row(Modifier.padding(start = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(text, Modifier.weight(1f).padding(vertical = 10.dp), maxLines = 5, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall)
            IconButton(onClick = dismiss) { ZIcon(ZIcons.Close, "Dismiss") }
        }
    }
}

@Composable
private fun PairHost(state: DirectWorkspace) {
    val context = LocalContext.current
    val connect = rememberConnectAction(state::connect)
    var copied by remember { mutableStateOf("") }
    fun copy(label: String, text: String) {
        context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(label, text))
        copied = label
    }
    Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            FilterChip(!state.ssh, { state.ssh = false; state.problem = null }, { Text("Iroh") }, enabled = !state.busy)
            FilterChip(state.ssh, { state.ssh = true; state.problem = null }, { Text("SSH") }, enabled = !state.busy)
        }
        if (state.ssh) {
            SshSetup(state, connect)
            return@Column
        }
        Text("Your computer", style = MaterialTheme.typography.titleMedium)
        Text("Paste the output of jcode iroh identity from your computer, or enter the two fields below.",
            style = MaterialTheme.typography.bodyMedium)
        val addressInput = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false)
        OutlinedTextField(state.target, {
            val parsed = parseHostInput(it)
            state.target = parsed.target
            parsed.relay?.let { url -> state.relay = url }
        }, singleLine = true, enabled = !state.busy, modifier = Modifier.fillMaxWidth(),
            keyboardOptions = addressInput,
            label = { Text("Endpoint ID or ticket") },
            trailingIcon = { if (state.target.isNotEmpty()) IconButton(onClick = { state.target = "" }, enabled = !state.busy) { ZIcon(ZIcons.Close, "Clear endpoint") } })
        OutlinedTextField(state.relay, { state.relay = it }, singleLine = true, enabled = !state.busy, modifier = Modifier.fillMaxWidth(),
            keyboardOptions = addressInput,
            label = { Text("Iroh relay URL") }, placeholder = { Text("https://relay.example.org") },
            trailingIcon = { if (state.relay.isNotEmpty()) IconButton(onClick = { state.relay = "" }, enabled = !state.busy) { ZIcon(ZIcons.Close, "Clear relay") } })
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(end = 12.dp)) {
                Text("Relay only", style = MaterialTheme.typography.titleSmall)
                Text(when {
                    state.target.isNotBlank() && state.relayOnly && state.relay.isBlank() ->
                        "Enter the HTTPS relay URL from your computer to connect."
                    state.relay.contains(".ts.net", true) -> "Turn on Tailscale for a private relay. Keep the full path."
                    state.relayOnly -> "Use only the HTTPS relay above."
                    else -> "Allow direct connections. Leave the URL blank for an IP ticket without a relay."
                }, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Switch(state.relayOnly, { state.relayOnly = it }, enabled = !state.busy)
        }
        HorizontalDivider()
        Text("Trust this phone", style = MaterialTheme.typography.titleMedium)
        Text("Run the command once on your computer to grant owner access. If your relay has an allowlist, add the phone ID there too.",
            style = MaterialTheme.typography.bodyMedium)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilledTonalButton(enabled = state.publicId.isNotEmpty(), onClick = {
                copy("Command", "jcode iroh allow ${state.publicId} android --role owner-device")
            }) {
                ZIcon(ZIcons.Copy, null, Modifier.size(16.dp))
                Spacer(Modifier.width(8.dp))
                Text(if (copied == "Command") "Command copied" else "Copy command")
            }
            TextButton(enabled = state.publicId.isNotEmpty(), onClick = { copy("ID", state.publicId) }) {
                Text(if (copied == "ID") "ID copied" else "Copy phone ID")
            }
        }
        Button(connect, Modifier.fillMaxWidth().heightIn(min = 52.dp),
            enabled = state.publicId.isNotBlank() && state.target.isNotBlank() &&
                (!state.relayOnly || state.relay.isNotBlank()) && !state.busy) {
            Text(if (state.busy) "Connecting…" else "Connect")
        }
    }
}

@Composable
private fun SshSetup(state: DirectWorkspace, connect: () -> Unit) {
    val context = LocalContext.current
    var copied by remember { mutableStateOf(false) }
    Text("1   Authorize this phone", style = MaterialTheme.typography.titleMedium)
    Text("Add this public key to the remote user's authorized_keys. It grants SSH access to that account. Jcode must be on the host's PATH.", style = MaterialTheme.typography.bodyMedium)
    FilledTonalButton(onClick = {
        context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Phone public key", state.sshKey))
        copied = true
    }, enabled = state.sshKey.isNotEmpty()) {
        ZIcon(ZIcons.Copy, null, Modifier.size(16.dp))
        Spacer(Modifier.width(8.dp))
        Text(if (copied) "Public key copied" else "Copy phone public key")
    }
    Text("2   Verify your computer", style = MaterialTheme.typography.titleMedium)
    Text("Paste its OpenSSH public host key from a trusted source. Use the full public line, never a private key.", style = MaterialTheme.typography.bodyMedium)
    OutlinedTextField(state.sshHost, { state.sshHost = it.trim() }, Modifier.fillMaxWidth(), enabled = !state.busy, singleLine = true, label = { Text("IP address") })
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        OutlinedTextField(state.sshUser, { state.sshUser = it.trim() }, Modifier.weight(2f), enabled = !state.busy, singleLine = true, label = { Text("SSH user") })
        OutlinedTextField(state.sshPort, { state.sshPort = it.filter(Char::isDigit).take(5) }, Modifier.weight(1f), enabled = !state.busy, singleLine = true, label = { Text("Port") })
    }
    OutlinedTextField(state.sshPin, { if (!it.contains("PRIVATE KEY")) state.sshPin = it }, Modifier.fillMaxWidth(), enabled = !state.busy,
        singleLine = true, label = { Text("Public host key") }, placeholder = { Text("ssh-ed25519 AAAA…") })
    Button(connect, Modifier.fillMaxWidth().heightIn(min = 52.dp), enabled = !state.busy && state.sshKey.isNotEmpty() &&
        state.sshUser.isNotBlank() && state.sshHost.isNotBlank() && (state.sshPort.toUShortOrNull()?.toInt() ?: 0) > 0 && state.sshPin.isNotBlank()) {
        Text(if (state.busy) "Connecting…" else "Connect")
    }
}

@Composable
private fun SessionCatalog(state: DirectWorkspace) {
    var query by rememberSaveable { mutableStateOf("") }
    var create by rememberSaveable { mutableStateOf(false) }
    var edit by remember { mutableStateOf<JcodeSession?>(null) }
    var confirm by remember { mutableStateOf(false) }
    val folders = remember(state.sessions) { state.sessions.map { it.directory }.filter { it.isNotEmpty() }.distinct() }
    var archived by rememberSaveable { mutableStateOf(false) }
    val visible = remember(state.sessions, query, archived) {
        state.sessions.filter { it.archived == archived && (it.title.contains(query, true) || it.directory.contains(query, true)) }
    }
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        OutlinedTextField(query, { query = it }, Modifier.weight(1f), singleLine = true, placeholder = { Text("Chats or projects") },
            shape = RoundedCornerShape(24.dp), leadingIcon = { ZIcon(ZIcons.Search, null) })
        Spacer(Modifier.width(8.dp))
        if (archived || state.sessions.any { it.archived }) {
            IconButton({ archived = !archived }) { ZIcon(if (archived) ZIcons.Chat else ZIcons.Archive, if (archived) "Active chats" else "Archived chats") }
        }
        FilledIconButton(onClick = { create = true }, enabled = !state.busy, modifier = Modifier.size(52.dp)) { ZIcon(ZIcons.Plus, "New chat") }
    }
    if (visible.isEmpty()) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            if (query.isBlank() && !archived) TextButton({ create = true }) { Text("Start your first chat") } else Text("No matching chats")
        }
    } else LazyColumn(contentPadding = PaddingValues(vertical = 12.dp)) {
        items(visible, key = { it.id }) { session ->
            ListItem(
                modifier = Modifier.clickable(enabled = !state.busy && !archived) { state.current = session },
                headlineContent = { Text(session.title, maxLines = 2, overflow = TextOverflow.Ellipsis) },
                supportingContent = {
                    Text(listOf(session.directory.substringAfterLast('/'), session.status).filter { it.isNotBlank() }.joinToString(" · "),
                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                },
                leadingContent = { ZIcon(ZIcons.Chat, null) },
                trailingContent = {
                    if (archived) IconButton({ state.update { it.restore(session.id); null } }) { ZIcon(ZIcons.Unarchive, "Restore chat") }
                    else IconButton({ edit = session }) { ZIcon(ZIcons.Rename, "Edit chat") }
                }
            )
        }
    }
    if (create) {
        var folder by rememberSaveable { mutableStateOf("") }
        AlertDialog(onDismissRequest = { create = false }, title = { Text("New chat") }, text = {
            Column {
                OutlinedTextField(folder, { folder = it }, label = { Text("Folder on computer") }, placeholder = { Text("Host default") }, singleLine = true)
                LazyColumn(Modifier.heightIn(max = 230.dp)) {
                    items(folders.filter { it.contains(folder, true) }) { path ->
                        ListItem(headlineContent = { Text(path.substringAfterLast('/')) }, supportingContent = { Text(path, maxLines = 2) },
                            modifier = Modifier.clickable { folder = path })
                    }
                }
            }
        }, confirmButton = { Button({ create = false; state.update { it.create(folder.trim().ifEmpty { null }) } }) { Text("Create") } },
            dismissButton = { TextButton({ create = false }) { Text("Cancel") } })
    }
    edit?.let { session ->
        var title by remember(session) { mutableStateOf(session.title) }
        AlertDialog(onDismissRequest = { edit = null; confirm = false },
            title = { Text(if (confirm) "Archive chat?" else "Rename chat") },
            text = {
                if (confirm) Text(session.title) else Column {
                    OutlinedTextField(title, { title = it }, singleLine = true, label = { Text("Title") })
                    TextButton({ edit = null; state.update { it.fork(session.id) } }) { Text("Fork into new chat") }
                }
            }, confirmButton = {
                Button(enabled = confirm || title.isNotBlank(), onClick = {
                    val archive = confirm
                    state.update { if (archive) it.archive(session.id) else it.rename(session.id, title.trim()); null }
                    edit = null
                    confirm = false
                }) { Text(if (confirm) "Archive" else "Save") }
            }, dismissButton = {
                Row {
                    if (!confirm) TextButton({ confirm = true }) { Text("Archive") }
                    TextButton({ edit = null; confirm = false }) { Text("Cancel") }
                }
            })
    }
}
