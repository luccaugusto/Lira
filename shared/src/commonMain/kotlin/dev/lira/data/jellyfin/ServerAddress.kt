package dev.lira.data.jellyfin

/**
 * Turns what the user typed as a server address into the base URLs worth probing, most likely first.
 *
 * Returns an empty list when the input cannot be a server address.
 */
fun serverAddressCandidates(input: String): List<String> {
    val trimmed = input.trim().trimEnd('/')
    if (trimmed.isEmpty() || trimmed.any { it.isWhitespace() }) return emptyList()

    val match = ADDRESS.matchEntire(trimmed) ?: return emptyList()
    val (scheme, host, port, path) = match.destructured
    if (host.isEmpty()) return emptyList()

    val lowerScheme = scheme.lowercase()
    if (lowerScheme.isNotEmpty() && lowerScheme != "http" && lowerScheme != "https") return emptyList()

    val portPart = if (port.isEmpty()) "" else ":$port"
    return when {
        lowerScheme.isNotEmpty() -> listOf("$lowerScheme://$host$portPart$path")
        port.isNotEmpty() -> listOf("https://$host$portPart$path", "http://$host$portPart$path")
        else -> listOf(
            "https://$host$path",
            "http://$host$path",
            "http://$host:$DEFAULT_HTTP_PORT$path",
        )
    }
}

private const val DEFAULT_HTTP_PORT = 8096

private val ADDRESS = Regex("""^(?:([A-Za-z][A-Za-z0-9+.-]*)://)?(\[[0-9A-Fa-f:]+]|[^/:?#]*)(?::(\d{1,5}))?(/[^?#]*)?$""")
