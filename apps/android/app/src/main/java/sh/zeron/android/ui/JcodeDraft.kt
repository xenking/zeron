package sh.zeron.android.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.util.UUID

internal data class QueueEdit(val original: String, val text: String)

/** The ViewModel keeps one draft per chat, including any unconfirmed request. */
internal class JcodeDraft {
    val composer = ComposerModel()
    val documents = androidx.compose.runtime.mutableStateMapOf<String, FileEdit>()
    // Preserve an interrupted edit across navigation or host reconnection.
    // A new connection must acquire its own hold before it can save.
    val queuedEdits = androidx.compose.runtime.mutableStateMapOf<String, QueueEdit>()
    var skill by mutableStateOf<String?>(null)
    var request by mutableStateOf<Submission?>(null)
        private set
    var sending by mutableStateOf(false)
        private set

    data class Submission(
        val mode: String, val text: String, val images: List<StagedImage>, val skill: String?,
        val id: String = UUID.randomUUID().toString()
    )

    val hasUnsentWork: Boolean
        get() = composer.hasContent || skill != null || request != null || sending ||
            documents.isNotEmpty() || queuedEdits.isNotEmpty()

    fun begin(mode: String): Submission? {
        if (sending || !composer.hasContent) return null
        val next = request ?: Submission(mode, composer.text, composer.images.toList(), skill)
        request = next
        sending = true
        return next
    }

    fun acknowledge(id: String) {
        val sent = request?.takeIf { it.id == id } ?: return
        if (sent.text == composer.text && sent.images == composer.images && sent.skill == skill) {
            composer.clear()
            skill = null
        }
        request = null
    }

    fun finish(id: String, accepted: Boolean) {
        if (accepted) acknowledge(id)
        sending = false
    }

    fun editAsNew() {
        if (!sending) request = null
    }
}
