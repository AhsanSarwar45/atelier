package app.atelier.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What the user types as an address, and which links stay inside the app. */
class ServerAddressTest {
    @Test
    fun `an address typed without a scheme or a port gets both`() {
        assertEquals("http://my-pc.local:3008", ServerAddress.from("my-pc.local"))
        assertEquals("http://my-pc.local:3008", ServerAddress.from("  my-pc.local:3008/ "))
        assertEquals("http://desk.local:4000", ServerAddress.from("desk.local:4000"))
        assertEquals("http://desk.local:4000", ServerAddress.from("HTTP://Desk.local:4000/project?id=1&tab=chat#x"))
        assertEquals("http://192.168.1.20:3008", ServerAddress.from("192.168.1.20"))
        assertEquals("https://desk.example.com", ServerAddress.from("https://desk.example.com/"))
    }

    @Test
    fun `what is not an address is refused`() {
        for (text in listOf("", "   ", "not an address", "http://", "ftp://desk.local", "javascript:alert(1)", "desk.local:99999", "desk.local:port", "http://user:pass@desk.local")) {
            assertNull("\"$text\" was accepted", ServerAddress.from(text))
        }
    }

    @Test
    fun `only the server's own links stay inside the app`() {
        val server = "http://my-pc.local:3008"
        for (inside in listOf("http://my-pc.local:3008", "http://my-pc.local:3008/project?id=1", "http://MY-PC.local:3008/settings")) {
            assertTrue("$inside left the app", ServerAddress.owns(server, inside))
        }
        for (outside in listOf(
            "https://example.com/", "http://my-pc.local:3000/", "https://my-pc.local:3008/", "http://my-pc.local.example.com:3008/",
            "http://my-pc.local:3008@example.com/", "mailto:a@example.com", "intent://x", "file:///etc/hosts", "not a url",
        )) {
            assertFalse("$outside stayed inside the app", ServerAddress.owns(server, outside))
        }
    }

    @Test
    fun `a notification only opens a page of the server`() {
        val server = "http://my-pc.local:3008"
        assertEquals("$server/project?id=1&tab=chat&chat=2", ServerAddress.page(server, "/project?id=1&tab=chat&chat=2"))
        for (other in listOf("https://example.com/", "//example.com/x", "javascript:alert(1)", "")) {
            assertEquals("\"$other\" was opened", server, ServerAddress.page(server, other))
        }
    }
}
