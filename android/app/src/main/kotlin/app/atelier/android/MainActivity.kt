package app.atelier.android

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.DownloadManager
import android.app.NotificationManager
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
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
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import org.json.JSONObject

/** The app's window: the current server's page, which stays loaded while the app runs. */
class MainActivity : Activity(), ServerPage.Owner {
    private lateinit var servers: SavedServers
    private lateinit var frame: FrameLayout
    private var page: ServerPage? = null
    /** What the app was opened with, until the window is in front. */
    private var opened: Intent? = null
    private var inFront = false
    private var fullScreen: Pair<View, WebChromeClient.CustomViewCallback>? = null
    private var chosenFiles: ValueCallback<Array<Uri>>? = null

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        servers = SavedServers.of(this)
        frame = FrameLayout(this)
        setContentView(frame)
        // The page sits between the bars and above the keyboard.
        WindowCompat.setDecorFitsSystemWindows(window, false)
        ViewCompat.setOnApplyWindowInsetsListener(frame) { view, insets ->
            val taken = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime())
            if (fullScreen == null) view.setPadding(taken.left, taken.top, taken.right, taken.bottom) else view.setPadding(0, 0, 0, 0)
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

    override fun onResume() {
        super.onResume()
        inFront = true
        show(opened?.data?.toString())
        opened = null
        tellStatus()
    }

    override fun onPause() {
        inFront = false
        pageOnScreen = null
        super.onPause()
    }

    override fun onDestroy() {
        page?.close()
        super.onDestroy()
    }

    /** Shows the current server, at the page a notification asked for if there is one. */
    private fun show(asked: String?) {
        val owner = asked?.let { servers.all.firstOrNull { server -> ServerAddress.owns(server, it) } }
        if (owner != null) servers.connect(owner)
        val server = servers.current ?: return startActivity(Intent(this, ServersActivity::class.java))
        NotificationService.start(this)

        val shown = page
        if (shown?.server == server) {
            if (owner != null) shown.open(asked) else if (shown.failed) shown.load(servers.lastPage(server))
        } else {
            shown?.close()
            frame.removeAllViews()
            page = ServerPage(this, server, this).also {
                frame.addView(it.view)
                it.load(if (owner != null) asked else servers.lastPage(server))
            }
        }
        pageOnScreen = page?.view?.url
    }

    // What the page tells the window.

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
        if (inFront) startActivity(Intent(this, ServersActivity::class.java).putExtra(ServersActivity.UNREACHABLE, page?.server))
    }

    override fun gone() {
        page?.close()
        page = null
        frame.removeAllViews()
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

    override fun said(message: JSONObject) {
        when (message.optString("type")) {
            "status" -> tellStatus()
            "switch-server" -> startActivity(Intent(this, ServersActivity::class.java))
            "enable-notifications" -> enableNotifications(ENABLE)
            "notification-settings" -> startActivity(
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
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), reason)
        } else if (reason == SET_UP) {
            allowBackground()
        }
    }

    override fun onRequestPermissionsResult(reason: Int, permissions: Array<String>, results: IntArray) {
        super.onRequestPermissionsResult(reason, permissions, results)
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
            startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:$packageName")))
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(this, R.string.no_app, Toast.LENGTH_SHORT).show()
        }
    }

    // Files, full screen and the back button.

    override fun chooseFiles(files: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams) {
        chosenFiles?.onReceiveValue(null)
        chosenFiles = files
        val several = params.mode == WebChromeClient.FileChooserParams.MODE_OPEN_MULTIPLE
        try {
            @Suppress("DEPRECATION")
            startActivityForResult(params.createIntent().putExtra(Intent.EXTRA_ALLOW_MULTIPLE, several), FILES)
        } catch (_: ActivityNotFoundException) {
            chosenFiles = null
            files.onReceiveValue(null)
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(request: Int, result: Int, data: Intent?) {
        @Suppress("DEPRECATION")
        super.onActivityResult(request, result, data)
        if (request != FILES) return
        val several = data?.clipData?.let { clip -> List(clip.itemCount) { clip.getItemAt(it).uri } }
        val files = several ?: listOfNotNull(data?.data)
        chosenFiles?.onReceiveValue(files.toTypedArray().takeIf { result == RESULT_OK && files.isNotEmpty() })
        chosenFiles = null
    }

    override fun fill(view: View, done: WebChromeClient.CustomViewCallback) {
        if (fullScreen != null) return done.onCustomViewHidden()
        fullScreen = view to done
        view.setBackgroundColor(getColor(android.R.color.black))
        frame.addView(view, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))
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
            fullScreen != null -> unfill()
            view?.canGoBack() == true -> view.goBack()
            else -> moveTaskToBack(true)
        }
    }

    companion object {
        /** The page the user is looking at now, which needs no notification. */
        @Volatile var pageOnScreen: String? = null
            private set

        private const val FILES = 1
        private const val ENABLE = 2
        private const val SET_UP = 3
        /** Links that lead nowhere outside the page, or into the phone's own files. */
        private val STAYS = setOf(null, "about", "blob", "content", "data", "file", "intent", "javascript")
    }
}
