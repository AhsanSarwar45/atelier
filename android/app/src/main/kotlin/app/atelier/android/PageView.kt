package app.atelier.android

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Rect
import android.os.SystemClock
import android.view.ActionMode
import android.view.InputDevice
import android.view.Menu
import android.view.MenuItem
import android.view.MotionEvent
import android.view.View
import android.webkit.WebView

/** How long a finger is down in a tap. */
private const val TAP_MILLIS = 20L

/** What the page can do with the text selected in it, beside what Android can. */
enum class SelectionAction(val key: String, val id: Int, val title: Int) {
    QUOTE("quote", R.id.quote, R.string.quote),
    COPY_MARKDOWN("copy-markdown", R.id.copy_markdown, R.string.copy_markdown),
}

/**
 * A web view whose text selection menu also has the page's own actions.
 *
 * Android draws the selection, its handles and the menu. The web view opens the
 * menu through `startActionMode`, and the page's actions are added there.
 */
@SuppressLint("ViewConstructor")
class PageView(context: Context, private val chosen: (SelectionAction) -> Unit) : WebView(context) {
    /** What the page offers for the text selected now. The page says so, which can be after the menu has opened. */
    var actions: List<SelectionAction> = emptyList()
        set(value) {
            if (field == value) return
            field = value
            menu?.invalidate()
        }
    private var menu: ActionMode? = null

    override fun startActionMode(callback: ActionMode.Callback, type: Int): ActionMode? =
        super.startActionMode(WithActions(callback), type)

    /**
     * Taps the page, at a part of its width and height from 0 to 1.
     *
     * After Select all the page changes the selection to one message, which hides
     * the handles and the menu. The web view shows them when that text is tapped.
     */
    fun tap(x: Double, y: Double) {
        val now = SystemClock.uptimeMillis()
        val down = now - TAP_MILLIS
        val finger = arrayOf(MotionEvent.PointerProperties().apply { toolType = MotionEvent.TOOL_TYPE_FINGER })
        val place = arrayOf(
            MotionEvent.PointerCoords().apply {
                this.x = (x * width).toFloat()
                this.y = (y * height).toFloat()
                pressure = 1f
                size = 1f
            },
        )
        for ((action, time) in listOf(MotionEvent.ACTION_DOWN to down, MotionEvent.ACTION_UP to now)) {
            val event = MotionEvent.obtain(down, time, action, 1, finger, place, 0, 0, 1f, 1f, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0)
            dispatchTouchEvent(event)
            event.recycle()
        }
    }

    private inner class WithActions(private val browser: ActionMode.Callback) : ActionMode.Callback2() {
        override fun onCreateActionMode(mode: ActionMode, items: Menu): Boolean {
            if (!browser.onCreateActionMode(mode, items)) return false
            menu = mode
            return true
        }

        /** Runs each time the menu is shown or updated. */
        override fun onPrepareActionMode(mode: ActionMode, items: Menu): Boolean {
            // First, because the browser replaces its own items by group, and
            // `removeGroup` stops at an item of another group.
            SelectionAction.entries.forEach { items.removeItem(it.id) }
            val changed = browser.onPrepareActionMode(mode, items)
            val copy = context.getString(android.R.string.copy)
            // An item goes after those with the same order, so these follow Copy.
            val order = (0 until items.size()).map(items::getItem).firstOrNull { it.title.toString() == copy }?.order ?: 0
            for (action in actions) {
                items.add(Menu.NONE, action.id, order, action.title).setShowAsAction(MenuItem.SHOW_AS_ACTION_IF_ROOM)
            }
            return changed || actions.isNotEmpty()
        }

        override fun onActionItemClicked(mode: ActionMode, item: MenuItem): Boolean {
            val action = SelectionAction.entries.firstOrNull { it.id == item.itemId } ?: return browser.onActionItemClicked(mode, item)
            // Closing the menu clears the selection, which the page has yet to
            // read. The page clears it when it is done, and that closes the menu.
            chosen(action)
            return true
        }

        override fun onDestroyActionMode(mode: ActionMode) {
            if (menu === mode) menu = null
            browser.onDestroyActionMode(mode)
        }

        /** Where the selection is, which the menu keeps clear of. */
        override fun onGetContentRect(mode: ActionMode, view: View, rect: Rect) {
            if (browser is ActionMode.Callback2) browser.onGetContentRect(mode, view, rect) else super.onGetContentRect(mode, view, rect)
        }
    }
}
