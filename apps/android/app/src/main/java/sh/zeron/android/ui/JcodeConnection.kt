package sh.zeron.android.ui

import uniffi.zeron_core.CoreException

internal fun jcodeMessage(error: Throwable): String = when (error) {
    is CoreException.HostException -> error.reason
    is CoreException.Closed -> "Connection closed."
    else -> error.message ?: "Could not reach Jcode."
}

// A plain ID or ticket preserves the explicit relay. An identity block
// replaces both fields, even if the keyboard folded its newlines into spaces.
internal data class HostAddress(val target: String, val relay: String?)

internal fun parseHostInput(input: String): HostAddress {
    if ("Endpoint ID:" !in input) return HostAddress(input, null)
    val block = input.substringAfter("Endpoint ID:").substringBefore("Ticket:").trim()
    val id = block.takeWhile { !it.isWhitespace() }
    if ("Relays:" !in block) return HostAddress(id, null)
    val relay = block.substringAfter("Relays:").trim().takeIf {
        it.startsWith("https://", ignoreCase = true) && it.none(Char::isWhitespace) && ',' !in it
    }
    return HostAddress(id, relay.orEmpty())
}
