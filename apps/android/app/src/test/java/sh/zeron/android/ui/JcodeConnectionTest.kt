package sh.zeron.android.ui

import org.junit.Assert.*
import org.junit.Test

class JcodeConnectionTest {
    @Test fun importHostWithPath() {
        val parsed = parseHostInput("Endpoint ID: sample\r\nRelays: https://example.org/iroh-relay/\r\nTicket: sample")
        assertEquals(HostAddress("sample", "https://example.org/iroh-relay/"), parsed)
    }

    @Test fun pasteOverSavedHostWithSingleLineKeyboard() {
        val expected = HostAddress("new", "https://example.org/")
        assertEquals(expected, parseHostInput("oldEndpoint ID: new Relays: https://example.org/ Ticket: sample"))
        assertEquals(expected, parseHostInput(" \nEndpoint ID: new\nRelays: https://example.org/\n"))
    }

    @Test fun onlyAnExplicitRelayBlockReplacesTheSavedRelay() {
        assertEquals(HostAddress("key", null), parseHostInput("Endpoint ID: key"))
        assertEquals(HostAddress("ticket", null), parseHostInput("ticket"))
        for (url in listOf("iroh public relays", "https://a https://b", "https://a,https://b", "http://example.org")) {
            assertEquals(HostAddress("key", ""), parseHostInput("Endpoint ID: key\nRelays: $url"))
        }
    }
}
