package app.atelier.android

import android.content.Context
import java.net.URLEncoder
import java.time.DateTimeException
import java.time.OffsetDateTime

interface Storage {
    fun read(key: String): String?
    fun write(key: String, value: String?)
}

/** Which notifications the user wants from a server: the checkboxes in Settings > Notifications. */
data class Wants(
    val needsAction: Boolean,
    val updates: Boolean,
    /** The kinds that are off, or null while the page has not said, which leaves the choice to the server. */
    val off: List<String>? = null,
) {
    /** What the server is asked for (`/api/push/listen`). */
    val query: String
        get() = "needsAction=$needsAction&updates=$updates" +
            off?.let { "&off=" + URLEncoder.encode(it.joinToString(","), "UTF-8") }.orEmpty()
}

/** The servers the user connected to, and where the app left off at each. */
class SavedServers(private val storage: Storage) {
    val all: List<String> get() = storage.read(ALL)?.lines().orEmpty()

    /** The server the app shows and hears notifications from. */
    val current: String? get() = storage.read(CURRENT)

    fun connect(url: String) {
        if (url !in all) storage.write(ALL, (all + url).joinToString("\n"))
        storage.write(CURRENT, url)
    }

    fun remove(url: String) {
        storage.write(ALL, (all - url).joinToString("\n").ifEmpty { null })
        // The page's own storage keeps the notification checkboxes, so [WANTS] and [KINDS] stay to agree with them.
        for (kept in listOf(PAGE, HEARD)) storage.write(kept + url, null)
        if (current == url) storage.write(CURRENT, null)
    }

    fun lastPage(url: String): String = storage.read(PAGE + url) ?: "$url/"

    /** Keeps the page the user is on, to open there next time. */
    fun visited(page: String) {
        val server = current ?: return
        if (ServerAddress.owns(server, page)) storage.write(PAGE + server, page)
    }

    /** The time of the newest note from the server, in the server's own words. */
    fun lastHeard(url: String): String? = storage.read(HEARD + url)

    fun heard(url: String, at: String) {
        val time = time(at) ?: return
        val last = lastHeard(url)?.let(::time)
        if (last == null || time > last) storage.write(HEARD + url, at)
    }

    fun wants(url: String): Wants {
        val off = storage.read(WANTS + url).orEmpty().split(' ')
        val kinds = storage.read(KINDS + url)?.split(',')?.filter { it.isNotEmpty() }
        return Wants(needsAction = "needsAction" !in off, updates = "updates" !in off, off = kinds)
    }

    fun choose(url: String, wants: Wants) {
        val off = listOfNotNull("needsAction".takeIf { !wants.needsAction }, "updates".takeIf { !wants.updates })
        storage.write(WANTS + url, off.joinToString(" ").ifEmpty { null })
        storage.write(KINDS + url, wants.off?.joinToString(","))
    }

    /** Whether Android has asked the user about notifications yet. */
    var askedForNotifications: Boolean
        get() = storage.read(ASKED) != null
        set(value) = storage.write(ASKED, "yes".takeIf { value })

    private fun time(at: String) = try {
        OffsetDateTime.parse(at).toInstant()
    } catch (_: DateTimeException) {
        null
    }

    companion object {
        private const val ALL = "servers"
        private const val CURRENT = "current"
        private const val ASKED = "asked for notifications"
        private const val PAGE = "page "
        private const val HEARD = "heard "
        /** Which of the two groups are off, so nothing stored means that both are on. */
        private const val WANTS = "off "
        /** The kinds that are off. Every kind on is stored too, as an empty list. */
        private const val KINDS = "kinds off "

        fun of(context: Context): SavedServers {
            val preferences = context.applicationContext.getSharedPreferences("servers", Context.MODE_PRIVATE)
            return SavedServers(object : Storage {
                override fun read(key: String) = preferences.getString(key, null)
                override fun write(key: String, value: String?) = preferences.edit().putString(key, value).apply()
            })
        }
    }
}
