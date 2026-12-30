package app.atelier.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The addresses the app remembers, and where it left off at each. */
class SavedServersTest {
    private val stored = mutableMapOf<String, String>()
    private fun servers() = SavedServers(object : Storage {
        override fun read(key: String) = stored[key]
        override fun write(key: String, value: String?) {
            if (value == null) stored.remove(key) else stored[key] = value
        }
    })

    private val home = "http://my-pc.local:3008"
    private val work = "http://desk.local:3008"

    @Test
    fun `a new install has no server`() {
        assertEquals(emptyList<String>(), servers().all)
        assertNull(servers().current)
    }

    @Test
    fun `connecting saves an address once and survives a restart`() {
        servers().connect(home)
        servers().connect(work)
        servers().connect(home)
        assertEquals(listOf(home, work), servers().all)
        assertEquals(home, servers().current)
    }

    @Test
    fun `removing the current server leaves the app without one`() {
        servers().connect(home)
        servers().connect(work)
        servers().remove(work)
        assertEquals(listOf(home), servers().all)
        assertNull("the app switched to a server nobody selected", servers().current)
        servers().remove(home)
        assertEquals(emptyList<String>(), servers().all)
    }

    @Test
    fun `each server opens where it was left`() {
        val servers = servers()
        servers.connect(home)
        assertEquals("$home/", servers.lastPage(home))
        servers.visited("$home/project?id=1&tab=chat")
        servers.connect(work)
        servers.visited("https://example.com/")
        assertEquals("$home/project?id=1&tab=chat", servers().lastPage(home))
        assertEquals("a page of another site was saved", "$work/", servers().lastPage(work))
        servers.remove(home)
        servers.connect(home)
        assertEquals("a removed server kept its page", "$home/", servers.lastPage(home))
    }

    @Test
    fun `each side of a server opens where it was left`() {
        val servers = servers()
        servers.connect(home)
        assertEquals("$home/", servers.lastPage(home, Side.ATELIER))
        assertEquals("$home/sift", servers.lastPage(home, Side.SIFT))
        servers.leave(home, Side.ATELIER, "$home/project?id=1")
        servers.leave(home, Side.SIFT, "$home/sift/video?id=a")
        servers.visited("$home/sift/video?id=a")
        assertEquals("$home/project?id=1", servers().lastPage(home, Side.ATELIER))
        assertEquals("$home/sift/video?id=a", servers().lastPage(home, Side.SIFT))
        assertEquals("$work/sift", servers().lastPage(work, Side.SIFT))
        servers.remove(home)
        assertEquals("a removed server kept its page", "$home/sift", servers.lastPage(home, Side.SIFT))
    }

    @Test
    fun `the page from before there were sides is Atelier's, unless it is Sift's`() {
        stored["page $home"] = "$home/project?id=1"
        assertEquals("$home/project?id=1", servers().lastPage(home, Side.ATELIER))
        stored["page $home"] = "$home/sift/video?id=a"
        assertEquals("$home/", servers().lastPage(home, Side.ATELIER))
    }

    @Test
    fun `each server keeps the time of its own last note`() {
        val servers = servers()
        servers.connect(home)
        servers.heard(home, "2026-12-29T10:00:00Z")
        assertEquals("2026-12-29T10:00:00Z", servers().lastHeard(home))
        assertNull(servers().lastHeard(work))
    }

    @Test
    fun `each server keeps the notification kinds that are off`() {
        assertEquals("needsAction=true&updates=true", servers().wants(home).query)
        servers().choose(home, Wants(needsAction = true, updates = false, off = listOf("finished", "root-access")))
        assertEquals("needsAction=true&updates=false&off=finished%2Croot-access", servers().wants(home).query)
        assertEquals("needsAction=true&updates=true", servers().wants(work).query)
        // Every kind on is a choice too: the server leaves worker requests off otherwise.
        servers().choose(home, Wants(needsAction = true, updates = true, off = emptyList()))
        assertEquals("needsAction=true&updates=true&off=", servers().wants(home).query)
    }

    @Test
    fun `a choice from before there were kinds is kept`() {
        stored["off $home"] = "updates"
        assertEquals("needsAction=true&updates=false", servers().wants(home).query)
    }
}
