package app.atelier.android

import android.app.Activity
import android.app.PendingIntent
import android.app.PictureInPictureParams
import android.app.RemoteAction
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.Rect
import android.graphics.drawable.Icon
import android.os.Build
import android.util.Rational
import android.view.View
import androidx.core.content.ContextCompat
import org.json.JSONObject

/**
 * The page's video in a window of its own over other apps (picture-in-picture).
 *
 * The page says when a video plays and where its image is. `play` is told what
 * the user presses in that window.
 */
class FloatingVideo(private val activity: Activity, private val play: (Boolean) -> Unit) {
    private var playing = false
    private var ratio = Rational(16, 9)
    private var image: Rect? = null
    private val pressed = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = play(intent.getBooleanExtra(PLAY, false))
    }

    init {
        ContextCompat.registerReceiver(activity, pressed, IntentFilter(PRESSED), ContextCompat.RECEIVER_NOT_EXPORTED)
    }

    /** `shownIn` is the view that the page's measures begin at. */
    fun tell(message: JSONObject, shownIn: View?) {
        playing = message.optBoolean("playing")
        val (width, height) = message.optInt("width") to message.optInt("height")
        if (width > 0 && height > 0) ratio = allowed(width, height)
        val box = message.optJSONObject("box")
        if (box != null && shownIn != null) {
            val at = IntArray(2).also(shownIn::getLocationInWindow)
            val density = activity.resources.displayMetrics.density
            fun points(name: String) = (box.optDouble(name, 0.0) * density).toInt()
            val (left, top) = at[0] + points("x") to at[1] + points("y")
            image = Rect(left, top, left + points("width"), top + points("height"))
        }
        activity.setPictureInPictureParams(params())
    }

    /** The page is gone, and its video with it. */
    fun end() {
        if (playing) tell(JSONObject(), null)
    }

    fun close() = activity.unregisterReceiver(pressed)

    /** Moves a video that plays into its window, where the app itself has to. */
    fun enter(): Boolean = try {
        playing && activity.enterPictureInPictureMode(params())
    } catch (_: IllegalStateException) {
        false // Another window is in front already.
    }

    private fun params(): PictureInPictureParams = PictureInPictureParams.Builder()
        .setAspectRatio(ratio)
        .setSourceRectHint(image)
        .setActions(listOf(action()))
        .apply { if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setAutoEnterEnabled(playing) }
        .build()

    private fun action(): RemoteAction {
        val name = activity.getString(if (playing) R.string.pause else R.string.play)
        val icon = Icon.createWithResource(activity, if (playing) R.drawable.ic_pause else R.drawable.ic_play)
        val press = Intent(PRESSED).setPackage(activity.packageName).putExtra(PLAY, !playing)
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        return RemoteAction(icon, name, name, PendingIntent.getBroadcast(activity, if (playing) 1 else 2, press, flags))
    }

    companion object {
        private const val PRESSED = "app.atelier.android.VIDEO"
        private const val PLAY = "play"
        /** Android refuses a window that is longer than this in either direction. */
        private const val LONGEST = 2.38

        fun allowed(width: Int, height: Int): Rational {
            val ratio = (width.toDouble() / height).coerceIn(1 / LONGEST, LONGEST)
            return Rational((ratio * 10_000).toInt(), 10_000)
        }
    }
}
