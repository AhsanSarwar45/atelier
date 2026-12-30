package app.atelier.android

import android.app.Notification
import android.app.NotificationManager
import android.Manifest
import android.content.ClipboardManager
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Rect
import android.graphics.RectF
import android.content.Context
import android.content.Intent
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CameraMetadata
import android.net.Uri
import android.os.Looper
import android.util.Size
import android.widget.EditText
import android.widget.TextView
import android.view.ActionMode
import android.view.Menu
import android.view.MenuItem
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebView
import androidx.core.content.FileProvider
import androidx.test.core.app.ApplicationProvider
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowCameraCharacteristics
import org.robolectric.shadows.StreamConfigurationMapBuilder
import java.io.File
import java.net.ServerSocket
import java.time.Duration
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

/**
 * The app itself, run on this computer by Robolectric: its screens, and the
 * service that turns the server's notes into notifications. The server is a
 * socket that answers as Atelier does.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class AppTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val servers = SavedServers.of(context)
    private val shown get() = shadowOf(context.getSystemService(NotificationManager::class.java)).allNotifications
        .filter { it.flags and Notification.FLAG_ONGOING_EVENT == 0 }

    /** It keeps the folders it shares for as long as the process runs, and every test has new ones. */
    @Before
    fun `forget the folders of the test before`() {
        val shared = FileProvider::class.java.getDeclaredField("sCache").apply { isAccessible = true }.get(null) as MutableMap<*, *>
        shared.clear()
    }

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

    /** The app at the page of a server, and what the page is answered when it asks for a photo. */
    private inner class Opened(server: String = "http://my-pc.local:3008") {
        val window = Robolectric.buildActivity(MainActivity::class.java).also {
            servers.connect(server)
            servers.askedForNotifications = true
        }.setup()
        val activity: MainActivity = window.get()
        val answers = mutableListOf<List<Uri>?>()
        val camera get() = activity.findViewById<View>(R.id.camera)

        fun askForPhoto() = activity.chooseFiles({ answers += it?.toList() }, object : WebChromeClient.FileChooserParams() {
            override fun getMode() = MODE_OPEN
            override fun getAcceptTypes() = arrayOf("image/*")
            override fun isCaptureEnabled() = true
            override fun getTitle() = null
            override fun getFilenameHint() = null
            override fun createIntent() = Intent(Intent.ACTION_GET_CONTENT).setType("image/*")
        })

        fun tell(vararg message: Pair<String, Any>) = activity.said(JSONObject(message.toMap()))
        @Suppress("DEPRECATION") fun back() = activity.onBackPressed()
    }

    /** The icons of the app that the phone shows, by name. */
    private fun icons() = context.packageManager
        .queryIntentActivities(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setPackage(context.packageName), 0)
        .map { it.loadLabel(context.packageManager).toString() }.sorted()

    @Test
    fun `Sift has an icon only while the server has it enabled`() {
        assertEquals(listOf("Atelier"), icons())
        val app = Opened()
        app.tell("type" to "sift", "enabled" to true)
        assertEquals(listOf("Atelier", "Sift"), icons())
        app.tell("type" to "sift", "enabled" to false)
        assertEquals(listOf("Atelier"), icons())

        app.tell("type" to "sift", "enabled" to true)
        val root = serversScreen().window.decorView
        find(root, View::class.java) { it.contentDescription?.toString() == "Remove my-pc.local:3008" }!!.performClick()
        assertEquals("the icon leads to no server", listOf("Atelier"), icons())
    }

    @Test
    fun `each icon opens its side where it was left`() {
        val atelier = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setClass(context, MainActivity::class.java)
        val icon = Robolectric.buildActivity(SiftActivity::class.java).create().get()
        val sift = shadowOf(icon).nextStartedActivity
        assertEquals(MainActivity::class.java.name, sift.component?.className)
        assertTrue("it has a window of its own", icon.isFinishing)

        fun address(app: MainActivity) = shadowOf(find(app.window.decorView, android.webkit.WebView::class.java)!!).lastLoadedUrl
        val app = Opened()
        app.tell("type" to "left", "side" to "atelier", "href" to "/project?id=1")
        app.tell("type" to "left", "side" to "sift", "href" to "/sift/video?id=a")
        app.activity.visited("http://my-pc.local:3008/sift/video?id=a")
        // The page has not spoken, so it is loaded.
        app.window.pause().newIntent(sift).resume()
        assertEquals("http://my-pc.local:3008/sift/video?id=a", address(app.activity))
        app.window.pause().newIntent(atelier).resume()
        assertEquals("http://my-pc.local:3008/project?id=1", address(app.activity))

        for ((opened, page) in listOf(sift to "/sift/video?id=a", atelier to "/project?id=1", Intent(context, MainActivity::class.java) to "/sift/video?id=a")) {
            assertEquals("http://my-pc.local:3008$page", address(Robolectric.buildActivity(MainActivity::class.java, opened).setup().get()))
        }
    }

    /** The menu as the web view fills it: again on every update, removing only its own items. */
    private inner class BrowserMenu : ActionMode.Callback2() {
        val clicked = mutableListOf<String>()
        lateinit var items: Menu
        val titles get() = List(items.size()) { items.getItem(it).title.toString() }

        override fun onCreateActionMode(mode: ActionMode, items: Menu) = true
        override fun onPrepareActionMode(mode: ActionMode, items: Menu): Boolean {
            this.items = items
            items.removeGroup(7)
            listOf(context.getString(android.R.string.copy), "Share", "Select all").forEachIndexed { at, title -> items.add(7, 70 + at, at + 1, title) }
            return true
        }
        override fun onActionItemClicked(mode: ActionMode, item: MenuItem) = clicked.add(item.title.toString())
        override fun onDestroyActionMode(mode: ActionMode) = Unit
    }

    @Test
    fun `the text selection menu has the page's actions after Copy, only where the page has them`() {
        val app = Opened()
        val page = find(app.activity.window.decorView, PageView::class.java)!!
        val browser = BrowserMenu()
        val mode = page.startActionMode(browser, ActionMode.TYPE_FLOATING)!!
        mode.invalidate()
        assertEquals(listOf("Copy", "Share", "Select all"), browser.titles)

        // The page answers after the menu has opened.
        app.tell("type" to "selection", "actions" to listOf("quote", "copy-markdown", "of a later page"))
        assertEquals(listOf("Copy", "Quote", "Copy as Markdown", "Share", "Select all"), browser.titles)
        mode.invalidate()
        assertEquals("an update repeats the actions", listOf("Copy", "Quote", "Copy as Markdown", "Share", "Select all"), browser.titles)

        app.tell("type" to "selection", "actions" to emptyList<String>())
        assertEquals(listOf("Copy", "Share", "Select all"), browser.titles)
    }

    @Test
    fun `pressing an action tells the page and leaves the selection to it`() {
        val activity = Robolectric.buildActivity(ServersActivity::class.java).setup().get()
        val chosen = mutableListOf<SelectionAction>()
        val page = PageView(activity) { chosen += it }
        activity.setContentView(page)
        page.actions = SelectionAction.entries
        val browser = BrowserMenu()
        var closed = false
        val callback = object : ActionMode.Callback2() {
            override fun onCreateActionMode(mode: ActionMode, items: Menu) = browser.onCreateActionMode(mode, items)
            override fun onPrepareActionMode(mode: ActionMode, items: Menu) = browser.onPrepareActionMode(mode, items)
            override fun onActionItemClicked(mode: ActionMode, item: MenuItem) = browser.onActionItemClicked(mode, item)
            override fun onDestroyActionMode(mode: ActionMode) { closed = true }
        }
        page.startActionMode(callback, ActionMode.TYPE_FLOATING)!!.invalidate()
        for (id in listOf(R.id.copy_markdown, R.id.quote, 70)) browser.items.performIdentifierAction(id, 0)
        assertEquals(listOf(SelectionAction.COPY_MARKDOWN, SelectionAction.QUOTE), chosen)
        assertEquals("Android's own item went elsewhere", listOf("Copy"), browser.clicked)
        assertFalse("the menu closed, which clears the selection", closed)
    }

    @Test
    fun `the page is tapped where it asks to be`() {
        val app = Opened()
        val page = find(app.activity.window.decorView, PageView::class.java)!!
        // A simulated web view does not take a size from its layout.
        page.right = 400
        page.bottom = 800
        val touches = mutableListOf<Triple<Int, Float, Float>>()
        page.setOnTouchListener { _, event -> touches.add(Triple(event.actionMasked, event.x, event.y)) }
        app.tell("type" to "tap", "x" to 0.25, "y" to 0.5)
        assertEquals(listOf(Triple(MotionEvent.ACTION_DOWN, 100f, 400f), Triple(MotionEvent.ACTION_UP, 100f, 400f)), touches)
    }

    @Test
    fun `a copy of the page is on the clipboard with its links`() {
        val app = Opened()
        val clipboard = context.getSystemService(ClipboardManager::class.java)
        app.tell("type" to "copy", "text" to "KEY-1 (https://a.example/1)", "html" to "<a href=\"https://a.example/1\">KEY-1</a>")
        assertTrue(clipboard.primaryClip!!.description.hasMimeType("text/html"))
        assertEquals("<a href=\"https://a.example/1\">KEY-1</a>", clipboard.primaryClip!!.getItemAt(0).htmlText)
        assertEquals("KEY-1 (https://a.example/1)", clipboard.primaryClip!!.getItemAt(0).text.toString())

        app.tell("type" to "copy", "text" to "**plain**")
        assertFalse(clipboard.primaryClip!!.description.hasMimeType("text/html"))
        assertEquals("**plain**", clipboard.primaryClip!!.getItemAt(0).text.toString())
    }

    private fun phoneWithCamera() {
        shadowOf(context.packageManager).setSystemFeature(PackageManager.FEATURE_CAMERA_ANY, true)
        val camera = ShadowCameraCharacteristics.newCameraCharacteristics()
        shadowOf(camera).run {
            set(CameraCharacteristics.LENS_FACING, CameraMetadata.LENS_FACING_BACK)
            set(CameraCharacteristics.REQUEST_AVAILABLE_CAPABILITIES, intArrayOf(CameraMetadata.REQUEST_AVAILABLE_CAPABILITIES_BACKWARD_COMPATIBLE))
            set(CameraCharacteristics.SENSOR_ORIENTATION, 90)
            set(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE, Rect(0, 0, 640, 480))
            set(CameraCharacteristics.INFO_SUPPORTED_HARDWARE_LEVEL, CameraMetadata.INFO_SUPPORTED_HARDWARE_LEVEL_LEGACY)
            set(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP, StreamConfigurationMapBuilder.newBuilder().addOutputSize(Size(640, 480)).build())
        }
        shadowOf(context.getSystemService(CameraManager::class.java)).addCamera("0", camera)
    }

    /** Lets everything that moves arrive, and gives the window the size of a phone. */
    private fun Opened.settle(width: Int = 1080, height: Int = 2000) {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
        val exactly = { size: Int -> View.MeasureSpec.makeMeasureSpec(size, View.MeasureSpec.EXACTLY) }
        activity.window.decorView.run { measure(exactly(width), exactly(height)); layout(0, 0, width, height) }
    }

    /** One test, because CameraX keeps the cameras of the first test that opens it. */
    @Test
    fun `the camera asks for access once, and is a sheet over the page until it is closed`() {
        phoneWithCamera()
        val app = Opened()
        app.askForPhoto()
        assertNull(app.camera)
        val asked = shadowOf(app.activity).lastRequestedPermission
        assertEquals(listOf(Manifest.permission.CAMERA), asked.requestedPermissions.toList())
        shadowOf(context as android.app.Application).grantPermissions(Manifest.permission.CAMERA)
        app.activity.onRequestPermissionsResult(asked.requestCode, asked.requestedPermissions, intArrayOf(PackageManager.PERMISSION_GRANTED))
        assertNotNull(app.camera)

        val page = find(app.activity.window.decorView, android.webkit.WebView::class.java)!!
        app.settle()
        val sheet = app.camera!!.findViewById<View>(R.id.camera_sheet)
        assertEquals("the sheet is not at the bottom of the window", listOf(0, 800, 1080, 2000), sheet.run { listOf(left, top, right, bottom) })
        assertEquals("the sheet did not arrive", 0f, sheet.translationY)
        assertTrue("the sheet has no rounded corners", sheet.clipToOutline)
        assertEquals("the page gave up its room", 2000, (page.parent as View).height)
        assertTrue("nothing is answered yet", app.answers.isEmpty())

        app.settle(2000, 1080)
        assertEquals("the sheet is not at the right where there is little height", listOf(1000, 0, 2000, 1080), sheet.run { listOf(left, top, right, bottom) })

        app.camera!!.findViewById<View>(R.id.close).performClick()
        assertEquals("the page was not told that there is no photo", listOf(null), app.answers)
        app.settle()
        assertNull(app.camera)

        app.askForPhoto()
        app.settle()
        app.camera!!.performClick()
        app.settle()
        assertNull("a tap on the page did not close the camera", app.camera)

        app.askForPhoto()
        app.back()
        app.settle()
        assertNull("Back did not close the camera", app.camera)
        assertEquals(listOf(null, null, null), app.answers)

        app.askForPhoto()
        app.window.pause().stop()
        assertNull("the camera stayed on after the user left", app.camera)
    }

    @Test
    fun `a photo shrinks to its thumbnail and is gone`() {
        var gone = 0
        val taken = TakenPhoto(context, Bitmap.createBitmap(300, 400, Bitmap.Config.ARGB_8888).apply { eraseColor(Color.RED) }, RectF(0f, 200f, 300f, 600f), FloatArray(8))
        taken.layout(0, 0, 300, 600)
        fun reds() = Bitmap.createBitmap(300, 600, Bitmap.Config.ARGB_8888).also { taken.draw(Canvas(it)) }
        assertEquals("the photo is not where the camera was", listOf(0, Color.RED), reds().run { listOf(getPixel(150, 100), getPixel(150, 400)) })

        taken.shrink(Rect(20, 500, 60, 540)) { gone += 1 }
        assertEquals("the photo was gone at once", 0, gone)
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(1))
        assertEquals(1, gone)
        assertEquals("the photo is not at its thumbnail", listOf(Color.RED, 0, 0), reds().run { listOf(getPixel(40, 520), getPixel(150, 400), getPixel(70, 520)) })
    }

    @Test
    fun `a phone without a camera offers its files`() {
        val app = Opened()
        app.askForPhoto()
        assertNull(app.camera)
        assertEquals(Intent.ACTION_GET_CONTENT, shadowOf(app.activity).nextStartedActivityForResult.intent.action)
    }

    @Test
    fun `a photo is a file the page can read, and is not kept`() {
        val app = Opened()
        val old = File(context.cacheDir, "photos/photo-1.jpg").apply { parentFile!!.mkdirs(); writeText("old"); setLastModified(1) }
        val uri = CameraPanel.keep(app.activity, Bitmap.createBitmap(40, 30, Bitmap.Config.ARGB_8888))
        assertEquals("content", uri.scheme)
        assertEquals("image/jpeg", context.contentResolver.getType(uri))
        assertTrue("$uri", uri.lastPathSegment!!.matches(Regex("photo-\\d+\\.jpg")))
        val read = context.contentResolver.openInputStream(uri).use(BitmapFactory::decodeStream)!!
        assertEquals(40 to 30, read.width to read.height)
        assertFalse("an old photo is still there", old.exists())
    }

    @Test
    fun `a video that plays floats over other apps, and one that does not stays behind`() {
        val app = Opened()
        app.tell("type" to "video", "playing" to true, "width" to 1920, "height" to 1080)
        app.back()
        assertTrue("the video does not float", app.activity.isInPictureInPictureMode)

        val still = Opened()
        still.tell("type" to "video", "playing" to true, "width" to 1920, "height" to 1080)
        still.tell("type" to "video", "playing" to false, "width" to 1920, "height" to 1080)
        still.back()
        assertFalse("a paused video floats", still.activity.isInPictureInPictureMode)
    }

    @Test
    fun `the floating window has a button for playback and a shape that Android allows`() {
        val activity = Robolectric.buildActivity(ServersActivity::class.java).setup().get()
        val pressed = mutableListOf<Boolean>()
        val video = FloatingVideo(activity) { pressed += it }
        context.sendBroadcast(Intent("app.atelier.android.VIDEO").setPackage(context.packageName).putExtra("play", true))
        shadowOf(context.mainLooper).idle()
        assertEquals(listOf(true), pressed)
        video.close()
        for ((size, ratio) in listOf((1920 to 1080) to 1.7777, (1080 to 1920) to 0.5625, (4000 to 1000) to 2.38, (100 to 1000) to 0.4201)) {
            assertEquals(ratio, FloatingVideo.allowed(size.first, size.second).toDouble(), 0.0002)
        }
    }

    /** What the app does after the page's link to the APK is pressed, when the server answers with `file`. */
    private fun updated(file: ByteArray, check: (MainActivity, Intent?) -> Unit) = ServerSocket(0).use { listener ->
        val server = "http://127.0.0.1:${listener.localPort}"
        thread(isDaemon = true) {
            while (!listener.isClosed) {
                val phone = runCatching { listener.accept() }.getOrNull() ?: break
                phone.use {
                    val path = it.getInputStream().bufferedReader().readLine().orEmpty().split(' ').getOrNull(1)
                    val body = if (path == "/atelier.apk") file else ByteArray(0)
                    val head = "HTTP/1.1 200 OK\r\ncontent-length: ${body.size}\r\nconnection: close\r\n\r\n"
                    runCatching { it.getOutputStream().apply { write(head.toByteArray()); write(body); flush() } }
                }
            }
        }
        val app = Opened(server)
        while (shadowOf(app.activity).nextStartedActivity != null) Unit
        val view = find(app.activity.window.decorView, WebView::class.java)!!
        assertTrue(
            "the web view opened the APK itself",
            shadowOf(view).webViewClient.shouldOverrideUrlLoading(view, link("$server/atelier.apk")),
        )
        assertNull("the APK was handed to another app before it was downloaded", shadowOf(app.activity).nextStartedActivity)
        for (thread in Thread.getAllStackTraces().keys) if (thread.name == "update") thread.join(10_000)
        shadowOf(Looper.getMainLooper()).idle()
        check(app.activity, shadowOf(app.activity).nextStartedActivity)
    }

    private fun link(url: String) = object : WebResourceRequest {
        override fun getUrl(): Uri = Uri.parse(url)
        override fun isForMainFrame() = true
        override fun isRedirect() = false
        override fun hasGesture() = true
        override fun getMethod() = "GET"
        override fun getRequestHeaders() = emptyMap<String, String>()
    }

    @Test
    fun `the app downloads its update and opens the installer with it`() {
        val apk = File(context.cacheDir, "update/atelier.apk")
        shadowOf(context.packageManager).setPackageArchiveInfo(apk.path, PackageInfo().apply { packageName = context.packageName })
        val file = ByteArray(200_000) { it.toByte() }
        updated(file) { activity, opened ->
            assertEquals(Intent.ACTION_VIEW, opened?.action)
            assertEquals("application/vnd.android.package-archive", opened!!.type)
            assertTrue("the installer may not read it", opened.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION != 0)
            assertArrayEquals(file, activity.contentResolver.openInputStream(opened.data!!)!!.use { it.readBytes() })
        }
    }

    @Test
    fun `a file that is not the app does not reach the installer`() {
        updated("<html>".toByteArray()) { _, opened -> assertNull(opened) }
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
