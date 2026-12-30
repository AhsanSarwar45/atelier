package app.atelier.android

import android.graphics.Rect
import android.view.View
import org.json.JSONObject

/** The place in the window of a part of the page. The page measures `box` in CSS pixels, from the corner of `page`. */
fun JSONObject.placeInWindow(page: View): Rect? {
    val box = optJSONObject("box") ?: return null
    val corner = IntArray(2).also(page::getLocationInWindow)
    val density = page.resources.displayMetrics.density
    fun pixels(name: String) = (box.optDouble(name, 0.0) * density).toInt()
    val (left, top) = corner[0] + pixels("x") to corner[1] + pixels("y")
    return Rect(left, top, left + pixels("width"), top + pixels("height"))
}
