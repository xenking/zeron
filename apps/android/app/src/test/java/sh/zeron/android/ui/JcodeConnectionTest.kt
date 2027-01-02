package sh.zeron.android.ui

import org.junit.Assert.*
import org.junit.Test

class JcodeConnectionTest {
    @Test fun importHostWithPath() {
        val parsed = parseHostInput("Endpoint ID: sample\r\nRelays: https://example.org/iroh-relay/\r\nTicket: sample")
        assertEquals(HostAddress("sample", "https://example.org/iroh-relay/"), parsed)
    }

    @Test fun explicitInputPreservedWithoutASingleRelay() {
        assertEquals(HostAddress("ticket", null), parseHostInput("ticket"))
        for (url in listOf("iroh public relays", "https://a https://b", "http://example.org")) {
            assertEquals(HostAddress("key", null), parseHostInput("Endpoint ID: key\nRelays: $url"))
        }
    }
}
