package app.atelier.android

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.DownloadManager
import android.app.NotificationManager
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Rect
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.PowerManager
import android.provider.Settings
import android.view.View
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.widget.FrameLayout
import android.widget.Toast
import android.window.OnBackInvokedDispatcher
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import org.json.JSONObject

/** The app's window: the current server's page, which stays loaded while the app runs. */
class MainActivity : Activity(), ServerPage.Owner {
    private lateinit var servers: SavedServers
    /** All of the window, under Android's bars too. */
    private lateinit var frame: FrameLayout
    /** What is between the bars: the page. */
    private lateinit var content: FrameLayout
    private lateinit var video: FloatingVideo
    private val update = AppUpdate(this) { page?.tell(it) }
    private var page: ServerPage? = null
    /** What the app was opened with, until the window is in front. */
    private var opened: Intent? = null
    private var inFront = false
    private var onScreen = false
    /** The floating window is gone, and the app is not here yet. */
    private var landing = false
    /** Android asks the user something, over the app. */
    private var asking = false
    private var fullScreen: Pair<View, WebChromeClient.CustomViewCallback>? = null
    private var chosenFiles: ValueCallback<Array<Uri>>? = null
    private var camera: CameraPanel? = null
    private var bars = Insets.NONE
    /** Whether Android would explain its question about the camera, which it does after the first refusal. */
    private var explains = false
    private var keyboard = false

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        servers = SavedServers.of(this)
        content = FrameLayout(this)
        frame = FrameLayout(this).apply { addView(content, FILLS) }
        video = FloatingVideo(this) { page?.tell(JSONObject().put("type", "playback").put("play", it)) }
        setContentView(frame)
        // The page sits between the bars and above the keyboard. The camera goes
        // under the bar at the bottom, so the window draws there.
        WindowCompat.setDecorFitsSystemWindows(window, false)
        @Suppress("DEPRECATION")
        window.navigationBarColor = getColor(android.R.color.transparent)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) window.isNavigationBarContrastEnforced = false
        ViewCompat.setOnApplyWindowInsetsListener(frame) { _, insets ->
            bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            val taken = Insets.max(bars, insets.getInsets(WindowInsetsCompat.Type.ime()))
            content.setPadding(taken.left, taken.top, taken.right, taken.bottom)
            camera?.avoid(bars)
            // The keyboard takes the place of the camera.
            val typing = insets.isVisible(WindowInsetsCompat.Type.ime())
            if (typing && !keyboard) closeCamera()
            keyboard = typing
            WindowInsetsCompat.CONSUMED
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            onBackInvokedDispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, ::goBack)
        }
        // A window that Android restores, or one opened from the recent apps,
        // still has the notification it was first opened from.
        if (state == null && intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0) opened = intent
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        opened = intent
    }

    override fun onStart() {
        super.onStart()
        onScreen = true
    }

    override fun onResume() {
        super.onResume()
        inFront = true
        landing = false
        show(opened)
        opened = null
        tellStatus()
        update.resume()
    }

    override fun onPause() {
        inFront = false
        update.pause()
        pageOnScreen = null
        super.onPause()
    }

    override fun onStop() {
        onScreen = false
        if (landing) dismissed()
        closeCamera()
        super.onStop()
    }

    override fun onDestroy() {
        video.close()
        page?.close()
        super.onDestroy()
    }

    /** Shows the current server, at the page a notification asked for or on the side an icon opens. */
    private fun show(opened: Intent?) {
        val asked = opened?.data?.toString()
        val side = when {
            opened == null -> null
            opened.hasCategory(Intent.CATEGORY_LAUNCHER) -> Side.ATELIER
            else -> Side.of(opened.getStringExtra(SIDE))
        }
        val owner = asked?.let { servers.all.firstOrNull { server -> ServerAddress.owns(server, it) } }
        if (owner != null) servers.connect(owner)
        val server = servers.current ?: return open(Intent(this, ServersActivity::class.java))
        NotificationService.start(this)

        val shown = page
        if (shown?.server == server) {
            when {
                owner != null -> shown.open(asked)
                side != null -> shown.turn(side, servers.lastPage(server, side))
                else -> shown.failed?.let(shown::load)
            }
        } else {
            remove(shown)
            page = ServerPage(this, server, this).also {
                content.addView(it.view, FILLS)
                it.load(if (owner != null) asked else if (side != null) servers.lastPage(server, side) else servers.lastPage(server))
            }
        }
        pageOnScreen = page?.view?.url
    }

    private fun remove(shown: ServerPage?) {
        unfill()
        closeCamera()
        video.end()
        content.removeAllViews()
        shown?.close()
    }

    /** Opens a screen that is part of using the app, so that a video does not float over it. */
    private fun open(screen: Intent) = startActivity(screen.addFlags(Intent.FLAG_ACTIVITY_NO_USER_ACTION))

    // What the page tells the window.

    override fun loading() = video.end()

    override fun visited(url: String) {
        val server = page?.server ?: return
        servers.visited(url)
        if (!inFront) return
        pageOnScreen = url
        Notifications(this).clear(server, url)
    }

    override fun loaded() {
        if (!inFront || servers.askedForNotifications) return
        servers.askedForNotifications = true
        enableNotifications(SET_UP)
    }

    override fun unreachable() {
        if (inFront) open(Intent(this, ServersActivity::class.java).putExtra(ServersActivity.UNREACHABLE, page?.server))
    }

    override fun gone() {
        val shown = page
        page = null
        remove(shown)
        if (inFront) show(null)
    }

    override fun leave(url: String) {
        val uri = Uri.parse(url)
        if (uri.scheme?.lowercase() in STAYS) return
        try {
            startActivity(Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE))
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(this, R.string.no_app, Toast.LENGTH_SHORT).show()
        }
    }

    override fun download(url: String, name: String) {
        // Before Android 10 the shared downloads folder needs a permission of
        // its own; the browser has it.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return leave(url)
        try {
            val request = DownloadManager.Request(Uri.parse(url))
                .setTitle(name)
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                .setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name.replace(Regex("[\\\\/:*?\"<>|]"), "_"))
            getSystemService(DownloadManager::class.java).enqueue(request)
        } catch (_: RuntimeException) {
            Toast.makeText(this, R.string.download_failed, Toast.LENGTH_LONG).show()
        }
    }

    override fun update(url: String) = update.start(url)

    override fun said(message: JSONObject) {
        when (message.optString("type")) {
            "status" -> tellStatus()
            "video" -> video.tell(message, fullScreen?.first ?: page?.view)
            "photo" -> showPlace(page?.view?.let(message::placeInWindow))
            "sift" -> SiftActivity.enable(this, message.getBoolean("enabled"))
            "left" -> page?.server?.let { server ->
                Side.of(message.getString("side"))?.let { servers.leave(server, it, ServerAddress.page(server, message.getString("href"))) }
            }
            "selection" -> message.getJSONArray("actions").let { offered ->
                val keys = List(offered.length(), offered::getString)
                page?.view?.actions = SelectionAction.entries.filter { it.key in keys }
            }
            "tap" -> page?.view?.tap(message.getDouble("x"), message.getDouble("y"))
            "copy" -> getSystemService(ClipboardManager::class.java).setPrimaryClip(copied(message))
            "switch-server" -> open(Intent(this, ServersActivity::class.java))
            "enable-notifications" -> enableNotifications(ENABLE)
            "notification-settings" -> open(
                Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, packageName),
            )
            "allow-background" -> allowBackground()
            "preferences" -> page?.server?.let {
                // A server from before there were kinds does not send them.
                val off = message.optJSONArray("off")?.let { kinds -> List(kinds.length(), kinds::getString) }
                servers.choose(it, Wants(message.getBoolean("needsAction"), message.getBoolean("updates"), off))
                NotificationService.start(this)
            }
            "download" -> page?.server?.let { download(ServerAddress.page(it, message.getString("url")), message.getString("name")) }
        }
    }

    /** A copy for the clipboard. An app that pastes formatted text takes the HTML. */
    private fun copied(message: JSONObject): ClipData {
        val label = getString(R.string.copy_label)
        val text = message.getString("text")
        return if (message.has("html")) ClipData.newHtmlText(label, text, message.getString("html")) else ClipData.newPlainText(label, text)
    }

    // Notifications, as Android allows them.

    private fun tellStatus() {
        val allowed = getSystemService(NotificationManager::class.java).areNotificationsEnabled()
        // Android shows its question until it was refused twice.
        val canAsk = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED &&
            (!servers.askedForNotifications || shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS))
        page?.tell(
            JSONObject()
                .put("type", "status")
                .put("version", BuildConfig.VERSION_CODE)
                .put("notifications", if (allowed) "on" else if (canAsk) "off" else "blocked")
                .put("background", getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName)),
        )
    }

    private fun enableNotifications(reason: Int) {
        servers.askedForNotifications = true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            asking = true
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), reason)
        } else if (reason == SET_UP) {
            allowBackground()
        }
    }

    override fun onRequestPermissionsResult(reason: Int, permissions: Array<String>, results: IntArray) {
        super.onRequestPermissionsResult(reason, permissions, results)
        asking = false
        if (reason == CAMERA) return openCamera(results.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        if (results.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            NotificationService.start(this)
            allowBackground()
        }
        tellStatus()
    }

    /** Without this Android cuts a sleeping phone's connection to the server. */
    @SuppressLint("BatteryLife")
    private fun allowBackground() {
        if (getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName)) return
        try {
            open(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:$packageName")))
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(this, R.string.no_app, Toast.LENGTH_SHORT).show()
        }
    }

    // Files and photos.

    override fun chooseFiles(files: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams) {
        closeCamera()
        chose(null)
        chosenFiles = files
        if (params.isCaptureEnabled && packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) {
            if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) return openCamera(true)
            asking = true
            explains = shouldShowRequestPermissionRationale(Manifest.permission.CAMERA)
            return requestPermissions(arrayOf(Manifest.permission.CAMERA), CAMERA)
        }
        val several = params.mode == WebChromeClient.FileChooserParams.MODE_OPEN_MULTIPLE
        try {
            @Suppress("DEPRECATION")
            startActivityForResult(
                params.createIntent().putExtra(Intent.EXTRA_ALLOW_MULTIPLE, several).addFlags(Intent.FLAG_ACTIVITY_NO_USER_ACTION),
                FILES,
            )
        } catch (_: ActivityNotFoundException) {
            chose(null)
        }
    }

    /** Answers the page, which asks again only after an answer. */
    private fun chose(files: List<Uri>?) {
        val asked = chosenFiles ?: return
        chosenFiles = null
        asked.onReceiveValue(files?.takeIf(List<Uri>::isNotEmpty)?.toTypedArray())
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(request: Int, result: Int, data: Intent?) {
        @Suppress("DEPRECATION")
        super.onActivityResult(request, result, data)
        if (request != FILES) return
        val several = data?.clipData?.let { clip -> List(clip.itemCount) { clip.getItemAt(it).uri } }
        chose((several ?: listOfNotNull(data?.data)).takeIf { result == RESULT_OK })
    }

    private fun openCamera(allowed: Boolean) {
        if (!allowed) {
            chose(null)
            // Android asks only twice. After that its settings are the only way.
            if (explains || shouldShowRequestPermissionRationale(Manifest.permission.CAMERA)) return
            Toast.makeText(this, R.string.camera_blocked, Toast.LENGTH_LONG).show()
            return open(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName")))
        }
        WindowInsetsControllerCompat(window, frame).hide(WindowInsetsCompat.Type.ime())
        val panel = CameraPanel(this, ::photographed)
        camera = panel
        panel.avoid(bars)
        frame.addView(panel, FILLS)
    }

    /** Gives the page the photo, which stays in view until the page says where its thumbnail is. */
    private fun photographed(photo: Uri?) {
        if (photo == null) return closeCamera(slides = true)
        val panel = camera
        chose(listOf(photo))
        frame.postDelayed({ if (camera === panel) closeCamera(slides = true) }, PAGE_ANSWERS_WITHIN)
    }

    /** `thumbnail` is null when the page did not attach the photo. */
    private fun showPlace(thumbnail: Rect?) {
        val panel = camera?.takeIf(CameraPanel::hasPhoto) ?: return
        if (thumbnail == null) return closeCamera(slides = true)
        camera = null
        panel.shrink(thumbnail)
    }

    private fun closeCamera(slides: Boolean = false) {
        val panel = camera ?: return
        camera = null
        panel.close(slides)
        chose(null)
    }

    // The video that floats over other apps.

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        // Newer versions of Android do this by themselves.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S && !asking) video.enter()
    }

    override fun onPictureInPictureModeChanged(floats: Boolean, configuration: Configuration) {
        super.onPictureInPictureModeChanged(floats, configuration)
        page?.tell(JSONObject().put("type", "floating").put("floating", floats))
        if (floats) closeCamera() else if (onScreen) landing = !inFront else dismissed()
    }

    /** The user closed the floating window instead of opening the app with it. */
    private fun dismissed() {
        landing = false
        page?.tell(JSONObject().put("type", "playback").put("play", false))
    }

    // Full screen and the back button.

    override fun fill(view: View, done: WebChromeClient.CustomViewCallback) {
        if (fullScreen != null) return done.onCustomViewHidden()
        fullScreen = view to done
        view.setBackgroundColor(getColor(android.R.color.black))
        frame.addView(view, FILLS)
        // Only a video fills the screen.
        requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        WindowInsetsControllerCompat(window, frame).apply {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            hide(WindowInsetsCompat.Type.systemBars())
        }
        ViewCompat.requestApplyInsets(frame)
    }

    override fun unfill() {
        val (view, done) = fullScreen ?: return
        fullScreen = null
        frame.removeView(view)
        done.onCustomViewHidden()
        requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        WindowInsetsControllerCompat(window, frame).show(WindowInsetsCompat.Type.systemBars())
        ViewCompat.requestApplyInsets(frame)
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() = goBack()

    /** The app is never closed by going back, so that it opens where it was. */
    private fun goBack() {
        val view = page?.view
        when {
            camera != null -> closeCamera(slides = true)
            fullScreen != null -> unfill()
            view?.canGoBack() == true -> view.goBack()
            !video.enter() -> moveTaskToBack(true)
        }
    }

    companion object {
        /** The page the user is looking at now, which needs no notification. */
        @Volatile var pageOnScreen: String? = null
            private set

        /** Which [Side] to open. */
        const val SIDE = "side"

        private const val FILES = 1
        private const val ENABLE = 2
        private const val SET_UP = 3
        private const val CAMERA = 4
        private val FILLS get() = FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT)
        /** A page of an older server does not say where a photo's thumbnail is. */
        private const val PAGE_ANSWERS_WITHIN = 3000L
        /** Links that lead nowhere outside the page, or into the phone's own files. */
        private val STAYS = setOf(null, "about", "blob", "content", "data", "file", "intent", "javascript")
    }
}
