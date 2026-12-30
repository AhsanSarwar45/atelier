package app.atelier.android

import java.net.URI
import java.net.URISyntaxException

/** The address of an Atelier server: a scheme, a host and a port, and no path. */
object ServerAddress {
    private const val DEFAULT_PORT = 3008
    private val WITH_SCHEME = Regex("^([a-z][a-z0-9+.-]*)://([^/?#]*)", RegexOption.IGNORE_CASE)

    /** The address the user typed, or null when it is not one. */
    fun from(text: String): String? {
        val typed = text.trim()
        if (WITH_SCHEME.containsMatchIn(typed)) return origin(typed)
        val server = parse("http", typed.takeWhile { it !in "/?#" }) ?: return null
        return origin("http://${server.host}:${if (server.port == -1) DEFAULT_PORT else server.port}")
    }

    /** Whether a link leads to the server, and so belongs inside the app. */
    fun owns(server: String, url: String): Boolean = origin(url).let { it != null && it == origin(server) }

    /** The page a notification leads to. Anything but a path of the server is its first page. */
    fun page(server: String, href: String): String =
        if (href.startsWith("/") && href.getOrNull(1) !in listOf('/', '\\')) server + href else server

    /** How an address is shown: without the scheme that nearly all of them have. */
    fun name(server: String): String = server.removePrefix("http://")

    private fun origin(url: String): String? {
        val (scheme, authority) = WITH_SCHEME.find(url)?.destructured ?: return null
        val server = parse(scheme.lowercase(), authority) ?: return null
        val usual = if (server.scheme == "https") 443 else 80
        return "${server.scheme}://${server.host.lowercase()}" + if (server.port in listOf(-1, usual)) "" else ":${server.port}"
    }

    private fun parse(scheme: String, authority: String): URI? {
        if (scheme != "http" && scheme != "https") return null
        val uri = try {
            URI("$scheme://$authority")
        } catch (_: URISyntaxException) {
            return null
        }
        return uri.takeIf { it.host != null && it.userInfo == null && it.port in -1..65535 && it.port != 0 }
    }
}
