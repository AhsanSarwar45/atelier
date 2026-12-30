package app.atelier.android

import org.junit.Assert.assertEquals
import org.junit.Test

/** Reading the server's stream of notes (`GET /api/push/listen`) line by line. */
class EventStreamTest {
    private val heard = mutableListOf<Note>()
    private var ready = 0
    private val stream = EventStream(onReady = { ready++ }, onNote = { heard += it })

    private fun receives(text: String) = text.split("\n").forEach(stream::line)

    private fun note(tag: String, at: String) =
        "event: note\ndata: {\"title\":\"Fix login\",\"body\":\"Response ready\",\"href\":\"/project?id=1\",\"tag\":\"$tag\",\"at\":\"$at\",\"needsAction\":false}\n\n"

    @Test
    fun `a note is read once it is complete`() {
        receives("event: ready\ndata: {}\n\n")
        assertEquals(1, ready)
        stream.line("event: note")
        stream.line("data: {\"title\":\"Fix login\",\"body\":\"Response ready\",\"href\":\"/project?id=1\",\"tag\":\"a\",\"at\":\"2026-12-29T10:00:00Z\",\"needsAction\":true}")
        assertEquals(emptyList<Note>(), heard)
        stream.line("")
        assertEquals(listOf(Note("Fix login", "Response ready", "/project?id=1", "a", "2026-12-29T10:00:00Z", needsAction = true)), heard)
    }

    @Test
    fun `keep-alives, unknown events and broken notes are skipped`() {
        receives(": keep-alive\n\nevent: later\ndata: {}\n\nevent: note\ndata: {broken\n\nevent: note\ndata: {}\n\n")
        assertEquals(emptyList<Note>(), heard)
        receives(note("a", "2026-12-29T10:00:00Z"))
        assertEquals(1, heard.size)
    }

    @Test
    fun `a note sent twice is shown once`() {
        receives(note("a", "2026-12-29T10:00:00Z") + note("a", "2026-12-29T10:00:00Z"))
        assertEquals(1, heard.size)
        receives(note("a", "2026-12-29T10:05:00Z") + note("b", "2026-12-29T10:05:00Z"))
        assertEquals("a later reply in the same chat was dropped", 3, heard.size)
    }
}
