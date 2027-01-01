package sh.zeron.android.ui

import org.junit.Assert.*
import org.junit.Test

class JcodeDraftTest {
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
