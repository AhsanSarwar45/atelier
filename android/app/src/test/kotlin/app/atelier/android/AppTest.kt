package app.atelier.android

import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.EditText
import android.widget.TextView
import android.view.View
import android.view.ViewGroup
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

/**
 * The app itself, run on this computer by Robolectric: its screens, and the
 * service that turns the server's notes into notifications. The server is a
 * socket that answers as Atelier does.
 */
@RunWith(RobolectricTestRunner::class)
class AppTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val servers = SavedServers.of(context)
    private val shown get() = shadowOf(context.getSystemService(NotificationManager::class.java)).allNotifications
        .filter { it.flags and Notification.FLAG_ONGOING_EVENT == 0 }

    private fun texts(view: View): List<String> = when (view) {
        is TextView -> listOf(view.text.toString())
        is ViewGroup -> (0 until view.childCount).flatMap { texts(view.getChildAt(it)) }
        else -> emptyList()
    }

    private fun <T : View> find(view: View, kind: Class<T>, matches: (T) -> Boolean = { true }): T? = when {
        kind.isInstance(view) && matches(kind.cast(view)!!) -> kind.cast(view)
        view is ViewGroup -> (0 until view.childCount).firstNotNullOfOrNull { find(view.getChildAt(it), kind, matches) }
        else -> null
    }

    private fun serversScreen(intent: Intent = Intent(context, ServersActivity::class.java)) =
        Robolectric.buildActivity(ServersActivity::class.java, intent).setup().get()

    private fun press(root: View, label: String) {
        val button = find(root, TextView::class.java) { it.text.toString() == label && it.isClickable }
        assertNotNull("no \"$label\" button among ${texts(root)}", button)
        button!!.performClick()
    }

    @Test
    fun `the first start asks for a server`() {
        val activity = Robolectric.buildActivity(MainActivity::class.java).setup().get()
        assertEquals(ServersActivity::class.java.name, shadowOf(activity).nextStartedActivity?.component?.className)
    }

    @Test
    fun `an address is added and opened`() {
        val screen = serversScreen()
        val root = screen.window.decorView
        find(root, EditText::class.java)!!.setText("my-pc.local")
        press(root, "Connect")
        assertEquals("http://my-pc.local:3008", servers.current)
        assertEquals(MainActivity::class.java.name, shadowOf(screen).nextStartedActivity?.component?.className)
    }

    @Test
    fun `an address that is not one is explained and not saved`() {
        val root = serversScreen().window.decorView
        val field = find(root, EditText::class.java)!!
        field.setText("not an address")
        press(root, "Connect")
        assertEquals("Enter an address like my-pc.local:3008", field.error?.toString())
        assertNull(servers.current)
    }

    @Test
    fun `switching shows every saved server and opens the one selected`() {
        servers.connect("http://desk.local:3008")
        servers.connect("http://my-pc.local:3008")
        val screen = serversScreen()
        val root = screen.window.decorView
        assertTrue("${texts(root)}", texts(root).containsAll(listOf("my-pc.local:3008", "desk.local:3008")))
        find(root, TextView::class.java) { it.text.toString() == "desk.local:3008" }!!.let { (if (it.isClickable) it else it.parent as View).performClick() }
        assertEquals("http://desk.local:3008", servers.current)
    }

    /** Any web page can open such a link, so it must not connect by itself. */
    @Test
    fun `a link from a web page fills in the address and waits for the user`() {
        val link = Intent(Intent.ACTION_VIEW, Uri.parse("atelier://connect?url=http%3A%2F%2Fmy-pc.local%3A3008"))
        val root = serversScreen(link).window.decorView
        assertEquals("my-pc.local:3008", find(root, EditText::class.java)!!.text.toString())
        assertNull("the app connected without being asked", servers.current)
    }

    @Test
    fun `a note becomes a notification that opens its chat`() {
        servers.connect("http://my-pc.local:3008")
        Notifications(context).show("http://my-pc.local:3008", Note("Fix login", "Response ready", "/project?id=1&tab=chat&chat=2", "a", "2026-12-29T10:00:00Z", needsAction = false))
        val notification = shown.single()
        assertEquals("Fix login", notification.extras.getString(Notification.EXTRA_TITLE))
        assertEquals("Response ready", notification.extras.getString(Notification.EXTRA_TEXT))
        val opens = shadowOf(notification.contentIntent).savedIntent
        assertEquals(MainActivity::class.java.name, opens.component?.className)
        assertEquals("http://my-pc.local:3008/project?id=1&tab=chat&chat=2", opens.dataString)
    }

    @Test
    fun `the service shows what the server sends and connects again when it is cut off`() {
        val asked = CopyOnWriteArrayList<String>()
        ServerSocket(0).use { listener ->
            thread(isDaemon = true) {
                var turn = 0
                while (!listener.isClosed) {
                    val phone = runCatching { listener.accept() }.getOrNull() ?: break
                    turn++
                    asked += phone.getInputStream().bufferedReader().readLine()
                    val note = "{\"title\":\"Chat $turn\",\"body\":\"Response ready\",\"href\":\"/project?id=$turn\",\"tag\":\"$turn\",\"at\":\"2026-12-29T10:0$turn:00Z\",\"needsAction\":false}"
                    val answer = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\nevent: ready\ndata: {}\n\nevent: note\ndata: $note\n\n"
                    runCatching { phone.getOutputStream().apply { write(answer.toByteArray()); flush() } }
                    if (turn <= 2) phone.close() // The connection drops; the third stays open.
                }
            }
            servers.connect("http://127.0.0.1:${listener.localPort}")
            val service = Robolectric.buildService(NotificationService::class.java, Intent(context, NotificationService::class.java)).create().startCommand(0, 1)
            val deadline = System.currentTimeMillis() + 20_000
            while (shown.size < 3 && System.currentTimeMillis() < deadline) {
                Thread.sleep(50)
                shadowOf(context.mainLooper).idle()
            }
            assertEquals(setOf("Chat 1", "Chat 2", "Chat 3"), shown.map { it.extras.getString(Notification.EXTRA_TITLE) }.toSet())
            assertTrue("the first connection asked for old notes: ${asked[0]}", asked[0].startsWith("GET /api/push/listen") && "after=" !in asked[0])
            assertTrue("a new connection did not say what was already heard: ${asked[1]}", "after=2026-12-29T10%3A01%3A00Z" in asked[1])
            service.destroy()
        }
    }
}
