package sh.zeron.android.ui

import org.junit.Assert.*
import org.junit.Test
import uniffi.zeron_core.JcodeChange
import uniffi.zeron_core.JcodeLimit
import uniffi.zeron_core.JcodeQueued

class JcodeDraftTest {
    @Test fun newModifiedAndStagedFilesKeepBothIndexSides() {
        val rows = listOf(JcodeChange("new.txt", "??"), JcodeChange("only.md", "A "),
            JcodeChange("deleted.rs", " D"), JcodeChange("both.js", "MM"),
            JcodeChange("renamed.rs", "R "), JcodeChange("copy.js", "CM"))
        val sides = rows.sides()
        assertEquals(listOf("new.txt", "deleted.rs", "both.js", "copy.js"), sides.filterNot { it.staged }.map { it.file.path })
        assertEquals(listOf("only.md", "both.js", "renamed.rs", "copy.js"), sides.filter { it.staged }.map { it.file.path })
    }

    @Test fun limitsDistinguishUnknownAvailableAndExhausted() {
        val meter = JcodeLimit("5h", 20.0, "credits", 80.0, null)
        assertEquals(.75f, meter.remaining())
        assertNull(meter.copy(cap = null).remaining())
        assertNull(meter.copy(cap = 0.0).remaining())
        assertNull(meter.copy(used = Double.NaN).remaining())
        assertEquals(0f, meter.copy(used = 82.0).remaining())
        assertEquals(1f, meter.copy(used = 0.0).remaining())
    }

    @Test fun disconnectProtectsFileAndQueueEditsEvenWithEmptyComposer() {
        val chat = JcodeDraft()
        assertFalse(chat.hasUnsentWork)
        chat.documents["test"] = FileEdit("old", "unsaved")
        assertTrue(chat.hasUnsentWork)
        assertFalse(JcodeDraft().hasUnsentWork)
        chat.documents.clear()
        chat.queuedEdits["one"] = QueueEdit("old", "edited")
        assertTrue(chat.hasUnsentWork)
        chat.queuedEdits.clear()
        chat.skill = "debug"
        assertTrue(chat.hasUnsentWork)
    }

    @Test fun returnToQueueCanReacquireHeldEditsWithoutOverwritingNewText() {
        val row = JcodeQueued("a", "original", false, true, 0u)
        val saved = QueueEdit(row.text, "unfinished")
        assertEquals("Resume editing", row.editAction(saved))
        assertEquals("Resume editing", row.editAction(null)) // missed acknowledgement
        assertEquals("Resume editing", row.copy(editing = false).editAction(saved))
        assertEquals("Edit message", row.copy(editing = false).editAction(null))
        assertNull(row.copy(text = "changed elsewhere").editAction(saved))
    }

    @Test fun movingWithinOneLaneKeepsOtherLaneAndHeldMessagesInPlace() {
        val first = JcodeQueued("a", "same", false, false, 0u)
        val steering = first.copy(id = "b", steering = true)
        val second = first.copy(id = "c", attachments = 1u)
        val nextSteer = steering.copy(id = "d")
        val queue = listOf(first, steering, second, nextSteer)
        assertEquals(listOf("c", "b", "a", "d"), queue.moveEarlier(second))
        assertEquals(listOf("a", "d", "c", "b"), queue.moveEarlier(nextSteer))
        assertNull(queue.moveEarlier(steering))
        assertNull(queue.moveEarlier(first.copy(id = "gone")))
        assertNull(listOf(first.copy(editing = true), second).moveEarlier(second))
        assertEquals(listOf("a", "b", "c", "d"), queue.map { it.id })
    }

    @Test fun queueEditsStayOutOfUnconfirmedSubmissionsAndOtherChats() {
        val chat = JcodeDraft()
        chat.composer.setText("unsent")
        val sent = chat.begin("steer")!!
        chat.queuedEdits["a"] = QueueEdit("original", "revised")
        chat.finish(sent.id, false)
        assertSame(sent, chat.begin("queue"))
        assertEquals("unsent", sent.text)
        assertEquals("revised", chat.queuedEdits.getValue("a").text)
        assertTrue(JcodeDraft().queuedEdits.isEmpty())
    }

    @Test fun lostAcknowledgementReusesSubmissionAndKeepsSkillUntilReceipt() {
        val chat = JcodeDraft()
        chat.composer.setText("review this")
        chat.skill = "review"
        val sent = chat.begin("steer")!!
        assertNull(chat.begin("interrupt"))
        chat.finish(sent.id, false)
        chat.acknowledge("another chat")
        assertEquals("review", chat.skill)
        val retry = chat.begin("queue")!!
        assertSame(sent, retry)
        assertEquals("steer", retry.mode)
        chat.acknowledge(sent.id)
        chat.composer.setText("new message")
        chat.finish(sent.id, true)
        assertEquals("new message", chat.composer.text)
        assertNull(chat.request)
        assertNull(chat.skill)
    }

    @Test fun editAsNewCannotBeClearedByAnOlderReceipt() {
        val chat = JcodeDraft()
        chat.composer.setText("same prompt")
        val sent = chat.begin("interrupt")!!
        chat.finish(sent.id, false)
        chat.editAsNew()
        val second = chat.begin("send")!!
        assertNotEquals(second.id, sent.id)
        chat.acknowledge(sent.id)
        assertSame(second, chat.request)
        chat.finish(second.id, true)
        assertFalse(chat.composer.hasContent)
    }

    @Test fun deliveryHasAnExplicitDefault() {
        assertEquals(Delivery.Steer, Delivery.from(null))
        for (mode in Delivery.entries) assertEquals(mode, Delivery.from(mode.wire))
    }
}
