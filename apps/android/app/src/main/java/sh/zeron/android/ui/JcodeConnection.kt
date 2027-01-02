package sh.zeron.android.ui

import uniffi.zeron_core.CoreException

internal fun jcodeMessage(error: Throwable): String = when (error) {
    is CoreException.HostException -> error.reason
    is CoreException.Closed -> "Connection closed."
    else -> error.message ?: "Could not reach Jcode."
}

// A host may advertise several relays. Do not silently pick a different one
// or replace an explicit setting when the owner only pasted an endpoint ID.
internal data class HostAddress(val target: String, val relay: String?)

internal fun parseHostInput(input: String): HostAddress {
    if (!input.startsWith("Endpoint ID:")) return HostAddress(input, null)
    val lines = input.lines()
    val id = lines.first().substringAfter(':').trim()
    val relay = lines.singleOrNull { it.startsWith("Relays:") }
        ?.substringAfter(':')?.trim()?.takeIf { it.startsWith("https://") && it.none(Char::isWhitespace) }
    return HostAddress(id, relay)
}
