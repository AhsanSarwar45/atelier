package app.atelier.android

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.widget.Toast
import androidx.core.content.FileProvider
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import kotlin.concurrent.thread

/**
 * Updates the app from the server it is connected to: downloads the APK and
 * opens Android's installer with it. Android installs it only when it is signed
 * with the key of the installed app.
 */
class AppUpdate(private val activity: Activity, private val tell: (JSONObject) -> Unit) {
    private var downloading = false
    /** The installer, while the app is in the background, from where Android lets no app open a screen. */
    private var waiting: Intent? = null
    private var inFront = false

    fun start(url: String) {
        if (downloading) return
        downloading = true
        waiting = null
        says("downloading")
        thread(name = "update", isDaemon = true) {
            val apk = try {
                download(url)
            } catch (_: Exception) {
                null // The page offers to try again, whatever the reason was.
            }
            activity.runOnUiThread {
                downloading = false
                says(if (apk == null) "failed" else "downloaded")
                if (apk != null) install(apk)
            }
        }
    }

    fun resume() {
        inFront = true
        waiting?.let(::open)
        waiting = null
    }

    fun pause() {
        inFront = false
    }

    private fun says(phase: String, progress: Double? = null) =
        tell(JSONObject().put("type", "update").put("phase", phase).putOpt("progress", progress))

    private fun download(url: String): File {
        // It stays until the next update replaces it or Android clears the cache.
        val apk = File(activity.cacheDir, "update/atelier.apk").apply { parentFile!!.mkdirs() }
        val connection = URL(url).openConnection() as HttpURLConnection
        try {
            connection.connectTimeout = TIMEOUT_MS
            connection.readTimeout = TIMEOUT_MS
            // Compressed, its length would not be the length of the file.
            connection.setRequestProperty("Accept-Encoding", "identity")
            if (connection.responseCode != HttpURLConnection.HTTP_OK) throw IOException("HTTP ${connection.responseCode}")
            val length = connection.contentLengthLong
            var read = 0L
            var told = 0L
            connection.inputStream.use { from ->
                apk.outputStream().use { to ->
                    val buffer = ByteArray(64 * 1024)
                    while (true) {
                        val count = from.read(buffer)
                        if (count < 0) break
                        to.write(buffer, 0, count)
                        read += count
                        val percent = if (length > 0) read * 100 / length else 0
                        if (percent > told) {
                            told = percent
                            activity.runOnUiThread { says("downloading", percent / 100.0) }
                        }
                    }
                }
            }
        } finally {
            connection.disconnect()
        }
        // A server without the app answers with its page.
        if (activity.packageManager.getPackageArchiveInfo(apk.path, 0)?.packageName != activity.packageName) {
            throw IOException("not the app")
        }
        return apk
    }

    private fun install(apk: File) {
        val installer = Intent(Intent.ACTION_VIEW)
            .setDataAndType(FileProvider.getUriForFile(activity, "${activity.packageName}.files", apk), APK_TYPE)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NO_USER_ACTION)
        if (inFront) open(installer) else waiting = installer
    }

    private fun open(installer: Intent) {
        try {
            activity.startActivity(installer)
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(activity, R.string.no_app, Toast.LENGTH_SHORT).show()
        }
    }

    companion object {
        /** Where the server offers the app: `ANDROID_APP_FILE` in `src/workbench/android-app.ts`. */
        const val PATH = "/atelier.apk"
        private const val APK_TYPE = "application/vnd.android.package-archive"
        private const val TIMEOUT_MS = 15_000
    }
}
