package app.atelier.android

import org.json.JSONException
import org.json.JSONObject

/** One notification from the server. */
data class Note(
    val title: String,
    val body: String,
    /** The page it opens, as a path of the server. */
    val href: String,
    /** A note replaces the earlier one with the same tag. */
    val tag: String,
    val at: String,
    val needsAction: Boolean,
)

/**
 * Reads the server's stream of notes (`GET /api/push/listen`), which is
 * server-sent events: lines, with an empty one at the end of each event.
 */
class EventStream(
    /** Called once connected, with the server's time when it gives one. */
    private val onReady: (at: String?) -> Unit,
    private val onNote: (Note) -> Unit,
) {
    private var event = ""
    private val data = StringBuilder()
    private val heard = mutableMapOf<String, String>()

    fun line(text: String) {
        when {
            text.isEmpty() -> {
                finish()
                event = ""
                data.clear()
            }
            text.startsWith("event:") -> event = text.removePrefix("event:").trim()
            text.startsWith("data:") -> data.append(text.removePrefix("data:").trim())
        }
    }

    private fun finish() {
        val said = try {
            JSONObject(data.toString())
        } catch (_: JSONException) {
            return
        }
        when (event) {
            "ready" -> onReady(said.optString("at").ifEmpty { null })
            "note" -> read(said)?.let { if (heard.put(it.tag, it.at) != it.at) onNote(it) }
        }
    }

    private fun read(note: JSONObject): Note? = try {
        Note(
            title = note.getString("title"),
            body = note.getString("body"),
            href = note.getString("href"),
            tag = note.getString("tag"),
            at = note.getString("at"),
            needsAction = note.getBoolean("needsAction"),
        )
    } catch (_: JSONException) {
        null
    }
}
